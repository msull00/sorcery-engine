//! Catalog Artifact and Avatar script hooks.

use crate::hooks::CardHooks;
use crate::generated_rule_permissions::AvatarAction;
use crate::effects::{EffectCtx, UnitAbility, deal_damage_from_effect};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::state::{GameState, Unit};

fn sparkmage_choices(
    state: &GameState,
    unit: &Unit,
    add: &mut dyn FnMut(Option<u8>, Option<u16>),
) {
    if unit.tapped || unit.is_disabled() {
        return;
    }
    let Some(AvatarAction::TapRandomDamageByAirCast{diagonal,..})=unit.card.avatar_action() else{return};
    let mut area = if diagonal {nearby_mask(unit.sq, state.edges_connected())}else{crate::grid::adjacent_area(unit.sq,state.edges_connected())};
    while area != 0 {
        let sq = area.trailing_zeros() as u8;
        area &= area - 1;
        add(Some(sq), None);
    }
}

fn sparkmage_resolve(state: &mut GameState, ctx: &EffectCtx) {
    let Some(uid) = ctx.source_unit else { return };
    let Some(ui) = state.unit_index(uid) else { return };
    let Some(target_sq) = ctx.target_sq else { return };
    if state.units[ui].tapped {
        return;
    }
    let Some(AvatarAction::TapRandomDamageByAirCast{exclude_self,..})=ctx.source_card.avatar_action() else{return};
    state.units[ui].tapped = true;
    let source = state.units[ui];
    let candidates: smallvec::SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|u| {
            (!exclude_self || u.id != source.id)
                && u.sq == target_sq
                && u.region == source.region
                && state.can_see_unit(&source, u)
        })
        .map(|u| u.id)
        .collect();
    let amount = i16::from(state.air_thresholds_cast(ctx.controller));
    if amount == 0 { return; }
    let damage = crate::random::Continuation::DamageUnit { ctx: *ctx, amount };
    if let Some(victim) = crate::random::determine(state, ctx.controller, &candidates, damage) {
        deal_damage_from_effect(state, ctx, [(victim, amount)]);
    }
}

fn avatar_of_air_choices(
    state: &GameState,
    unit: &Unit,
    add: &mut dyn FnMut(Option<u8>, Option<u16>),
) {
    if unit.is_disabled() || unit.region != Region::Surface || !state.site_has_air(unit.sq) {
        return;
    }
    let wrap = state.edges_connected();
    let Some(AvatarAction::FlyFromAirSite{diagonal,..})=unit.card.avatar_action() else{return};
    let mut dests = (if diagonal {nearby_mask(unit.sq, wrap)}else{crate::grid::adjacent_mask(unit.sq,wrap)}) & !bit(unit.sq);
    let mut valid_dests = 0u32;
    while dests != 0 {
        let sq = dests.trailing_zeros() as u8;
        dests &= dests - 1;
        if state.sites[usize::from(sq)].is_some_and(|s| !s.is_rubble) {
            valid_dests |= bit(sq);
        }
    }
    if valid_dests == 0 {
        return;
    }
    for target in &state.units {
        if target.sq == unit.sq && target.region == Region::Surface {
            let mut d = valid_dests;
            while d != 0 {
                let sq = d.trailing_zeros() as u8;
                d &= d - 1;
                add(Some(sq), Some(target.id));
            }
        }
    }
}

fn avatar_of_air_resolve(state: &mut GameState, ctx: &EffectCtx) {
    let Some(dest_sq) = ctx.target_sq else { return };
    let Some(target_id) = ctx.target_unit else { return };
    let dest = Loc { sq: dest_sq, region: Region::Surface };
    crate::catalog::forced_travel::queue_landing(state, target_id, dest, None);
}

pub fn register(table: &mut [CardHooks]) {
    for (id,hooks) in table.iter_mut().enumerate(){
        hooks.unit_ability_0=Some(match crate::cards::CardId(id as u16).avatar_action(){
            Some(AvatarAction::TapRandomDamageByAirCast{..})=>UnitAbility::Targeted{choices:sparkmage_choices,resolve:sparkmage_resolve,once_per_turn:false},
            Some(AvatarAction::FlyFromAirSite{once_per_turn,..})=>UnitAbility::Targeted{choices:avatar_of_air_choices,resolve:avatar_of_air_resolve,once_per_turn},
            None=>continue,
        });
    }
}
