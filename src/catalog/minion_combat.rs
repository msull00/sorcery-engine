//! Minion combat, movement and protection rules.

use crate::abilities_layer::{active_rule, has_active_rule, trigger_sources};
use crate::cards::CardId;
use crate::ecs::geometry;
use crate::effects::gain_avatar_life;
use crate::grid::{GRID_H, Region, TerrainMasks, bit, sq_of, xy_of};
use crate::sites::rules::MinionPassive;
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

fn has_combat_rule(state: &GameState, unit: &Unit, rule: CombatRule) -> bool {
    has_active_rule(state, unit, |card| card.combat_rule() == Some(rule))
}

// --- Combat ---

pub(crate) fn strikes_first_while_attacking(state: &GameState, unit: &Unit) -> bool {
    has_combat_rule(state, unit, CombatRule::StrikeFirstWhileAttacking)
}

pub(crate) fn takes_no_damage_while_attacking(state: &GameState, unit: &Unit) -> bool {
    has_combat_rule(state, unit, CombatRule::NoDamageWhileAttacking)
}

pub(crate) fn doesnt_strike_back_while_defending(state: &GameState, unit: &Unit) -> bool {
    has_combat_rule(state, unit, CombatRule::NoDefensiveStrike)
}

pub(crate) fn is_lethal_against(state: &GameState, attacker: &Unit, defender: &Unit) -> bool {
    has_combat_rule(state, attacker, CombatRule::LethalToEvil)
        && state.treats_as_evil(defender, attacker.controller)
}

/// Like other power bonuses, this counts sides before Pied Piper of Hameln takes a minion.
pub(crate) fn boudicca_site_attack_bonus(state: &GameState, attacker: &Unit) -> i16 {
    state
        .units
        .iter()
        .filter(|u| u.id != attacker.id && u.before_conditional_control() == attacker.before_conditional_control())
        .filter_map(|u| active_rule(state, u, |card| match card.combat_rule() {
            Some(CombatRule::OtherAlliesSiteAttackBonus { bonus }) => Some(bonus),
            _ => None,
        }))
        .sum()
}

pub(crate) fn enemies_cannot_defend_alone(state: &GameState, defender_player: PlayerId) -> bool {
    state.units.iter().any(|u| {
        u.controller != defender_player
            && has_combat_rule(state, u, CombatRule::EnemiesCannotDefendAlone)
    })
}

// --- Casting ---

pub(crate) fn squares_without_nearby_allies(state: &GameState, player: PlayerId, wrap: bool) -> u32 {
    let occupied = state.units.iter().filter(|u| u.controller == player)
        .flat_map(|unit| geometry::locations(state, unit))
        .filter(|&at| geometry::regions_at(state, at) & (1 << Region::Surface as u8) != 0)
        .fold(0, |mask, at| mask | bit(at.sq));
    crate::grid::ALL_SQUARES_MASK & !geometry::surrounding_squares(occupied, wrap, true)
}

// --- Movement ---

pub(crate) fn apply_movement_rules(
    state: &GameState,
    unit: &Unit,
    masks: &mut [u32; 4],
) {
    if has_active_rule(state, unit, |card| {
        card.minion_passive() == Some(MinionPassive::MoveForwardOnly)
    }) {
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
}

// --- Thresholds & Site Protection ---

pub(crate) fn suppresses_affinity(card: CardId) -> bool {
    card.combat_rule() == Some(CombatRule::SuppressSiteThreshold)
}

/// Compute once per threshold query. A suppressor can occupy several sites.
pub(crate) fn suppressed_threshold_sites(state: &GameState) -> u32 {
    state.units.iter()
        .filter(|u| !u.is_disabled() && (u.granted_suppresses_affinity || (!u.silenced && suppresses_affinity(u.card))))
        .fold(0, |mask, u| mask | geometry::occupied_sites(state, u))
}

pub(crate) fn site_protected_by_minion(state: &GameState, sq: u8) -> bool {
    state.units.iter().any(|u| {
        has_active_rule(state, u, CardId::protects_own_site)
            && geometry::occupied_sites(state, u) & bit(sq) != 0
    })
}

pub(crate) fn protects_from_destruction(state: &GameState, sq: u8, actor: PlayerId) -> bool {
    use crate::generated_rule_permissions::SiteDefence;
    site_protected_by_minion(state, sq) || state.units.iter().any(|unit| {
        unit.controller != actor && has_active_rule(state, unit, |card| {
            let Some(SiteDefence::PreventEnemyDestruction { diagonal }) = card.site_defence() else {
                return false;
            };
            geometry::surrounding_squares(geometry::occupied_squares(unit), state.edges_connected(), diagonal)
                & bit(sq) != 0
        })
    })
}

// --- Layers (Power, Keywords, Protection) ---

pub(crate) fn immune_to_immobilization_and_disable(card: CardId) -> bool {
    card.minion_passive() == Some(MinionPassive::ImmuneToImmobilizeAndDisable)
}

pub(crate) fn charge_from_cemetery(state: &GameState, unit: &Unit) -> bool {
    has_active_rule(state, unit, |card| {
        matches!(card.minion_passive(), Some(MinionPassive::ChargeIfDead { target })
            if state.players.iter().any(|player| player.cemetery.contains(&target)))
    })
}

pub(crate) fn water_body_mask(sq: u8, terrain: TerrainMasks) -> u32 {
    crate::grid::connected_sites(terrain.water, bit(sq), terrain.wrap)
}

pub(crate) fn water_bonus_source(state: &GameState, unit: &Unit) -> Option<i16> {
    active_rule(state, unit, |card| match card.combat_rule() {
        Some(CombatRule::OtherAlliesInWaterBodyBonus { bonus }) => Some(bonus),
        _ => None,
    })
}

pub(crate) fn lord_of_unland_bonus(state: &GameState, unit: &Unit) -> i16 {
    let mut water = None;
    let mut bonus = 0i16;
    for lord in &state.units {
        if lord.id != unit.id && lord.before_conditional_control() == unit.before_conditional_control()
            && let Some(delta) = water_bonus_source(state, lord)
        {
            let (terrain, unit_sqs) = *water.get_or_insert_with(|| {
                (state.terrain_masks(), geometry::occupied_sites(state, unit))
            });
            if unit_sqs & terrain.water == 0 { return 0; }
            if geometry::occupied_water_bodies(state, lord, terrain) & unit_sqs != 0 {
                bonus += delta;
            }
        }
    }
    bonus
}

// --- Projectiles ---

pub(crate) fn projectiles_fly_over(state: &GameState, unit: &Unit) -> bool {
    if has_active_rule(state, unit, |card| matches!(card.combat_rule(), Some(CombatRule::ProjectilesFlyOver { .. }))) {
        return true;
    }
    state.units.iter().any(|cong| {
        cong.id != unit.id
            && cong.controller == unit.controller
            && has_combat_rule(state, cong, CombatRule::ProjectilesFlyOver { adjacent_allies: true })
            && geometry::in_proximity(state, cong, unit, false)
    })
}

// --- Damage Triggers ---

pub(crate) fn on_unit_damaged(state: &mut GameState, unit: &Unit) {
    for source in trigger_sources(state, unit) {
        if let Some(CombatRule::HealControllerOnDamage { amount }) = source.combat_rule() {
            state.minion_conditions.healing_after_damage.push((unit.controller, amount));
        }
    }
}

/// Heal once all damage dealt at the same moment has landed. An Avatar hit
/// together with the minion has already lost its life.
pub(crate) fn after_damage(state: &mut GameState) {
    for (player, amount) in std::mem::take(&mut state.minion_conditions.healing_after_damage) {
        gain_avatar_life(state, player, amount);
    }
}
