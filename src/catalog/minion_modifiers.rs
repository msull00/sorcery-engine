//! Passive minion modifiers, cast permissions and triggered effects.

use crate::cards::{CardId, CardType, Keywords};
use crate::resolution::declared_draw::{self, Completion};
use crate::ecs::geometry;
use crate::generated_cards::{BEAST_MINION_TYPE, MINION_TYPES, UNDEAD_MINION_TYPE};
use crate::grid::{Loc, Region, adjacent_area, bit};
use crate::state::{GameState, PlayerId, Unit};

pub(crate) fn static_power_delta(state: &GameState, unit: &Unit) -> i16 {
    if unit.silenced {
        return 0;
    }
    let controller = unit.before_conditional_control();
    match unit.card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::OpponentTurnPowerBonus { bonus }) => {
            if state.active_player != controller {
                bonus
            } else {
                0
            }
        }
        Some(crate::sites::rules::MinionPassive::PowerPerDeadBeast { per_beast }) => {
            state.controlled_cemetery(controller)
                .iter()
                .filter(|card| {
                    card.def().card_type == CardType::Minion
                        && (MINION_TYPES[usize::from(card.0)] & BEAST_MINION_TYPE) != 0
                })
                .count() as i16
                * per_beast
        }
        _ => 0,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AdjacentAlly {
    Evil,
    Ward,
}

// Final power override. Adjacency uses the original square mask, not
// nearby (which would include the source location and check regions).
pub(crate) fn zero_power(state: &GameState, unit: &Unit) -> bool {
    let Some(requirement) = unit.card.zero_unless_adjacent() else {
        return false;
    };
    if unit.silenced {
        return false;
    }
    let allies = crate::ongoing::units().other().allies();
    let controller = unit.before_conditional_control();
    let adj = adjacent_area(unit.sq, state.edges_connected());
    let supported = state.units.iter().any(|other| {
        adj & bit(other.sq) != 0
            && allies.matches(state, unit, other)
            && match requirement {
                AdjacentAlly::Evil => state.treats_as_evil(other, controller),
                AdjacentAlly::Ward => other.ward && !other.is_disabled(),
            }
    });
    !supported && !(matches!(requirement, AdjacentAlly::Ward)
        && geometry::squares(adj).any(|sq| {
            state.sites[usize::from(sq)].is_some_and(|site| {
                !site.is_rubble && site.controller == controller && site.ward
            })
        }))
}

#[derive(Clone, Copy)]
pub(crate) enum KeywordCondition {
    BearOrSiteInCemetery,
    Stealthed,
}

pub(crate) fn conditional_keywords(state: &GameState, unit: &Unit, kw: &mut Keywords) {
    if unit.silenced {
        return;
    }
    for &(condition, grant) in unit.card.conditional_keywords() {
        let active = match condition {
            KeywordCondition::Stealthed => unit.stealth,
            KeywordCondition::BearOrSiteInCemetery => {
                let controller = unit.before_conditional_control();
                state.controlled_cemetery(controller).iter().any(|card| {
                    card.def().card_type == CardType::Site || card.is_cemetery_bear()
                })
            }
        };
        if active {
            kw.0 |= grant;
        }
    }
}

fn enemy_at_site(state: &GameState, player: PlayerId, sq: u8) -> bool {
    state.units.iter().any(|u| {
        u.controller != player
            && u.region != Region::Void
            && (geometry::occupied_squares(u) & bit(sq)) != 0
    })
}

/// "May be cast to any site without enemies": sites added to the player's usual ones.
pub(crate) fn enemy_free_cast_sites(state: &GameState, player: PlayerId, card: CardId) -> u32 {
    if card.minion_passive() != Some(crate::sites::rules::MinionPassive::CastAnySiteWithoutEnemies) {
        return 0;
    }
    state.sites.iter().flatten()
        .filter(|site| !site.is_rubble && !enemy_at_site(state, player, site.sq))
        .fold(0, |mask, site| mask | bit(site.sq))
}

pub(crate) fn cast_site_override(
    state: &GameState,
    player: PlayerId,
    card: CardId,
    own_sites: u32,
) -> Option<u32> {
    let has_enemy_at = |sq: u8| enemy_at_site(state, player, sq);
    match card.minion_passive() {
        Some(crate::sites::rules::MinionPassive::CastAlliedSiteWithEnemy) => {
            let mut sites = own_sites;
            let mut out = 0u32;
            while sites != 0 {
                let sq = sites.trailing_zeros() as u8;
                sites &= sites - 1;
                if has_enemy_at(sq) {
                    out |= bit(sq);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

pub(crate) fn cost_reduction(state: &GameState, player: PlayerId, card: CardId) -> u16 {
    let Some(crate::sites::rules::MinionPassive::LifeCompareCastDiscount { discount, more_life }) =
        card.minion_passive()
    else {
        return 0;
    };
    let Some(own) = state.avatar_of(player) else { return 0 };
    let Some(other) = state.avatar_of(1 - player) else { return 0 };
    let qualifies = if more_life { own.life > other.life } else { own.life < other.life };
    if qualifies { discount } else { 0 }
}

pub(crate) fn sawbones_heals(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar
        && state.units.iter().any(|sb| {
            sb.card.minion_passive() == Some(crate::sites::rules::MinionPassive::HealNearbyAlliesSurvivingDamage)
                && !sb.silenced
                && !sb.is_disabled()
                && sb.controller == unit.controller
                && geometry::in_proximity(state, sb, unit, true)
        })
}

pub(crate) fn flooded_sites(state: &GameState) -> u32 {
    let mut mask = 0u32;
    for unit in &state.units {
        if unit.card.minion_passive() == Some(crate::sites::rules::MinionPassive::FloodOccupiedSite)
            && !unit.silenced
            && !unit.is_disabled()
            && unit.region == Region::Surface
            && state.sites[usize::from(unit.sq)].is_some_and(|s| !s.is_rubble)
        {
            mask |= bit(unit.sq);
        }
    }
    mask
}

pub(crate) fn blocks_enemy_projectile(
    state: &GameState,
    shooter: PlayerId,
    sq: u8,
    regions: u8,
) -> bool {
    state.units.iter().any(|u| {
        u.card.minion_passive() == Some(crate::sites::rules::MinionPassive::GenesisSummonAndBlockProjectiles)
            && !u.silenced
            && !u.is_disabled()
            && u.controller != shooter
            && geometry::locations(state, u)
                .any(|at: Loc| at.sq == sq && (regions & (1 << (at.region as u8))) != 0)
    })
}

pub(crate) fn start_of_turn_bedivere(state: &mut GameState, unit_id: u16, card: CardId, controller: PlayerId) {
    if let Some(crate::generated_rule_permissions::TurnEvent::StartDrawIfEquipped{cards})=card.turn_event() && state.artifacts.iter().any(|a| a.carried_by == Some(unit_id)) {
        declared_draw::start(state, controller, card, cards, Completion::Resume);
    }
}

pub(crate) fn end_of_turn_redcap(state: &mut GameState, unit_id: u16, unless_fought:bool) {
    if let Some(idx) = state.unit_index(unit_id)
        && state.units[idx].turn_actions & Unit::ATTACKED == 0
        && (!unless_fought || state.units[idx].turn_actions & Unit::FOUGHT == 0)
    {
        state.units[idx].request_destruction();
    }
}

pub(crate) fn on_strike_finish(state: &mut GameState, source_id: u16, target_id: u16) {
    if let Some(t_idx) = state.unit_index(target_id) {
        let target = state.units[t_idx];
        if target.card.minion_passive()
            == Some(crate::sites::rules::MinionPassive::DestroyWhenStruck)
            && !target.silenced
            && !target.is_disabled()
            && !target.marked_for_death
        {
            state.units[t_idx].request_destruction();
        }
        let target_is_undead = state.belongs_to(&target, UNDEAD_MINION_TYPE);
        if target_is_undead
            && let Some(s_idx) = state.unit_index(source_id)
        {
            let source = state.units[s_idx];
            if source.card.minion_passive()
                == Some(crate::sites::rules::MinionPassive::UntapAfterStrikingUndead)
                && !source.silenced
                && !source.is_disabled()
            {
                let blocks = state.minion_untap_blocks();
                if s_idx < 64 && blocks & (1u64 << s_idx) == 0 {
                    state.untap_at(s_idx);
                }
            }
        }
    }
}
