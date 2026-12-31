//! Catalog Artifact and Avatar script hooks.

use crate::hooks::CardHooks;
use crate::generated_rule_permissions::AvatarAction;
use crate::effects::{CatalogAbility, CatalogActivation, EffectCtx, UnitAbility};
use crate::hooks::units_artifacts::{TargetRange, UnitRuleAbility, UnitRuleAbilitySpec};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::state::{GameState, Unit};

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
        if state.sites[usize::from(sq)].is_some() {
            valid_dests |= bit(sq);
        }
    }
    if valid_dests == 0 {
        return;
    }
    for target in &state.units {
        if crate::ecs::geometry::occupies(state, target, Loc { sq: unit.sq, region: Region::Surface }) {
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
            Some(AvatarAction::TapRandomDamageByAirCast { diagonal, exclude_self }) => {
                let range = if diagonal { TargetRange::Nearby } else { TargetRange::Adjacent };
                UnitAbility::Catalog(CatalogAbility(CatalogActivation::Targeted(UnitRuleAbilitySpec {
                    once_per_turn: false,
                    effect: UnitRuleAbility::TapRandomDamageByAirCast { range, exclude_self },
                })))
            }
            Some(AvatarAction::FlyFromAirSite{once_per_turn,..})=>UnitAbility::Targeted{choices:avatar_of_air_choices,resolve:avatar_of_air_resolve,once_per_turn},
            None=>continue,
        });
    }
}
