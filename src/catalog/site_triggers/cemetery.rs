//! Cemetery choices for site entries and relics that use the same selections.
use super::{SitePrompt, make_ctx, open_prompt};
use crate::cards::{CardId, CardType};
use crate::casting::minion::{REGIONS, effect_locations};
use crate::cemetery::{Access, accessible_cards, dead_minions, entry};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, CemeteryCard, DeckChoice, PromptReply};
use crate::grid::{Loc, bit};
use crate::state::{GameState, PlayerId};
use crate::summon::{EffectEntries, EntrySource};
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Piles {
    Any,
    ChooseOne,
    Only(PlayerId),
}

impl Piles {
    fn accepts(self, owner: PlayerId) -> bool {
        !matches!(self, Self::Only(locked) if locked != owner)
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Recovery {
    Arms,
    Any,
}

impl Recovery {
    pub(crate) fn begin(self, state: &mut GameState, ctx: &crate::effects::EffectCtx) {
        let at = Loc {
            sq: ctx.sq,
            region: ctx.region,
        };
        Selection::Conjure { at, filter: self }.begin(state, ctx.source_card, ctx.controller);
    }

    /// Equal copies in one pile are interchangeable. Keep the physical owner's slot.
    fn choices(
        self,
        state: &GameState,
        player: PlayerId,
    ) -> impl Iterator<Item = CemeteryCard> + '_ {
        accessible_cards(state, player).filter_map(move |(slot, card)| {
            let def = card.def();
            let pile = &state.players[usize::from(slot.owner)].cemetery;
            (def.card_type == CardType::Artifact
                && !def.is_token
                && (matches!(self, Self::Any) || card.is_weapon_or_armor())
                && !pile[..slot.index].contains(&card))
            .then_some(slot)
        })
    }
}

/// Conjure the artifact at `index` of `owner`'s cemetery to `at`, controlled by `player`.
pub(crate) fn conjure_broken_artifact(
    state: &mut GameState,
    player: PlayerId,
    owner: PlayerId,
    index: usize,
    at: Loc,
) -> bool {
    use crate::ecs::lifecycle::{NewEntity, SpawnPlan};
    let Some(&card) = state.players[usize::from(owner)].cemetery.get(index) else {
        return false;
    };
    if card.def().card_type != CardType::Artifact || state.remaining_artifact_slots() == 0 {
        return false;
    }
    let artifact = crate::state::Artifact {
        id: 0,
        card,
        owner,
        controller: player,
        sq: at.sq,
        region: at.region,
        carried_by: None,
        tapped: false,
        facing: 0,
    };
    let Ok(plan) = SpawnPlan::prepare(state, NewEntity::Artifact(artifact)) else {
        return false;
    };
    state.players[usize::from(owner)].remove_cemetery_card(index);
    plan.commit(state);
    state.refresh_ongoing_effects();
    true
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Selection {
    Conjure {
        at: Loc,
        filter: Recovery,
    },
    Banish {
        piles: Piles,
        remaining: u8,
    },
    Summon {
        sq: u8,
    },
    Place {
        sq: u8,
        card: CemeteryCard,
    },
    IdenticalSpells,
    Copies {
        spell: CardId,
        first: Option<CemeteryCard>,
    },
}

fn locations(
    state: &GameState,
    player: PlayerId,
    sq: u8,
    card: CardId,
    terrain: &crate::grid::TerrainMasks,
) -> impl Iterator<Item = Loc> + use<> {
    REGIONS
        .into_iter()
        .zip(effect_locations(state, player, card, terrain))
        .filter_map(move |(region, mask)| (mask & bit(sq) != 0).then_some(Loc { sq, region }))
}

fn candidates(
    state: &GameState,
    player: PlayerId,
    sq: u8,
) -> impl Iterator<Item = CemeteryCard> + '_ {
    let terrain = state.terrain_masks();
    dead_minions(state, player).filter_map(move |(slot, card)| {
        let pile = &state.players[usize::from(slot.owner)].cemetery;
        (!pile[..slot.index].contains(&card)
            && locations(state, player, sq, card, &terrain)
                .next()
                .is_some())
        .then_some(slot)
    })
}

// Keep first-seen order and only whether a second copy exists. Slot identities
// are needed only for the spell the player actually selects.
fn paired_spells(state: &GameState, player: PlayerId) -> impl Iterator<Item = CardId> {
    let mut seen: SmallVec<[(CardId, bool); 8]> = SmallVec::new();
    for (_, card) in accessible_cards(state, player) {
        if card.def().is_token || matches!(card.def().card_type, CardType::Site | CardType::Avatar)
        {
            continue;
        }
        if let Some((_, paired)) = seen.iter_mut().find(|(c, _)| *c == card) {
            *paired = true;
        } else {
            seen.push((card, false));
        }
    }
    seen.into_iter()
        .filter_map(|(card, paired)| paired.then_some(card))
}

fn copies(
    state: &GameState,
    player: PlayerId,
    spell: CardId,
) -> impl Iterator<Item = CemeteryCard> + '_ {
    accessible_cards(state, player).filter_map(move |(slot, card)| (card == spell).then_some(slot))
}

impl Selection {
    pub(super) fn begin(self, state: &mut GameState, source_card: CardId, player: PlayerId) {
        let possible = match self {
            Self::Conjure { filter, .. } => {
                state.remaining_artifact_slots() > 0
                    && state.next_id != 0
                    && filter.choices(state, player).next().is_some()
            }
            Self::Banish { piles, remaining } => {
                remaining > 0
                    && accessible_cards(state, player).any(|(slot, _)| piles.accepts(slot.owner))
            }
            Self::Summon { sq } => {
                state.remaining_unit_slots() > 0 && candidates(state, player, sq).next().is_some()
            }
            Self::IdenticalSpells => paired_spells(state, player).next().is_some(),
            Self::Place { .. } | Self::Copies { .. } => {
                unreachable!("subsequent picks keep the original access payment")
            }
        };
        if !possible {
            return;
        }
        let cost = match state.cemetery_access(player) {
            Access::Free => return self.resume(state, source_card, player),
            Access::Offer(cost) => cost,
            Access::Unavailable => return,
        };
        open_prompt(
            state,
            SitePrompt::Cemetery {
                source_card,
                player,
                cost,
                selection: self,
            },
        );
    }

    fn resume(self, state: &mut GameState, source_card: CardId, player: PlayerId) {
        // Even a forced recovery must wait for a possible access payment.
        if let Self::Conjure {
            at,
            filter: Recovery::Arms,
        } = self
        {
            let only = {
                let mut choices = Recovery::Arms.choices(state, player);
                choices.next().filter(|_| choices.next().is_none())
            };
            if let Some(slot) = only {
                conjure_broken_artifact(state, player, slot.owner, slot.index, at);
                return;
            }
        }
        open_prompt(
            state,
            SitePrompt::Cemetery {
                source_card,
                player,
                cost: 0,
                selection: self,
            },
        );
    }

    pub(super) fn actions(
        self,
        state: &GameState,
        player: PlayerId,
        cost: u8,
        mut offer: impl FnMut(Action),
    ) {
        if cost != 0 {
            if state.available_mana(player) >= u16::from(cost) {
                offer(Action::ChoosePayment { pay: true });
            }
            offer(Action::ChoosePayment { pay: false });
            return;
        }
        match self {
            Self::Conjure { filter, .. } => {
                for slot in filter.choices(state, player) {
                    offer(Action::ChooseCemeteryCard { card: Some(slot) });
                }
            }
            Self::Banish { piles, .. } => {
                for (slot, _) in
                    accessible_cards(state, player).filter(|(slot, _)| piles.accepts(slot.owner))
                {
                    offer(Action::ChooseCemeteryCard { card: Some(slot) });
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
            Self::Summon { sq } => {
                for slot in candidates(state, player, sq) {
                    offer(Action::ChooseCemeteryCard { card: Some(slot) });
                }
            }
            Self::Place { sq, card } => {
                let minion = state.players[usize::from(card.owner)].cemetery[card.index];
                for dest in locations(state, player, sq, minion, &state.terrain_masks()) {
                    offer(Action::ChooseDestination { dest });
                }
            }
            Self::IdenticalSpells => {
                for card in paired_spells(state, player) {
                    offer(Action::ChooseCard { card: Some(card) });
                }
                offer(Action::ChooseCard { card: None });
            }
            Self::Copies { spell, first } => {
                for slot in copies(state, player, spell).filter(|slot| Some(*slot) != first) {
                    offer(Action::ChooseCemeteryCard { card: Some(slot) });
                }
            }
        }
    }

    pub(super) fn respond<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        source: CardId,
        cost: u8,
        PromptReply {
            player,
            action,
            registry,
            trace,
        }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        match (self, action) {
            (Self::Conjure { at, .. }, Action::ChooseCemeteryCard { card: Some(slot) })
                if state.players[usize::from(slot.owner)].cemetery[slot.index].def().cast_type() == CardType::Minion =>
            {
                summon::<TRACE, R>(state, source, player, slot, at, registry, trace);
            }
            (Self::Conjure { at, .. }, Action::ChooseCemeteryCard { card: Some(slot) }) => {
                conjure_broken_artifact(state, player, slot.owner, slot.index, at);
            }
            (_, Action::ChoosePayment { pay }) if cost != 0 => {
                if pay {
                    state.record_mana_spent(player, u16::from(cost));
                    self.resume(state, source, player);
                }
            }
            (
                Self::Banish { piles, remaining },
                Action::ChooseCemeteryCard { card: Some(slot) },
            ) => {
                banish(state, slot);
                let piles = match piles {
                    Piles::ChooseOne => Piles::Only(slot.owner),
                    other => other,
                };
                if remaining > 1
                    && accessible_cards(state, player).any(|(row, _)| piles.accepts(row.owner))
                {
                    Self::Banish {
                        piles,
                        remaining: remaining - 1,
                    }
                    .resume(state, source, player);
                }
            }
            (Self::Banish { .. }, Action::ChooseCemeteryCard { card: None })
            | (Self::IdenticalSpells, Action::ChooseCard { card: None }) => {}
            (Self::Summon { sq }, Action::ChooseCemeteryCard { card: Some(card) }) => {
                let minion = state.players[usize::from(card.owner)].cemetery[card.index];
                let mut options = locations(state, player, sq, minion, &state.terrain_masks());
                let dest = options.next().ok_or("no legal summon location")?;
                if options.next().is_some() {
                    Self::Place { sq, card }.resume(state, source, player);
                } else {
                    summon::<TRACE, R>(state, source, player, card, dest, registry, trace);
                }
            }
            (Self::Place { card, .. }, Action::ChooseDestination { dest }) => {
                summon::<TRACE, R>(state, source, player, card, dest, registry, trace);
            }
            (Self::IdenticalSpells, Action::ChooseCard { card: Some(spell) }) => {
                let pair = {
                    let mut iter = copies(state, player, spell);
                    match (iter.next(), iter.next(), iter.next()) {
                        (Some(a), Some(b), None) => Some([a, b]),
                        _ => None,
                    }
                };
                if let Some(pair) = pair {
                    pay_pair::<TRACE>(state, player, pair, trace);
                } else {
                    Self::Copies { spell, first: None }.resume(state, source, player);
                }
            }
            (Self::Copies { spell, first }, Action::ChooseCemeteryCard { card: Some(slot) }) => {
                if let Some(a) = first {
                    pay_pair::<TRACE>(state, player, [a, slot], trace);
                } else {
                    Self::Copies {
                        spell,
                        first: Some(slot),
                    }
                    .resume(state, source, player);
                }
            }
            _ => return Err("invalid cemetery choice"),
        }
        Ok(())
    }
}

fn banish(state: &mut GameState, slot: CemeteryCard) {
    crate::catalog::minion_conditions::banish_cemetery_card(state, slot.owner, slot.index);
}

fn pay_pair<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    mut pair: [CemeteryCard; 2],
    trace: &mut Vec<TraceHit>,
) {
    // Remove the higher slot first, so the other selection is still valid.
    if pair[0].owner == pair[1].owner && pair[0].index < pair[1].index {
        pair.swap(0, 1);
    }
    for slot in pair {
        banish(state, slot);
    }
    crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Spellbook, 1, trace);
}

fn summon<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: CardId,
    player: PlayerId,
    card: CemeteryCard,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let entry = entry(state, card.owner, card.index, player, dest);
    let ctx = make_ctx(source, player, None, dest.sq);
    EffectEntries::new(EntrySource::Effect(ctx), [entry])
        .resume::<TRACE, R>(state, registry, trace);
}
