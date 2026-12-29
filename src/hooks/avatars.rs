//! All 37 Avatar hooks (activated abilities, start/end of turn, genesis/setup).

use crate::hooks::{CardHooks, minions::activated::UnitActivated};
use crate::effects::{EffectCtx, UnitAbility, summon_token};
use crate::engine::draw_spellbook;
use crate::generated_rule_permissions::AvatarActivation::*;
use crate::state::{GameState, Unit};

fn choices(state: &GameState, unit: &Unit, add: &mut dyn FnMut(Option<u8>, Option<u16>)) {
    match unit.card.avatar_activation() {
        Some(TapDraw { .. }) if super::can_tap_for_ability(state, unit) => add(None, None),
        Some(SummonHere { mana, .. }) if state.available_mana(unit.controller) >= mana.into() => add(None, None),
        Some(WardNewMinion { mana }) if state.available_mana(unit.controller) >= mana.into() => {
            for target in &state.units {
                if !target.is_avatar && target.entered_turn == state.turn
                    && state.can_gain_ward(target)
                {
                    add(None, Some(target.id));
                }
            }
        }
        _ => {}
    }
}

fn resolve(state: &mut GameState, ctx: &EffectCtx) {
    let Some(ui) = ctx.source_unit.and_then(|id| state.unit_index(id)) else { return };
    let unit = &state.units[ui];
    if unit.controller != ctx.controller || unit.card != ctx.source_card { return; }
    let mut valid = false;
    choices(state, unit, &mut |_, target| valid |= target == ctx.target_unit);
    if !valid { return; }
    match ctx.source_card.avatar_activation() {
        Some(TapDraw { spells }) => {
            state.units[ui].tapped = true;
            draw_spellbook(state, ctx.controller, spells.into());
        }
        Some(SummonHere { mana, token, .. }) if state.pay_mana(ctx.controller, mana) => {
            summon_token(state, token, ctx.controller, ctx.sq, ctx.region);
        }
        Some(WardNewMinion { mana }) => {
            if let Some(i) = ctx.target_unit.and_then(|id| state.unit_index(id))
                && state.pay_mana(ctx.controller, mana) {
                state.grant_ward_at(i);
            }
        }
        _ => {}
    }
}

pub fn register(table: &mut [CardHooks]) {
    for (id, hooks) in table.iter_mut().enumerate() {
        let card = crate::cards::CardId(id as u16);
        if matches!(card.unit_activated().map(|spec| spec.effect), Some(UnitActivated::EncaseNearbyMinionInIce { .. })) {
            hooks.activate_0 = Some(|state, ctx| {
                let input = crate::engine::Activation::Printed {
                    slot: 0, target_sq: ctx.target_sq, target_unit: ctx.target_unit,
                };
                crate::hooks::minions::activated::run_resolve(state, ctx, input);
            });
        }
        let once_per_turn = match card.avatar_activation() {
            Some(SummonHere { once, .. }) => once,
            Some(TapDraw { .. } | WardNewMinion { .. }) => false,
            _ => continue,
        };
        hooks.unit_ability_0 = Some(UnitAbility::Targeted { choices, resolve, once_per_turn });
    }
}
