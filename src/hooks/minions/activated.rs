use crate::cards::{CardType, Elements, Keywords, Thresholds};
use crate::catalog::area_effects::Grid;
use crate::catalog::damage_allocation::{Reach, grid_hits};
use crate::catalog::minion_conditions::{
    banish_artifact_id, banish_cemetery_card,
};
use crate::catalog::minion_genesis as special;
use crate::effects::{
    EffectCtx, burrow_minion, conjure_artifact, deal_damage_from_effect,
    move_unit_to, tap_unit_id, unit_ward_blocks, untap_unit,
};
use crate::engine::{Activation, draw_spellbook, strike_unit};
use crate::ecs::geometry;
use crate::grid::{
    CardinalDirection, GRID_H, GRID_W, Region, adjacent_area, adjacent_mask, bit, nearby_mask, sq_of, xy_of,
};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::state::{GameState, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UnitActivatedSpec {
    pub(crate) once_per_turn: bool,
    pub(crate) effect: UnitActivated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitActivated {
    LureAdjacentEnemy { damage: i16, heal: i16 },
    BreakStealthDestroyNearby { artifacts: bool, disabled_minions: bool },
    BreakStealthDisableNearby { other: bool },
    TapDragAdjacent { may_strike: bool },
    FireSitesAreFireballsThisTurn,
    EncaseNearbyMinionInIce {
        mana_cost: u8,
        air_threshold: u8,
        water_threshold: u8,
    },
    TapBanishDeadFireMinionsShootProjectile,
    TapTeleportToBurrowTappedMinion,
    PullNearbyEnemyAndTap,
    TapCardinalMoveAndStrikeUntapped {
        steps: u8,
    },
    PayManaDrawSpell {
        mana_cost: u8,
        count: usize,
    },
    PayManaGainTempPower {
        mana_cost: u8,
        bonus: i8,
    },
    UntapAlliedMinion,
    SacrificeUntapAdjacentEvilAlly,
    AcquireArtifact(crate::cards::CardId),
    BanishDocumentOrCemeteryMagic,
    BanishDeadMinionPeekTopSpell,
    DiscardWaterSiteUntapSelf,
    DiscardSpellDamageRandomOtherHere {
        damage: i16,
    },
    TapBanishDeadMinionDamageLocation {
        range: u8,
        damage: i16,
    },
    TapFacingGrid { grid: Grid },
    TapNearbyEnemySkipUntap,
    TeleportNearbyAndTapOthers,
    FlyToWoundedMinion,
}

fn others_here<'a>(state: &'a GameState, source: &'a Unit) -> impl Iterator<Item = u16> + 'a {
    state.units.iter()
        .filter(|unit| unit.id != source.id && geometry::units_share_location(state, source, unit))
        .map(|unit| unit.id)
}

fn fire_minion(card: crate::cards::CardId) -> bool {
    let def = card.def();
    def.card_type == CardType::Minion && (def.elements.0 & Elements::FIRE != 0 || def.thresholds.fire > 0)
}

use crate::hooks::{can_tap_for_ability, tap_source};

pub(crate) fn run_choices(
    state: &GameState,
    unit: &Unit,
    offer: &mut dyn FnMut(Activation),
) {
    let Some(spec) = unit.card.unit_activated() else {
        return;
    };
    choices_for(state, unit, spec.effect, offer);
}

pub(crate) fn run_resolve(state: &mut GameState, ctx: &EffectCtx, input: Activation) {
    let Some(spec) = ctx.source_card.unit_activated() else {
        return;
    };
    resolve_for(state, ctx, input, spec.effect);
}

pub(crate) fn choices_for(
    state: &GameState,
    unit: &Unit,
    effect: UnitActivated,
    offer: &mut dyn FnMut(Activation),
) {
    let mut add = |target_sq, target_unit| offer(Activation::Printed { slot: 0, target_sq, target_unit });
    match effect {
        UnitActivated::BreakStealthDestroyNearby { .. } | UnitActivated::BreakStealthDisableNearby { .. } => special::break_stealth_choices(state,unit,&mut add),
        UnitActivated::TapDragAdjacent { may_strike } => special::drag_choices(state,unit,may_strike,&mut add),
        UnitActivated::LureAdjacentEnemy { .. } => special::lure_choices(state,unit,&mut add),
        UnitActivated::FireSitesAreFireballsThisTurn => {
            if !unit.tapped && !unit.is_disabled() {
                add(None, None);
            }
        }
        UnitActivated::EncaseNearbyMinionInIce {
            mana_cost,
            air_threshold,
            water_threshold,
        } => {
            if unit.is_disabled()
                || state.available_mana(unit.controller) < u16::from(mana_cost)
                || !state.thresholds_of(unit.controller).meets(Thresholds {
                    air: air_threshold,
                    earth: 0,
                    fire: 0,
                    water: water_threshold,
                })
            {
                return;
            }
            for target in &state.units {
                if !target.is_avatar
                    && geometry::in_proximity(state, unit, target, true)
                    && state.can_see_unit(unit, target)
                {
                    add(None, Some(target.id));
                }
            }
        }
        UnitActivated::TapBanishDeadFireMinionsShootProjectile => {
            let owner = state.effective_cemetery_owner(unit.controller);
            if !can_tap_for_ability(state, unit)
                || !state.players[usize::from(owner)].cemetery.iter().copied().any(fire_minion)
            {
                return;
            }
            for direction in CardinalDirection::ALL {
                offer(Activation::Aim(direction));
            }
        }
        UnitActivated::TapTeleportToBurrowTappedMinion => {
            if !can_tap_for_ability(state, unit) {
                return;
            }
            for target in &state.units {
                if !target.is_avatar && target.id != unit.id && target.tapped
                    && state.can_see_unit(unit, target)
                    && geometry::locations(state, unit).any(|at| geometry::shares_region(state, at, target))
                {
                    add(None, Some(target.id));
                }
            }
        }
        UnitActivated::PullNearbyEnemyAndTap => {
            for target in &state.units {
                if target.controller != unit.controller
                    && !geometry::units_share_location(state, unit, target)
                    && geometry::in_proximity(state, unit, target, true)
                    && state.can_see_unit(unit, target)
                {
                    let steps = crate::casting::reactions::closer_steps(state, target, unit);
                    if steps.len() > 1 {
                        for step in steps {
                            add(Some(step.sq), Some(target.id));
                        }
                    } else {
                        add(None, Some(target.id));
                    }
                }
            }
        }
        UnitActivated::TapCardinalMoveAndStrikeUntapped { steps } => {
            if !can_tap_for_ability(state, unit) {
                return;
            }
            let (x, y) = xy_of(unit.sq);
            let dirs: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
            for (dx, dy) in dirs {
                let mut nx = x as i8;
                let mut ny = y as i8;
                let mut last_sq = None;
                for _ in 0..steps {
                    nx += dx;
                    ny += dy;
                    if nx >= 0 && nx < GRID_W as i8 && ny >= 0 && ny < GRID_H as i8 {
                        last_sq = Some(sq_of(nx as usize, ny as usize));
                    } else {
                        break;
                    }
                }
                if let Some(sq) = last_sq {
                    add(Some(sq), None);
                }
            }
        }
        UnitActivated::PayManaDrawSpell { mana_cost, .. }
        | UnitActivated::PayManaGainTempPower { mana_cost, .. } => {
            if state.available_mana(unit.controller) >= u16::from(mana_cost) {
                add(None, None);
            }
        }
        UnitActivated::UntapAlliedMinion => {
            for target in &state.units {
                if !target.is_avatar && target.controller == unit.controller && target.tapped {
                    add(None, Some(target.id));
                }
            }
        }
        UnitActivated::SacrificeUntapAdjacentEvilAlly => {
            let adj = adjacent_area(unit.sq, state.edges_connected());
            for target in &state.units {
                if target.id != unit.id
                    && target.controller == unit.controller
                    && target.tapped
                    && target.region == unit.region
                    && (adj & bit(target.sq)) != 0
                    && state.unit_keywords(target).has(Keywords::EVIL)
                {
                    add(None, Some(target.id));
                }
            }
        }
        UnitActivated::AcquireArtifact(_) => {
            add(None, None);
        }
        UnitActivated::BanishDocumentOrCemeteryMagic | UnitActivated::BanishDeadMinionPeekTopSpell => {
            let kind = if effect == UnitActivated::BanishDocumentOrCemeteryMagic {
                for artifact in &state.artifacts {
                    if artifact.card.is_document() {
                        add(None, Some(artifact.id));
                    }
                }
                CardType::Magic
            } else {
                CardType::Minion
            };
            for owner in [0u8, 1] {
                if crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, unit.controller) {
                    continue;
                }
                for (index, card) in state.players[usize::from(owner)].cemetery.iter().enumerate() {
                    if card.def().card_type == kind {
                        offer(Activation::BanishFromCemetery { owner, index });
                    }
                }
            }
        }
        UnitActivated::DiscardWaterSiteUntapSelf | UnitActivated::DiscardSpellDamageRandomOtherHere { .. } => {
            let water = effect == UnitActivated::DiscardWaterSiteUntapSelf;
            if (water && !unit.tapped) || (!water && others_here(state, unit).next().is_none()) {
                return;
            }
            for (hand_idx, card) in state.players[usize::from(unit.controller)].hand.iter().enumerate() {
                let def = card.def();
                let eligible = if water {
                    def.card_type == CardType::Site && def.is_water_site
                } else {
                    def.card_type != CardType::Site
                };
                if eligible {
                    offer(Activation::Discard { hand_idx });
                }
            }
        }
        UnitActivated::TapBanishDeadMinionDamageLocation { range, .. } => {
            if !can_tap_for_ability(state, unit) {
                return;
            }
            let terrain = state.terrain_masks();
            let mut reachable = geometry::occupied_squares(unit);
            let mut frontier = reachable;
            for _ in 0..range {
                let adjacent = geometry::squares(frontier)
                    .fold(0, |mask, sq| mask | adjacent_mask(sq, terrain.wrap));
                frontier = adjacent & !reachable & terrain.locations(unit.region);
                reachable |= frontier;
            }
            for (payment, _) in crate::cemetery::dead_minions(state, unit.controller) {
                for sq in geometry::squares(reachable) {
                    offer(Activation::BanishAt {
                        owner: payment.owner, index: payment.index, at: crate::grid::Loc { sq, region: unit.region },
                    });
                }
            }
        }
        UnitActivated::TapFacingGrid { .. } => {
            if can_tap_for_ability(state, unit) {
                add(None, None);
            }
        }
        UnitActivated::TapNearbyEnemySkipUntap => {
            for target in &state.units {
                if !target.is_avatar
                    && target.controller != unit.controller
                    && geometry::in_proximity(state, unit, target, true)
                    && state.can_see_unit(unit, target)
                {
                    add(None, Some(target.id));
                }
            }
        }
        UnitActivated::TeleportNearbyAndTapOthers => {
            let mut nearby = nearby_mask(unit.sq, state.edges_connected()) & !bit(unit.sq);
            while nearby != 0 {
                let sq = nearby.trailing_zeros() as u8;
                nearby &= nearby - 1;
                add(Some(sq), None);
            }
        }
        UnitActivated::FlyToWoundedMinion => {
            for target in &state.units {
                if !target.is_avatar
                    && target.damage > 0
                    && target.region != Region::Void
                    && (target.sq != unit.sq || target.region != unit.region)
                {
                    add(Some(target.sq), Some(target.id));
                }
            }
        }
    }
}

fn resolve_for(state: &mut GameState, ctx: &EffectCtx, input: Activation, effect: UnitActivated) {
    match effect {
        UnitActivated::BreakStealthDestroyNearby { artifacts, disabled_minions } => special::destroy_nearby(state,ctx,artifacts,disabled_minions),
        UnitActivated::BreakStealthDisableNearby { other } => special::disable_nearby(state,ctx,other),
        UnitActivated::TapDragAdjacent { may_strike } => special::tap_drag(state,ctx,may_strike),
        UnitActivated::LureAdjacentEnemy { damage,heal } => special::lure_enemy(state,ctx,damage,heal),
        UnitActivated::FireSitesAreFireballsThisTurn => {
            if tap_source(state, ctx) {
                state.activate_avatar_of_fire(ctx.controller);
            }
        }
        UnitActivated::EncaseNearbyMinionInIce { mana_cost, .. } => {
            let Some(tid) = ctx.target_unit else { return };
            let Some(ti) = state.unit_index(tid) else {
                return;
            };
            if !state.units[ti].is_avatar && state.pay_mana(ctx.controller, mana_cost)
                && !unit_ward_blocks(&mut state.units[ti], ctx.controller)
            {
                state.units[ti].disabled = true;
                state.encase_in_ice(tid, ctx.controller);
            }
        }
        UnitActivated::TapBanishDeadFireMinionsShootProjectile => {
            let Activation::Aim(direction) = input else { return };
            let Some(slot) = ctx.source_unit.and_then(|id| state.unit_index(id)) else { return };
            if !tap_source(state, ctx) {
                return;
            }
            let owner = state.effective_cemetery_owner(ctx.controller);
            let mut damage = 0i16;
            state.players[usize::from(owner)].banish_cemetery_where(|card| {
                if !fire_minion(card) {
                    return false;
                }
                damage = damage.saturating_add(i16::from(card.def().thresholds.fire));
                true
            });
            let origin = state.units[slot];
            let shot = crate::combat::projectile::UnitShot::new(damage).facing(direction);
            crate::combat::projectile::queue_unit_shot(
                state, ctx.controller, &origin, shot, Some(crate::cards::Element::Fire),
            );
        }
        UnitActivated::TapTeleportToBurrowTappedMinion => {
            let Some(uid) = ctx.source_unit else { return };
            let Some(tid) = ctx.target_unit else { return };
            if !tap_source(state, ctx) {
                return;
            }
            let Some(ti) = state.unit_index(tid) else {
                return;
            };
            if unit_ward_blocks(&mut state.units[ti], ctx.controller) {
                return;
            }
            let target_sq = state.units[ti].sq;
            move_unit_to(state, uid, target_sq, Region::Surface);
            burrow_minion(state, ctx.controller, tid);
        }
        UnitActivated::PullNearbyEnemyAndTap => {
            let Some(tid) = ctx.target_unit else { return };
            let Some(ti) = state.unit_index(tid) else { return };
            if unit_ward_blocks(&mut state.units[ti], ctx.controller) {
                return;
            }
            let target = state.units[ti];
            let step = ctx.source_unit.and_then(|id| state.live_unit(id)).and_then(|source| {
                crate::casting::reactions::closer_steps(state, &target, &source)
                    .into_iter()
                    .find(|step| ctx.target_sq.is_none_or(|sq| sq == step.sq))
            });
            tap_unit_id(state, tid);
            if let Some(leg) = step.and_then(|step| Leg::along(state, tid, &[step])) {
                crate::catalog::forced_travel::queue(
                    state, ForcedMovement::new(ctx.controller, [leg.lure()], Tail::None),
                );
            }
        }
        UnitActivated::TapCardinalMoveAndStrikeUntapped { .. } => {
            let Some(uid) = ctx.source_unit else { return };
            let Some(dest_sq) = ctx.target_sq else { return };
            if !tap_source(state, ctx) {
                return;
            }
            let (sx, sy) = xy_of(ctx.sq);
            let (tx, ty) = xy_of(dest_sq);
            let dx = (tx as i8 - sx as i8).signum();
            let dy = (ty as i8 - sy as i8).signum();
            let steps = (tx as i8 - sx as i8).abs().max((ty as i8 - sy as i8).abs());
            let mut cx = sx as i8;
            let mut cy = sy as i8;
            for _ in 0..steps {
                if state.unit_index(uid).is_none() {
                    break;
                }
                cx += dx;
                cy += dy;
                let sq = sq_of(cx as usize, cy as usize);
                move_unit_to(state, uid, sq, ctx.region);
                let untapped: Vec<u16> = state
                    .units
                    .iter()
                    .filter(|u| u.id != uid && u.sq == sq && u.region == ctx.region && !u.tapped)
                    .map(|u| u.id)
                    .collect();
                for tid in untapped {
                    if state.unit_index(uid).is_none() {
                        break;
                    }
                    strike_unit(state, uid, tid);
                }
            }
        }
        UnitActivated::PayManaDrawSpell { mana_cost, count } => {
            if state.pay_mana(ctx.controller, mana_cost) {
                draw_spellbook(state, ctx.controller, count);
            }
        }
        UnitActivated::PayManaGainTempPower { mana_cost, bonus } => {
            if state.pay_mana(ctx.controller, mana_cost)
                && let Some(uid) = ctx.source_unit
                && let Some(ui) = state.unit_index(uid)
            {
                state.units[ui].temp_power = state.units[ui].temp_power.saturating_add(bonus);
            }
        }
        UnitActivated::UntapAlliedMinion => {
            if let Some(tid) = ctx.target_unit {
                untap_unit(state, tid);
            }
        }
        UnitActivated::SacrificeUntapAdjacentEvilAlly => {
            if let Some(uid) = ctx.source_unit {
                crate::effects::sacrifice_minion(state, uid);
            }
            if let Some(tid) = ctx.target_unit {
                untap_unit(state, tid);
            }
        }
        UnitActivated::AcquireArtifact(token) => {
            if let Some(uid) = ctx.source_unit {
                conjure_artifact(
                    state,
                    token,
                    ctx.controller,
                    ctx.sq,
                    ctx.region,
                    Some(uid),
                );
            }
        }
        UnitActivated::BanishDocumentOrCemeteryMagic => match input {
            Activation::Printed { target_unit: Some(artifact_id), .. } => {
                banish_artifact_id(state, artifact_id);
            }
            Activation::BanishFromCemetery { owner, index } => {
                banish_cemetery_card(state, owner, index);
            }
            _ => {}
        },
        UnitActivated::BanishDeadMinionPeekTopSpell => {
            if let Activation::BanishFromCemetery { owner, index } = input
                && banish_cemetery_card(state, owner, index).is_some()
            {
                crate::sites::river_genesis::offer_bottom(state, ctx.controller, ctx.source_card, false);
            }
        }
        UnitActivated::DiscardWaterSiteUntapSelf => {
            let Activation::Discard { hand_idx } = input else { return };
            crate::effects::discard_at(state, ctx.controller, hand_idx);
            if let Some(uid) = ctx.source_unit {
                untap_unit(state, uid);
            }
        }
        UnitActivated::DiscardSpellDamageRandomOtherHere { damage } => {
            let Activation::Discard { hand_idx } = input else { return };
            crate::effects::discard_at(state, ctx.controller, hand_idx);
            let Some(i) = ctx.source_unit.and_then(|id| state.unit_index(id)) else { return };
            let targets: smallvec::SmallVec<[u16; 8]> = others_here(state, &state.units[i]).collect();
            if !targets.is_empty() {
                let pick = (state.next_rand() as usize) % targets.len();
                deal_damage_from_effect(state, ctx, [(targets[pick], damage)]);
            }
        }
        UnitActivated::TapBanishDeadMinionDamageLocation { damage, .. } => {
            let Activation::BanishAt { owner, index, at } = input else { return };
            if !tap_source(state, ctx) || banish_cemetery_card(state, owner, index).is_none() {
                return;
            }
            if crate::catalog::targeted_magic::site_ward_blocks(state, ctx.controller, at.sq) {
                return;
            }
            let targets: smallvec::SmallVec<[(u16, i16); 8]> = state.units.iter()
                .filter(|unit| geometry::occupies(state, unit, at))
                .map(|unit| (unit.id, damage))
                .collect();
            if !targets.is_empty() {
                deal_damage_from_effect(state, ctx, targets);
            }
        }
        UnitActivated::TapFacingGrid { grid } => {
            if !tap_source(state, ctx) {
                return;
            }
            let facing = if ctx.controller == 0 { CardinalDirection::North } else { CardinalDirection::South };
            let cells = grid.around(ctx.sq, facing);
            let hits = grid_hits(state, *ctx, &cells, Reach::SameRegion, |_| true);
            if !hits.is_empty() {
                deal_damage_from_effect(state, ctx, hits);
            }
        }
        UnitActivated::TapNearbyEnemySkipUntap => {
            if let Some(ti) = ctx.target_unit.and_then(|id| state.unit_index(id))
                && !unit_ward_blocks(&mut state.units[ti], ctx.controller)
            {
                state.units[ti].tapped = true;
                state.units[ti].skip_untap = true;
            }
        }
        UnitActivated::TeleportNearbyAndTapOthers => {
            let Some(uid) = ctx.source_unit else { return };
            let Some(dest_sq) = ctx.target_sq else { return };
            move_unit_to(state, uid, dest_sq, ctx.region);
            let to_tap: Vec<u16> = state
                .units
                .iter()
                .filter(|u| u.id != uid && u.sq == dest_sq && u.region == ctx.region && !u.tapped)
                .map(|u| u.id)
                .collect();
            for tid in to_tap {
                tap_unit_id(state, tid);
            }
        }
        UnitActivated::FlyToWoundedMinion => {
            if let Some(uid) = ctx.source_unit
                && let Some(tid) = ctx.target_unit
                && let Some(ti) = state.unit_index(tid)
            {
                let dest_sq = state.units[ti].sq;
                let dest_reg = state.units[ti].region;
                move_unit_to(state, uid, dest_sq, dest_reg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{card_by_name, named};
    use crate::effects::summon_token;

    fn test_state() -> GameState {
        let mut state = crate::hooks::test_realm(&[7]);
        state.players[0].mana_gained = 5;
        state
    }

    #[test]
    fn pay_mana_gain_temp_power_honours_cost_and_bonus() {
        let mut state = test_state();
        let uid = summon_token(&mut state, named::Skeleton, 0, 7, Region::Surface).unwrap();
        let ctx = EffectCtx::from_unit(&state.live_unit(uid).unwrap());
        let start_mana = state.available_mana(0);
        resolve_for(
            &mut state,
            &ctx,
            Activation::Printed { slot: 0, target_sq: ctx.target_sq, target_unit: ctx.target_unit },
            UnitActivated::PayManaGainTempPower {
                mana_cost: 2,
                bonus: 4,
            },
        );
        assert_eq!(state.available_mana(0), start_mana - 2);
        let ui = state.unit_index(uid).unwrap();
        assert_eq!(state.units[ui].temp_power, 4);
    }

    #[test]
    fn pay_mana_draw_spell_honours_cost_and_count() {
        let mut state = test_state();
        let bolt = card_by_name("Lightning Bolt").unwrap();
        state.players[0].spellbook.extend([bolt, bolt, bolt]);
        let ctx = EffectCtx {
            source_card: named::Skeleton,
            source_unit: None,
            controller: 0,
            sq: 7,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        };
        let start_mana = state.available_mana(0);
        resolve_for(
            &mut state,
            &ctx,
            Activation::Printed { slot: 0, target_sq: ctx.target_sq, target_unit: ctx.target_unit },
            UnitActivated::PayManaDrawSpell {
                mana_cost: 3,
                count: 2,
            },
        );
        assert_eq!(state.available_mana(0), start_mana - 3);
        assert_eq!(state.players[0].hand.len(), 2);
        assert_eq!(state.players[0].spellbook.len(), 1);
    }

    #[test]
    fn discard_spell_damage_random_other_here_honours_damage() {
        let mut state = test_state();
        let bolt = card_by_name("Lightning Bolt").unwrap();
        state.players[0].hand.push(bolt);
        let src = summon_token(&mut state, named::Skeleton, 0, 7, Region::Surface).unwrap();
        let tgt = summon_token(&mut state, named::Skeleton, 1, 7, Region::Surface).unwrap();
        let ctx = EffectCtx::from_unit(&state.live_unit(src).unwrap());
        resolve_for(
            &mut state,
            &ctx,
            Activation::Discard { hand_idx: 0 },
            UnitActivated::DiscardSpellDamageRandomOtherHere { damage: 5 },
        );
        let ti = state.unit_index(tgt).unwrap();
        assert_eq!(state.units[ti].damage, 5);
        assert!(state.players[0].hand.is_empty());
    }
}
