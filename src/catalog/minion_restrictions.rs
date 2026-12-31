//! Catalog implementations for Minions (M–Z).

use crate::abilities_layer::has_active_rule;
use crate::generated_rule_permissions::MinionRule;
use crate::cards::Keywords;
use crate::ecs::geometry;
use crate::effects::{kill_unit_id, EffectCtx, ScriptRegistry, TraceHit};
use crate::grid::{
    bit, nearby_mask, sq_of, xy_of, Loc, Region, GRID_W,
};
use crate::state::{GameState, PlayerId, Unit};

pub(crate) fn conditional_keywords(state: &GameState, unit: &Unit, kw: &mut Keywords) {
    if unit.ward && has_active_rule(state, unit, |card| {
        card.minion_passive() == Some(crate::sites::rules::MinionPassive::AirborneWhileWarded)
    }) {
        kw.0 |= Keywords::AIRBORNE;
    }
}

pub(crate) fn cannot_be_destroyed(state: &GameState, unit: &Unit) -> bool {
    has_active_rule(state, unit, |card| {
        card.minion_passive() == Some(crate::sites::rules::MinionPassive::ImmuneToBanishDestroyModify)
    })
}

pub(crate) use cannot_be_destroyed as cannot_be_banished;

pub(crate) fn extra_cast_sites(state: &GameState, player: PlayerId) -> u32 {
    let mut mask = 0u32;
    for unit in &state.units {
        if unit.controller == player
            && has_active_rule(state, unit, |card| card.minion_rule() == Some(MinionRule::CastMinionsHere))
            && unit.region != Region::Void
            && state.sites[usize::from(unit.sq)].is_some()
        {
            mask |= bit(unit.sq);
        }
    }
    mask
}

/// Undesirables cover each site they occupy. In a route preview the
/// moving unit's old position in the realm must not block its own entry.
pub(crate) fn blocked_entry_sites(state: &GameState, player: PlayerId, mover: Option<u16>) -> u32 {
    let mut mask = 0u32;
    for unit in &state.units {
        if unit.controller == player
            && Some(unit.id) != mover
            && has_active_rule(state, unit, |card| card.minion_rule() == Some(MinionRule::BlockAlliedEntry))
        {
            mask |= geometry::occupied_sites(state, unit);
        }
    }
    mask
}

pub(crate) fn unit_wraps_vertical(state: &GameState, unit: &Unit) -> bool {
    if has_active_rule(state, unit, |card| {
        matches!(card.minion_rule(), Some(MinionRule::WrapMovement { horizontal:false, allies_here:false }))
    }) {
        return true;
    }
    if state.units.iter().any(|pe| {
        pe.controller == unit.controller
            && has_active_rule(state, pe, |card| {
                matches!(card.minion_rule(), Some(MinionRule::WrapMovement { allies_here:true, .. }))
            })
            && geometry::units_share_location(state, unit, pe)
    }) {
        return true;
    }
    state
        .units
        .iter()
        .any(|rot| {
            rot.controller == unit.controller
                && has_active_rule(state, rot, |card| card.allies_wrap_vertical())
        })
}

pub(crate) fn projectile_wraps_vertical(state: &GameState, unit: &Unit) -> bool {
    has_active_rule(state, unit, |card| card.minion_rule() == Some(MinionRule::WrapVerticalShots))
}

pub(crate) fn apply_movement_rules(
    state: &GameState,
    unit: &Unit,
    masks: &mut [u32; 4],
) {
    if has_active_rule(state, unit, |card| {
        card.minion_passive() == Some(crate::sites::rules::MinionPassive::MoveSidewaysOnly)
    }) {
        let (_, y) = xy_of(unit.sq);
        let mut row_mask = 0u32;
        for col in 0..GRID_W {
            row_mask |= bit(sq_of(col, y));
        }
        for m in masks.iter_mut() {
            *m &= row_mask;
        }
    }
}

/// Whether a minion ability makes some of its steps free.
pub(crate) fn has_free_steps(state: &GameState, unit: &Unit) -> bool {
    use crate::sites::rules::MinionPassive::{FreeSidewaysMovement, FreeUnoccupiedLandMovement, FreeWaterMovement};
    has_active_rule(state, unit, |card| matches!(
        card.minion_passive(),
        Some(FreeSidewaysMovement | FreeWaterMovement | FreeUnoccupiedLandMovement)
    ))
}

/// Moves Freely: a step costs nothing when both of its ends meet the printed condition.
/// The minion still walks 1 step at a time, so it needs a route.
pub(crate) fn own_step_is_free(state: &GameState, unit: &Unit, from: Loc, to: Loc) -> bool {
    use crate::sites::rules::MinionPassive;
    has_active_rule(state, unit, |card| match card.minion_passive() {
        Some(MinionPassive::FreeSidewaysMovement) => from.sq != to.sq
            && (xy_of(from.sq).1 == xy_of(to.sq).1
                || crate::catalog::zone_choices::linked_step(state, unit, from, to)),
        Some(MinionPassive::FreeWaterMovement) => {
            let water = state.terrain_masks().water;
            [from, to].iter().all(|at| at.region != Region::Void && water & bit(at.sq) != 0)
        }
        Some(MinionPassive::FreeUnoccupiedLandMovement) => {
            let land = state.terrain_masks().land;
            let occupied = state.units.iter()
                .filter(|other| other.id != unit.id && other.region != Region::Void)
                .fold(0, |mask, other| mask | geometry::occupied_squares(other));
            [from, to].iter().all(|at| at.region != Region::Void && land & !occupied & bit(at.sq) != 0)
        }
        _ => false,
    })
}

pub(crate) fn white_hart_protects_unit(state: &GameState, target: &Unit) -> bool {
    if target.is_avatar {
        return false;
    }
    state.units.iter().any(|hart| {
        hart.id != target.id
            && has_active_rule(state, hart, |card| {
                matches!(card.minion_rule(), Some(MinionRule::PreventNearbyAttacks { minions:true, .. }))
            })
            && geometry::in_proximity(state, hart, target, true)
    })
}

pub(crate) fn white_hart_protects_location(state: &GameState, at: Loc) -> bool {
    let wrap = state.edges_connected();
    state.units.iter().any(|hart| {
        has_active_rule(state, hart, |card| {
            matches!(card.minion_rule(), Some(MinionRule::PreventNearbyAttacks { locations:true, .. }))
        }) && geometry::overlaps_area(state, hart, at, nearby_mask(at.sq, wrap))
    })
}

pub(crate) fn subsurface_site_attackable(state: &GameState, sq: u8) -> bool {
    let wrap = state.edges_connected();
    state.units.iter().any(|pp| {
        has_active_rule(state, pp, |card| card.minion_rule() == Some(MinionRule::AttackSubsurfaceNearby))
            && geometry::occupied_squares(pp) & nearby_mask(sq, wrap) != 0
    })
}

pub(crate) fn on_unit_departed_site<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, unit_id: u16, departed_sq: u8, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(idx) = state.unit_index(unit_id) else {
        return;
    };
    let unit = state.units[idx];
    let Some((card, amount)) = crate::abilities_layer::active_rule(state, &unit, |card| {
        match card.minion_rule() {
            Some(MinionRule::DamageOnDeparture { amount }) => Some((card, amount)),
            _ => None,
        }
    }) else { return };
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
            source_card: card,
            sq: departed_sq,
            region: unit.region,
            target_unit: None,
            target_sq: None,
        };
        crate::damage::scripted::start_effect::<TRACE, R>(
            state, ctx, targets.into_iter().map(|id| (id, amount)),
            crate::damage::scripted::Return::Settlement, registry, trace,
        );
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
        _ => on_corner_entered(state, unit_id),
    }
}

/// Wayfaring Pilgrim. Being summoned is entering too (Codex, Enter).
pub(crate) fn on_corner_entered(state: &mut GameState, id: u16) {
    let Some(index) = state.unit_index(id) else { return };
    let unit = &mut state.units[index];
    let corner = match unit.sq {
        0 => 1u8,
        4 => 2,
        15 => 4,
        19 => 8,
        _ => return,
    };
    if unit.silenced || unit.is_disabled() || unit.pilgrim_corners & corner != 0
        || unit.card.minion_passive() != Some(crate::sites::rules::MinionPassive::DrawOnFirstCornerEntry)
    {
        return;
    }
    unit.pilgrim_corners |= corner;
    let controller = unit.controller;
    crate::catalog::minion_drags::optional_draw(state, controller);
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
        crate::effects::damage_site(state, unit.sq, excess, &crate::effects::EffectCtx::from_unit(&unit));
    }
}
