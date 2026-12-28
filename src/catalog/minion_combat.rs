//! Minion combat, movement and protection rules.

use crate::effects::gain_avatar_life;
use crate::grid::{GRID_H, GRID_W, Region, TerrainMasks, adjacent_area, adjacent_mask, bit, nearby_mask, sq_of, xy_of};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CombatRule {
    StrikeFirstWhileAttacking,
    NoDamageWhileAttacking,
    NoDefensiveStrike,
    LethalToEvil,
    OtherAlliesSiteAttackBonus { bonus: i16 },
    EnemiesCannotDefendAlone,
    SuppressSiteThreshold,
    OtherAlliesInWaterBodyBonus { bonus: i16 },
    ProjectilesFlyOver { adjacent_allies: bool },
    HealControllerOnDamage { amount: i16 },
}

fn active_combat_rule(unit: &Unit) -> Option<CombatRule> {
    if unit.silenced || unit.is_disabled() {
        None
    } else {
        unit.card.combat_rule()
    }
}

// --- Combat ---

pub(crate) fn strikes_first_while_attacking(unit: &Unit) -> bool {
    active_combat_rule(unit) == Some(CombatRule::StrikeFirstWhileAttacking)
}

pub(crate) fn takes_no_damage_while_attacking(unit: &Unit) -> bool {
    active_combat_rule(unit) == Some(CombatRule::NoDamageWhileAttacking)
}

pub(crate) fn doesnt_strike_back_while_defending(unit: &Unit) -> bool {
    active_combat_rule(unit) == Some(CombatRule::NoDefensiveStrike)
}

pub(crate) fn is_lethal_against(state: &GameState, attacker: &Unit, defender: &Unit) -> bool {
    active_combat_rule(attacker) == Some(CombatRule::LethalToEvil)
        && state.treats_as_evil(defender, attacker.controller)
}

pub(crate) fn boudicca_site_attack_bonus(state: &GameState, attacker: &Unit) -> i16 {
    state
        .units
        .iter()
        .filter(|u| u.id != attacker.id && u.controller == attacker.controller)
        .filter_map(|u| match active_combat_rule(u) {
            Some(CombatRule::OtherAlliesSiteAttackBonus { bonus }) => Some(bonus),
            _ => None,
        })
        .sum()
}

pub(crate) fn enemies_cannot_defend_alone(state: &GameState, defender_player: PlayerId) -> bool {
    state.units.iter().any(|u| {
        u.controller != defender_player
            && active_combat_rule(u) == Some(CombatRule::EnemiesCannotDefendAlone)
    })
}

// --- Casting ---

pub(crate) fn squares_without_nearby_allies(state: &GameState, player: PlayerId, wrap: bool) -> u32 {
    let occupied = state.units.iter().filter(|u| u.controller == player)
        .fold(0, |mask, unit| mask | crate::ecs::geometry::occupied_squares(unit));
    crate::ecs::geometry::squares(occupied)
        .fold(crate::grid::ALL_SQUARES_MASK, |valid, sq| valid & !nearby_mask(sq, wrap))
}

// --- Movement ---

pub(crate) fn apply_movement_rules(
    _state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    masks: &mut [u32; 4],
) {
    if unit.silenced || unit.is_disabled() {
        return;
    }
    match unit.card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::MoveForwardOnly) => {
            let (x, y) = xy_of(unit.sq);
            let forward_sq = if unit.controller == 0 {
                (y + 1 < GRID_H).then(|| sq_of(x, y + 1))
            } else {
                (y > 0).then(|| sq_of(x, y - 1))
            };
            let allowed = forward_sq.map_or(0, bit);
            for m in masks.iter_mut() {
                *m &= allowed;
            }
        }
        Some(crate::sites::rules::MinionPassive::FreeSidewaysMovement) => {
            let (_, y) = xy_of(unit.sq);
            let mut row_mask = 0u32;
            for col in 0..GRID_W {
                row_mask |= bit(sq_of(col, y));
            }
            let _ = terrain;
            masks[Region::Surface as usize] |= row_mask & !bit(unit.sq);
        }
        _ => {}
    }
}

// --- Thresholds & Site Protection ---

/// Compute once per threshold query. A suppressor can occupy several sites.
pub(crate) fn suppressed_threshold_sites(state: &GameState) -> u32 {
    state.units.iter()
        .filter(|u| u.region != Region::Void
            && active_combat_rule(u) == Some(CombatRule::SuppressSiteThreshold))
        .fold(0, |mask, u| mask | crate::ecs::geometry::occupied_squares(u))
}

pub(crate) fn site_protected_by_minion(state: &GameState, sq: u8) -> bool {
    state.units.iter().any(|u| {
        u.card.protects_own_site() && !u.silenced && !u.is_disabled() && u.sq == sq
    })
}

// --- Layers (Power, Keywords, Protection) ---

pub(crate) fn gossamer_ghost_active(unit: &Unit) -> bool {
    !unit.silenced
        && unit.card.minion_passive() == Some(crate::sites::rules::MinionPassive::ImmuneToImmobilizeAndDisable)
}

pub(crate) fn charge_from_cemetery(state: &GameState, unit: &Unit) -> bool {
    let Some(crate::sites::rules::MinionPassive::ChargeIfDead { target }) = unit.card.minion_passive() else {
        return false;
    };
    !unit.silenced && !unit.is_disabled()
        && state.players.iter().any(|player| player.cemetery.contains(&target))
}

pub(crate) fn water_body_mask(sq: u8, terrain: TerrainMasks) -> u32 {
    let mut body = bit(sq) & terrain.water;
    let mut frontier = body;
    while frontier != 0 {
        let s = frontier.trailing_zeros() as u8;
        frontier &= frontier - 1;
        let next = adjacent_mask(s, terrain.wrap) & terrain.water & !body;
        body |= next;
        frontier |= next;
    }
    body
}

pub(crate) fn water_bonus_source(unit: &Unit) -> Option<i16> {
    match active_combat_rule(unit) {
        Some(CombatRule::OtherAlliesInWaterBodyBonus { bonus }) if unit.region != Region::Void => Some(bonus),
        _ => None,
    }
}

pub(crate) fn lord_of_unland_bonus(state: &GameState, unit: &Unit) -> i16 {
    if unit.is_avatar || unit.region == Region::Void {
        return 0;
    }
    let mut water = None;
    let mut bonus = 0i16;
    for lord in &state.units {
        if lord.id != unit.id && lord.controller == unit.controller
            && let Some(delta) = water_bonus_source(lord)
        {
            let (terrain, unit_sqs) = *water.get_or_insert_with(|| {
                (state.terrain_masks(), crate::ecs::geometry::occupied_squares(unit))
            });
            if unit_sqs & terrain.water == 0 { return 0; }
            if water_body_mask(lord.sq, terrain) & unit_sqs != 0 {
                bonus += delta;
            }
        }
    }
    bonus
}

// --- Projectiles ---

pub(crate) fn projectiles_fly_over(state: &GameState, unit: &Unit) -> bool {
    if matches!(active_combat_rule(unit), Some(CombatRule::ProjectilesFlyOver { .. })) {
        return true;
    }
    let wrap = state.edges_connected();
    let unit_sqs = crate::ecs::geometry::occupied_squares(unit);
    state.units.iter().any(|cong| {
        cong.id != unit.id
            && cong.controller == unit.controller
            && active_combat_rule(cong) == Some(CombatRule::ProjectilesFlyOver { adjacent_allies: true })
            && (adjacent_area(cong.sq, wrap) & unit_sqs) != 0
    })
}

// --- Damage Triggers ---

pub(crate) fn on_unit_damaged(state: &mut GameState, unit: &Unit) {
    if let Some(CombatRule::HealControllerOnDamage { amount }) = active_combat_rule(unit) {
        gain_avatar_life(state, unit.controller, amount);
    }
}
