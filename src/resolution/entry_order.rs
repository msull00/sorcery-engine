//! Simultaneous entry preserves the physical deal and the chosen timestamps
//! separately. The order is fixed before any Genesis ability can resolve.
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::grid::{GRID_W, Loc, NUM_SQUARES, Region};
use crate::state::{GameState, PlayerId};
use crate::summon::{EffectEntries, EffectEntry, EntryBatch, EntrySource};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Order {
    controller: PlayerId,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    spell: Option<(CardId, PlayerId)>,
    charge_at_deaths_door: bool,
    ids: [u16; GRID_W],
    len: usize,
    next: usize,
    genesis_count: Option<usize>,
}

impl AccessPayload for Order {
    fn player(self) -> PlayerId {
        self.controller
    }
    fn actions(self, _: &GameState, _: PlayerId, mut offer: impl FnMut(Action)) {
        for &unit_id in &self.ids[self.next..self.genesis_count.unwrap_or(self.len)] {
            offer(if self.genesis_count.is_some() {
                Action::OrderGenesis { unit_id }
            } else {
                Action::OrderPassiveEntry { unit_id }
            });
        }
    }
}

pub(crate) fn golden_dawn<const TRACE: bool, R: ScriptRegistry>(
    back:bool, charge_at_deaths_door:bool,
    state: &mut GameState,
    controller: PlayerId,
    spell: Option<(CardId, PlayerId)>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let start = if (controller == 0) == back {
        0
    } else {
        NUM_SQUARES - GRID_W
    };
    let mut bottom = smallvec::SmallVec::<[CardId; GRID_W]>::new();
    let mut entries = smallvec::SmallVec::<[EffectEntry; GRID_W]>::new();
    for sq in start..start + GRID_W {
        if state.sites[sq].is_none() {
            continue;
        }
        let Some(card) = state.players[controller as usize].take_spellbook_top() else {
            break;
        };
        if card.def().cast_type() == CardType::Minion {
            let loc = Loc {
                sq: sq as u8,
                region: Region::Surface,
            };
            entries.push(EffectEntry::new(state, crate::summon::Origin::Spellbook, card, controller, controller, loc));
        } else {
            bottom.push(card);
        }
    }
    if !bottom.is_empty() {
        state.shuffle(&mut bottom);
        let seat = &mut state.players[controller as usize];
        seat.forget_spellbook_order();
        for card in bottom {
            seat.spellbook.insert(0, card);
        }
    }
    EffectEntries::new(EntrySource::RowDeal { controller, spell, charge_at_deaths_door }, entries)
        .resume::<TRACE, R>(state, registry, trace);
}

impl Order {
    pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        controller: PlayerId,
        spell: Option<(CardId, PlayerId)>,
        charge_at_deaths_door: bool,
        ids: &[u16],
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let mut order = Self {
            controller,
            spell,
            charge_at_deaths_door,
            ids: [0; GRID_W],
            len: ids.len(),
            next: 0,
            genesis_count: None,
        };
        order.ids[..order.len].copy_from_slice(ids);
        order.advance::<TRACE, R>(state, registry, trace);
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if self.next + 1 < self.genesis_count.unwrap_or(self.len) {
            state.entry_order = Some(AccessPrompt::new(state, self));
            return;
        }
        if self.genesis_count.is_none() {
            state.simultaneous_passives(&self.ids[..self.len]);
            if crate::resolution::arrival_order::capture(state, &self.ids[..self.len], registry).0.is_some() {
                self.finish::<TRACE, R>(state, registry, trace);
                return;
            }
            let mut ordered = self;
            // Collect Genesis only after the competing removal effects settle.
            let mut count = 0;
            ordered.ids[..self.len].sort_unstable();
            for pos in 0..self.len {
                let id = ordered.ids[pos];
                let has_genesis = if let Some(index) = state.unit_index(id) {
                    crate::resolution::arrival_order::has_genesis(&state.units[index], registry)
                } else {
                    state.auras.iter().find(|aura| aura.id == id).is_some_and(|aura| {
                        let card = aura.card;
                        card.water_aura_rule() == Some(crate::sites::rules::WaterAuraRule::AtlanteanFate)
                            || registry.genesis(card).is_some()
                            || crate::search::has_genesis(card)
                            || !crate::generated_effects::CARD_IR[card.0 as usize].genesis.is_empty()
                    })
                };
                if has_genesis {
                    ordered.ids[count..=pos].rotate_right(1);
                    count += 1;
                }
            }
            ordered.next = 0;
            ordered.genesis_count = Some(count);
            ordered.advance::<TRACE, R>(state, registry, trace);
            return;
        }
        self.finish::<TRACE, R>(state, registry, trace);
    }

    fn finish<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let mut batch = EntryBatch::for_spell(self.spell);
        for &id in &self.ids[..self.len] {
            batch.push(id);
        }
        if self.charge_at_deaths_door { batch.check_charge_after_genesis(self.controller); }
        batch.resume::<TRACE, R>(state, registry, trace);
    }
    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let mut order = state.entry_order.as_ref().unwrap().payload();
        AccessPrompt::complete(
            &mut state.entry_order,
            player,
            action,
            "invalid passive entry order",
        )?;
        let (Action::OrderPassiveEntry { unit_id } | Action::OrderGenesis { unit_id }) = action
        else {
            unreachable!()
        };
        let index = order.ids[order.next..order.len]
            .iter()
            .position(|&id| id == unit_id)
            .unwrap();
        order.ids[order.next..=order.next + index].rotate_right(1);
        order.next += 1;
        order.advance::<TRACE, R>(state, registry, trace);
        Ok(())
    }
}
