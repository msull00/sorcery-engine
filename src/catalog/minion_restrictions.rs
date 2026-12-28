//! Catalog implementations for Minions (M–Z).

use crate::generated_rule_permissions::MinionRule;
use crate::cards::{CardId, Keywords};
use crate::ecs::geometry;
use crate::effects::{deal_damage_from_effect, kill_unit_id, EffectCtx};
use crate::grid::{
    adjacent_area, bit, nearby_mask, sq_of, xy_of, Loc, Region, TerrainMasks, GRID_W,
};
use crate::state::{GameState, PlayerId, Unit};

pub(crate) fn conditional_keywords(_state: &GameState, unit: &Unit, kw: &mut Keywords) {
    if unit.silenced {
        return;
    }
    if unit.card.minion_passive() == Some(crate::sites::rules::MinionPassive::AirborneWhileWarded) && unit.ward {
        kw.0 |= Keywords::AIRBORNE;
    }
}

pub(crate) fn unit_silenced_by_minion(state: &GameState, target: &Unit) -> bool {
    !target.is_avatar
        && state.units.iter().any(|source| {
            source.id != target.id
                && matches!(source.active_minion_rule(), Some(MinionRule::SilenceOtherMinions { nearby }) if geometry::in_proximity(state, source, target, nearby))
        })
}

pub(crate) fn minion_disables_unit(state: &GameState, target: &Unit) -> bool {
    if target.is_avatar || state.active_units.contains(&target.id) {
        return false;
    }
    let wrap = state.edges_connected();
    let target_squares = geometry::occupied_squares(target);
    state.units.iter().any(|gorgon| {
        gorgon.id != target.id
            && gorgon.card.minion_passive()
                == Some(crate::sites::rules::MinionPassive::DisableAdjacentRestingMinions)
            && !gorgon.silenced
            && !gorgon.independently_disabled()
            && gorgon.region == target.region
            && (adjacent_area(gorgon.sq, wrap) & target_squares) != 0
    })
}

pub(crate) fn cannot_be_destroyed(unit: &Unit) -> bool {
    !unit.is_disabled()
        && unit.card.minion_passive()
            == Some(crate::sites::rules::MinionPassive::ImmuneToBanishDestroyModify)
}

pub(crate) fn cannot_be_banished(unit: &Unit) -> bool {
    !unit.is_disabled()
        && unit.card.minion_passive()
            == Some(crate::sites::rules::MinionPassive::ImmuneToBanishDestroyModify)
}

pub(crate) fn extra_cast_sites(state: &GameState, player: PlayerId) -> u32 {
    let mut mask = 0u32;
    for unit in &state.units {
        if unit.controller == player
            && unit.active_minion_rule() == Some(MinionRule::CastMinionsHere)
            && unit.region != Region::Void
            && state.sites[usize::from(unit.sq)].is_some_and(|s| !s.is_rubble)
        {
            mask |= bit(unit.sq);
        }
    }
    mask
}

pub(crate) fn blocked_cast_sites(state: &GameState, player: PlayerId) -> u32 {
    let mut mask = 0u32;
    for unit in &state.units {
        if unit.controller == player
            && unit.active_minion_rule() == Some(MinionRule::BlockAlliedEntry)
            && unit.region != Region::Void
        {
            mask |= bit(unit.sq);
        }
    }
    mask
}

pub(crate) fn cast_site_override(
    _state: &GameState,
    _player: PlayerId,
    card: CardId,
    _own_sites: u32,
    terrain: &TerrainMasks,
) -> Option<u32> {
    match card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::SummonToAnySite) => {
            Some(terrain.land | terrain.water)
        }
        _ => None,
    }
}

pub(crate) fn unit_wraps_vertical(state: &GameState, unit: &Unit) -> bool {
    if matches!(unit.card.minion_rule(), Some(MinionRule::WrapMovement { horizontal:false, allies_here:false })) && !unit.silenced && !unit.is_disabled() {
        return true;
    }
    if state.units.iter().any(|pe| {
        pe.controller == unit.controller
            && matches!(pe.card.minion_rule(), Some(MinionRule::WrapMovement { allies_here:true, .. })) && !pe.silenced && !pe.is_disabled()
            && geometry::units_share_location(state, unit, pe)
    }) {
        return true;
    }
    state
        .units
        .iter()
        .any(|rot| {
            rot.controller == unit.controller
                && rot.card.allies_wrap_vertical()
                && !rot.silenced
                && !rot.is_disabled()
        })
}

pub(crate) fn projectile_wraps_vertical(unit: &Unit) -> bool {
    unit.active_minion_rule() == Some(MinionRule::WrapVerticalShots)
}

pub(crate) fn apply_movement_rules(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    masks: &mut [u32; 4],
) {
    // Undesirables: Allies can't enter this site.
    for u in &state.units {
        if u.id != unit.id
            && u.controller == unit.controller
            && u.active_minion_rule() == Some(MinionRule::BlockAlliedEntry)
            && u.region != Region::Void
        {
            let b = !bit(u.sq);
            masks[Region::Surface as usize] &= b;
            masks[Region::Underground as usize] &= b;
            masks[Region::Underwater as usize] &= b;
        }
    }

    if unit.silenced || unit.is_disabled() {
        return;
    }

    match unit.card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::MoveSidewaysOnly) => {
            let (_, y) = xy_of(unit.sq);
            let mut row_mask = 0u32;
            for col in 0..GRID_W {
                row_mask |= bit(sq_of(col, y));
            }
            for m in masks.iter_mut() {
                *m &= row_mask;
            }
        }
        Some(crate::sites::rules::MinionPassive::FreeWaterMovement) => {
            if unit.region != Region::Void && (terrain.water & bit(unit.sq)) != 0 {
                let dests = terrain.water & !bit(unit.sq);
                masks[Region::Surface as usize] |= dests;
                masks[Region::Underwater as usize] |= dests;
            }
        }
        Some(crate::sites::rules::MinionPassive::FreeUnoccupiedLandMovement)
            if unit.region == Region::Surface && (terrain.land & bit(unit.sq)) != 0 => {
                let mut occupied = 0u32;
                for other in &state.units {
                    if other.id != unit.id && other.region != Region::Void {
                        occupied |= geometry::occupied_squares(other);
                    }
                }
                masks[Region::Surface as usize] |= terrain.land & !occupied & !bit(unit.sq);
            }
        _ => {}
    }
}

pub(crate) fn white_hart_protects_unit(state: &GameState, target: &Unit) -> bool {
    if target.is_avatar {
        return false;
    }
    state.units.iter().any(|hart| {
        hart.id != target.id
            && matches!(hart.active_minion_rule(),Some(MinionRule::PreventNearbyAttacks { minions:true, .. }))
            && geometry::in_proximity(state, hart, target, true)
    })
}

pub(crate) fn white_hart_protects_location(state: &GameState, at: Loc) -> bool {
    let wrap = state.edges_connected();
    state.units.iter().any(|hart| {
        matches!(hart.active_minion_rule(),Some(MinionRule::PreventNearbyAttacks { locations:true, .. }))
            && (nearby_mask(hart.sq, wrap) & bit(at.sq)) != 0
            && (hart.region == at.region
                || (hart.region != Region::Void && at.region != Region::Void))
    })
}

pub(crate) fn subsurface_site_attackable(state: &GameState, sq: u8) -> bool {
    let wrap = state.edges_connected();
    state.units.iter().any(|pp| {
        pp.active_minion_rule() == Some(MinionRule::AttackSubsurfaceNearby) && (nearby_mask(pp.sq, wrap) & bit(sq)) != 0
    })
}

pub(crate) fn on_unit_departed_site(state: &mut GameState, unit_id: u16, departed_sq: u8) {
    let Some(idx) = state.unit_index(unit_id) else {
        return;
    };
    let unit = state.units[idx];
    let Some(MinionRule::DamageOnDeparture { amount }) = unit.active_minion_rule() else { return };
    let targets: Vec<u16> = state
        .units
        .iter()
        .filter(|u| {
            u.id != unit_id
                && u.region != Region::Void
                && (geometry::occupied_squares(u) & bit(departed_sq)) != 0
        })
        .map(|u| u.id)
        .collect();
    if !targets.is_empty() {
        let ctx = EffectCtx {
            controller: unit.controller,
            source_unit: Some(unit.id),
            source_card: unit.card,
            sq: departed_sq,
            region: unit.region,
            target_unit: None,
            target_sq: None,
        };
        deal_damage_from_effect(state, &ctx, targets.into_iter().map(|id| (id, amount)));
    }
}

/// Each void square is its own location, so a unit enters the void when it is summoned
/// there, steps into it, or steps between two void squares.
pub(crate) fn on_unit_entered_void(state: &mut GameState, unit_id: u16) {
    let Some(idx) = state.unit_index(unit_id) else { return };
    let unit = state.units[idx];
    if unit.region != Region::Void || unit.silenced || unit.is_disabled() {
        return;
    }
    match unit.card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::GainStealthOnVoidEntry) => {
            state.units[idx].stealth = true;
        }
        Some(crate::sites::rules::MinionPassive::KillEnemiesOnVoidEntry) => {
            let enemies: Vec<u16> = state
                .units
                .iter()
                .filter(|u| {
                    u.controller != unit.controller
                        && u.region == Region::Void
                        && (geometry::occupied_squares(u) & bit(unit.sq)) != 0
                })
                .map(|u| u.id)
                .collect();
            for eid in enemies {
                kill_unit_id(state, eid);
            }
        }
        _ => {}
    }
}

pub(crate) fn on_unit_moved_to(state: &mut GameState, unit_id: u16, from: Loc, to: Loc) {
    if from == to {
        return;
    }
    let Some(idx) = state.unit_index(unit_id) else {
        return;
    };
    let unit = state.units[idx];
    if unit.silenced || unit.is_disabled() {
        return;
    }
    match unit.card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::LoseStealthOnMove) => {
            state.units[idx].stealth = false;
        }
        Some(
            crate::sites::rules::MinionPassive::GainStealthOnVoidEntry
            | crate::sites::rules::MinionPassive::KillEnemiesOnVoidEntry,
        ) if to.region == Region::Void => on_unit_entered_void(state, unit_id),
        Some(crate::sites::rules::MinionPassive::DrawOnFirstCornerEntry) => {
            let corner_bit = match to.sq {
                0 => 1u8,
                4 => 2,
                15 => 4,
                19 => 8,
                _ => 0,
            };
            if corner_bit != 0 && (state.units[idx].pilgrim_corners & corner_bit) == 0 {
                state.units[idx].pilgrim_corners |= corner_bit;
                crate::catalog::minion_drags::optional_draw(state, unit.controller);
            }
        }
        _ => {}
    }
}

pub(crate) fn on_minion_died(state: &mut GameState, dead: &Unit) {
    let dead_power = state.unit_power(dead);
    if dead_power <= 0 {
        return;
    }
    let dead_power_i8 = dead_power.min(i16::from(i8::MAX)) as i8;
    for i in 0..state.units.len() {
        let mass = &state.units[i];
        if mass.id != dead.id
            && mass.active_minion_rule() == Some(MinionRule::GainDeadMinionPower)
            && geometry::in_proximity(state, mass, dead, true)
        {
            state.units[i].power_mod = state.units[i].power_mod.saturating_add(dead_power_i8);
        }
    }
}

pub(crate) fn on_fight(state: &mut GameState, id: u16) {
    let Some(index) = state.unit_index(id) else { return };
    let unit = state.units[index];
    if unit.turn_actions & Unit::FOUGHT != 0 {
        return;
    }
    state.units[index].turn_actions |= Unit::FOUGHT;
    if !unit.silenced && !unit.is_disabled()
        && unit.card.minion_passive() == Some(crate::sites::rules::MinionPassive::UntapOnFirstFightEachTurn)
        && index < 64 && state.minion_untap_blocks() & (1u64 << index) == 0
    {
        state.untap_at(index);
    }
}

pub(crate) fn on_attack_excess(state: &mut GameState, id: u16, excess: i16) {
    let Some(index) = state.unit_index(id) else { return };
    let unit = state.units[index];
    if !unit.silenced && !unit.is_disabled() && unit.region != Region::Void
        && unit.card.minion_passive() == Some(crate::sites::rules::MinionPassive::AttackExcessDamageToSite)
    {
        crate::effects::damage_site(state, unit.sq, excess);
    }
}
