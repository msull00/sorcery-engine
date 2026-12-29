//! Activate a card in hand to replace a minion on the battlefield.
//! Selection and commit use the same eligibility and price calculation.

use super::minion_entry::MinionEntryRule;
use super::minion_triggers::MinionTriggerRule;
use crate::cards::{CardId, Keywords};
use crate::effects::{HookKind, TraceHit};
use crate::engine::{Action, Activation};
use crate::generated_cards::MORTAL_MINION_TYPE;
use crate::generated_rule_permissions::SpecialAction;
use crate::state::{GameState, Phase, PlayerId, Unit};

#[derive(Clone, Copy)]
enum Transform {
    Submerge { mana: u8 },
    Mortal,
    MortalOrBear { cost: u8, untap: bool },
}

impl Transform {
    fn available(state: &GameState, player: PlayerId, hand_idx: usize) -> Option<Self> {
        if state.phase != Phase::Main || player != state.active_player {
            return None;
        }
        let hand = &state.players[usize::from(player)].hand;
        let &card = hand.get(hand_idx)?;
        let form = Self::from_card(state, player, card)?;
        // Identical copies offer one choice, preserving the occurrence that is spent.
        (!hand[..hand_idx].contains(&card)).then_some(form)
    }

    fn from_card(state: &GameState, player: PlayerId, card: CardId) -> Option<Self> {
        if let Some(MinionEntryRule::TransformAllyWithSubmerge { mana_cost }) =
            card.minion_entry_rule()
        {
            return Some(Self::Submerge { mana: mana_cost });
        }
        if card.minion_trigger_rule() == Some(MinionTriggerRule::RevealTransformAlliedMortal) {
            let thresholds = state.thresholds_of(player);
            return (thresholds.air > 0 && thresholds.water > 0).then_some(Self::Mortal);
        }
        let SpecialAction::TransformMortalOrBearFromHand { water, untap } =
            card.special_action()?
        else {
            return None;
        };
        state.avatar_of(player)?;
        (state.thresholds_of(player).water >= water).then_some(Self::MortalOrBear {
            cost: card.def().cost?,
            untap,
        })
    }

    fn price(self, state: &GameState, player: PlayerId, unit: &Unit) -> Option<u8> {
        // Bearserker says "a Mortal or Bear". The other cards say "allied" or "ally".
        let any_controller = matches!(self, Self::MortalOrBear { .. });
        if (unit.controller != player && !any_controller) || state.unit_cannot_be_modified(unit) {
            return None;
        }
        match self {
            Self::Mortal => {
                (unit.is_alive() && state.belongs_to(unit, MORTAL_MINION_TYPE)).then_some(0)
            }
            _ if unit.is_avatar || unit.marked_for_death => None,
            Self::Submerge { mana } => state
                .unit_keywords(unit)
                .has(Keywords::SUBMERGE)
                .then_some(mana),
            Self::MortalOrBear { cost, .. } => {
                let eligible = state.effective_minion_types(unit) & MORTAL_MINION_TYPE != 0
                    || unit.card.is_bear();
                eligible.then_some(cost.saturating_sub(unit.card.def().cost.unwrap_or(0)))
            }
        }
    }
}

pub(crate) fn offer(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for hand_idx in 0..state.players[usize::from(player)].hand.len() {
        let Some(form) = Transform::available(state, player, hand_idx) else {
            continue;
        };
        let mana = state.available_mana(player);
        for unit in &state.units {
            if form
                .price(state, player, unit)
                .is_some_and(|price| u16::from(price) <= mana)
            {
                out.push(Action::activate(
                    unit.id,
                    Activation::TransformFromHand { hand_idx },
                ));
            }
        }
    }
}

pub(crate) fn activate<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    hand_idx: usize,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let form =
        Transform::available(state, player, hand_idx).ok_or("invalid transformation card")?;
    let unit = &state.units[state.unit_index(source_id).ok_or("no ally")?];
    let mana = form
        .price(state, player, unit)
        .ok_or("illegal transformation target")?;
    if !state.pay_mana(player, mana) {
        return Err("insufficient mana");
    }
    let card = state.players[usize::from(player)].remove_hand_card(hand_idx);
    if TRACE {
        trace.push(TraceHit {
            card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    crate::ecs::identity::transform_from_zone(state, player, source_id, card);
    if matches!(form, Transform::MortalOrBear { untap: true, .. }) {
        crate::effects::untap_unit(state, source_id);
    }
    Ok(())
}
