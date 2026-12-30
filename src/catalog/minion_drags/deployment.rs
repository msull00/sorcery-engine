//! Reserve one searched spell per other adjacent site and order the rest.
//! The original window stays intact until the entry batch takes custody.

use super::{Prompt, open};
use crate::cards::CardId;
use crate::ecs::{geometry, observation::LookedDeck};
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, DeckChoice};
use crate::grid::{Loc, Region, adjacent_mask, bit};
use crate::state::{GameState, PlayerId};
use crate::summon::{EffectEntries, EffectEntry, EntrySource, Origin};
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Reservation {
    Available,
    Site(u8),
    Bottom(u8),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Slot {
    card: CardId,
    eligible: bool,
    destination: Reservation,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(super) struct Deployment {
    ctx: EffectCtx,
    sites: u32,
    window: Vec<Slot>,
    ordered: u8,
}

pub(super) fn begin<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    top: u8,
    eligible: &[CardId],
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let count = crate::search::searchable_top(state, player, player, usize::from(top));
    let seat = &mut state.players[usize::from(player)];
    let mut window = Vec::with_capacity(count);
    for _ in 0..count {
        let Some(card) = seat.take_spellbook_top() else {
            break;
        };
        window.push(Slot {
            card,
            eligible: eligible.contains(&card),
            destination: Reservation::Available,
        });
    }
    let terrain = state.terrain_masks();
    let sites =
        adjacent_mask(ctx.sq, terrain.wrap) & !bit(ctx.sq) & terrain.locations(Region::Surface);
    Deployment {
        ctx,
        sites,
        window,
        ordered: 0,
    }
    .advance::<TRACE, R>(state, registry, trace);
}

/// Only the searching seat sees the unreserved part of its private window.
pub(crate) fn looked_deck(state: &GameState, viewer: PlayerId) -> Option<LookedDeck> {
    let frame = state
        .minion_drags
        .prompt
        .as_ref()
        .filter(|p| p.player() == viewer)?;
    if !matches!(frame.payload(), Prompt::Deploy { .. }) {
        return None;
    }
    let search = state.minion_drags.deployment.as_ref()?;
    Some(LookedDeck {
        source: search.ctx.source_card,
        deck: DeckChoice::Spellbook,
        bottom_first: false,
        cards: search.remaining().map(|slot| slot.card).collect(),
    })
}

impl Deployment {
    fn remaining(&self) -> impl Iterator<Item = &Slot> {
        self.window
            .iter()
            .filter(|slot| slot.destination == Reservation::Available)
    }

    fn next_site(&self) -> Option<u8> {
        geometry::squares(self.sites).next()
    }

    fn can_place(&self, state: &GameState, slot: &Slot, sq: u8) -> bool {
        slot.eligible
            && crate::casting::minion::can_summon_at(
                state,
                self.ctx.controller,
                slot.card,
                Loc {
                    sq,
                    region: Region::Surface,
                },
            )
    }

    pub(super) fn actions(&self, state: &GameState, mut offer: impl FnMut(Action)) {
        let site = self.next_site();
        if site.is_some() {
            offer(Action::FinishSelection);
        }
        let mut seen = SmallVec::<[CardId; 6]>::new();
        for slot in self.remaining() {
            let card = slot.card;
            if seen.contains(&card) {
                continue;
            }
            seen.push(card);
            match site {
                Some(sq) if self.can_place(state, slot, sq) => {
                    offer(Action::SummonRevealed { card, sq, region: Region::Surface })
                }
                Some(_) => {}
                None => offer(Action::BottomRevealed { card }),
            }
        }
    }

    pub(super) fn respond<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        action: Action,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        // The frame only accepts an offered choice. Equal cards bind to
        // the first free occurrence and remain separate physical spells.
        match action {
            Action::FinishSelection => self.sites &= self.sites - 1,
            Action::SummonRevealed { card, sq, .. } => {
                self.reserve(card, Reservation::Site(sq));
                self.sites &= !bit(sq);
            }
            Action::BottomRevealed { card } => {
                self.reserve(card, Reservation::Bottom(self.ordered));
                self.ordered += 1;
            }
            _ => unreachable!("validated deployment choice"),
        }
        self.advance::<TRACE, R>(state, registry, trace);
    }

    fn reserve(&mut self, card: CardId, destination: Reservation) {
        let slot = self
            .window
            .iter_mut()
            .find(|s| s.card == card && s.destination == Reservation::Available)
            .expect("offered occurrence");
        slot.destination = destination;
    }

    fn needs_order(&self) -> bool {
        let mut rest = self.remaining();
        let Some(first) = rest.next() else {
            return false;
        };
        rest.any(|s| s.card != first.card)
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        while let Some(sq) = self.next_site() {
            if self
                .remaining()
                .any(|slot| self.can_place(state, slot, sq))
            {
                break;
            }
            self.sites &= !bit(sq);
        }
        let player = self.ctx.controller;
        if self.sites != 0 || self.needs_order() {
            state.minion_drags.deployment = Some(self);
            open(state, Prompt::Deploy { player });
            return;
        }
        let mut entries = SmallVec::<[EffectEntry; 8]>::new();
        let mut bottom = SmallVec::<[(u8, CardId); 6]>::new();
        for Slot {
            card, destination, ..
        } in self.window
        {
            match destination {
                Reservation::Site(sq) => {
                    let dest = Loc {
                        sq,
                        region: Region::Surface,
                    };
                    entries.push(EffectEntry::new(
                        state,
                        Origin::Spellbook,
                        card,
                        player,
                        player,
                        dest,
                    ));
                }
                Reservation::Bottom(order) => bottom.push((order, card)),
                Reservation::Available => bottom.push((u8::MAX, card)),
            }
        }
        // Only identical cards can remain unordered. The last chosen
        // becomes the bottommost card, as for other bottom-order prompts.
        bottom.sort_unstable_by_key(|&(order, _)| order);
        let seat = &mut state.players[usize::from(player)];
        seat.forget_spellbook_order();
        seat.spellbook
            .insert_many(0, bottom.into_iter().rev().map(|(_, card)| card));
        EffectEntries::new(EntrySource::Effect(self.ctx), entries)
            .resume::<TRACE, R>(state, registry, trace);
    }

    pub(super) fn cancel(self, state: &mut GameState) {
        let seat = &mut state.players[usize::from(self.ctx.controller)];
        seat.forget_spellbook_order();
        seat.spellbook
            .extend(self.window.into_iter().rev().map(|s| s.card));
    }
}

#[test]
fn cancel_releases_the_entire_uncommitted_window_in_original_order_once() {
    use crate::engine::{DeckSpec, create_game};
    let card = |name| crate::cards::card_by_name(name).unwrap();
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game([deck(), deck()], 1);
    let rat = card("Plague Rat");
    let other = card("Foot Soldier");
    state.players[0].spellbook = vec![other].into();
    let ctx = EffectCtx {
        source_card: card("Rat King"),
        source_unit: None,
        controller: 0,
        sq: 7,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    };
    let mut search = Deployment {
        ctx,
        sites: 0,
        ordered: 1,
        window: [rat, other, rat]
            .into_iter()
            .map(|card| Slot {
                card,
                eligible: card == rat,
                destination: Reservation::Available,
            })
            .collect(),
    };
    search.reserve(rat, Reservation::Site(8));
    search.reserve(other, Reservation::Bottom(0));
    state.minion_drags.deployment = Some(search);
    super::cancel(&mut state);
    super::cancel(&mut state);
    assert_eq!(
        state.players[0].spellbook.as_slice(),
        &[other, rat, other, rat]
    );
}
