//! Catalog Magic spell implementations sharing ECS lifecycle, damage, draw, and summon primitives.

use super::selection::squares;
use crate::actions::locations_within_two_steps;
use crate::cards::{CardId, Elements, Keywords, Rarity};
use crate::resolution::declared_draw::{self, Completion};
use crate::ecs::geometry;
use crate::ecs::lifecycle::{
    ArtifactDestination, ArtifactOrder, UnitDestination, banish_aura, dispel_aura,
    extract_unit_at, remove_artifact_at,
};
use crate::effects::{
    AreaHits, EffectCtx, Healing, ScriptRegistry, TargetSpec, TraceHit, banish_minion,
    destroy_site, heal_unit, unit_ward_blocks,
};
use crate::engine::{DeckChoice, check_state_based_with};
use crate::generated_cards::{
    DEMON_MINION_TYPE, DRAGON_MINION_TYPE, MORTAL_MINION_TYPE, SPIRIT_MINION_TYPE,
    UNDEAD_MINION_TYPE,
};
use crate::generated_effects::CARD_IR;
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Unit};
use crate::summon;

/// Effective targeting specification for Magic spells.
pub(crate) fn target_spec(card: CardId) -> TargetSpec {
    crate::catalog::spell_sequences::target_spec(card)
        .unwrap_or(CARD_IR[card.0 as usize].target)
}

/// An explicit site or location target. The printed selector distinguishes
/// targeting from choosing at the same range (e.g. Exorcism and Unravel).
pub(crate) fn targets_ground(card: CardId) -> bool {
    if card.magic_rule().is_some() {
        return card.magic_targets_ground();
    }
    matches!(
        target_spec(card),
        TargetSpec::Site
            | TargetSpec::AnySite
            | TargetSpec::WaterSite
            | TargetSpec::LandSite
            | TargetSpec::SiteWithinTwoSteps
            | TargetSpec::Square
            | TargetSpec::LocationWithinTwoSteps
            | TargetSpec::RandomUnitAtLocation
            | TargetSpec::PushLocation(_)
            | TargetSpec::GroupLocation(_)
    )
}

/// Printed unit targets require both visibility to the caster and permission
/// to be targeted by the spell itself. The caster's rarity is irrelevant.
pub(crate) fn can_target_unit(state: &GameState, caster: &Unit, spell: CardId, unit: &Unit) -> bool {
    can_target_unit_from(state, caster.id, caster.controller, spell, unit)
}

pub(super) fn can_target_unit_from(
    state: &GameState, caster: u16, player: PlayerId, spell: CardId, unit: &Unit,
) -> bool {
    state.can_see_unit_from(caster, player, unit)
        && !state.unit_protected_from_magic(unit)
        && !unit.protected_from_card(state, spell)
}

/// An ally acting at a spell's instruction need not be ready, but a disabled
/// minion cannot act. A different rule applies when the spell acts on a unit.
pub(crate) fn ally_can_act(player: PlayerId, unit: &Unit) -> bool {
    unit.controller == player && !unit.is_disabled()
}

/// A spell can specify one portion of an oversized ally for "its site".
pub(super) fn acting_ally_at_site(state: &GameState, ctx: &EffectCtx) -> Option<(usize, Loc)> {
    let index = state.unit_index(ctx.target_unit?)?;
    let ally = &state.units[index];
    if !ally_can_act(ctx.controller, ally) {
        return None;
    }
    let sq = ctx.target_sq.unwrap_or(ally.sq);
    state.sites[usize::from(sq)]?;
    let at = geometry::locations(state, ally).find(|at| at.sq == sq && at.region != Region::Void)?;
    Some((index, at))
}

pub(crate) fn region_sites(terrain: crate::grid::TerrainMasks, region: Region) -> u32 {
    match region {
        Region::Void => 0,
        _ => terrain.locations(region),
    }
}

pub(super) fn offer_sites(
    state: &GameState,
    sites: u32,
    add: &mut impl FnMut(Option<u8>, Option<u16>),
) {
    for sq in squares(sites) {
        if state.sites[usize::from(sq)].is_some() {
            add(Some(sq), None);
        }
    }
}

/// Enumerate valid explicit targets for catalog Magic target specs.
pub(crate) fn magic_choices(
    spec: TargetSpec,
    state: &GameState,
    caster: &Unit,
    spell: CardId,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    let origin = Loc {
        sq: caster.sq,
        region: caster.region,
    };
    let wrap = state.edges_connected();
    let terrain = state.terrain_masks();
    match spec {
        TargetSpec::Boil | TargetSpec::Extinguish => {
            let mut sites = locations_within_two_steps(state, origin);
            if matches!(spec, TargetSpec::Boil) {
                sites &= terrain.water;
            }
            offer_sites(state, sites, &mut add);
        }
        TargetSpec::NearbySite => {
            let sites = nearby_mask(caster.sq, wrap) & region_sites(terrain, caster.region);
            offer_sites(state, sites, &mut add);
        }
        TargetSpec::Sleep => {
            let area = locations_within_two_steps(state, origin);
            for unit in &state.units {
                if !unit.is_avatar
                    && geometry::overlaps_area(state, unit, origin, area)
                    && can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::Incinerate => {
            let mut area = nearby_mask(caster.sq, wrap);
            let origin_regions = geometry::regions_at(state, origin);
            for unit in &state.units {
                if unit.controller == caster.controller
                    && !unit.is_avatar
                    && state.effective_minion_types(unit) & DRAGON_MINION_TYPE != 0
                {
                    for loc in geometry::locations(state, unit) {
                        if origin_regions & geometry::regions_at(state, loc) != 0 {
                            area |= nearby_mask(loc.sq, wrap);
                        }
                    }
                }
            }
            let valid_squares = match caster.region {
                Region::Surface => terrain.land | terrain.water,
                Region::Underground => terrain.land,
                Region::Underwater => terrain.water,
                Region::Void => terrain.void,
            };
            for sq in squares(area & valid_squares) {
                add(Some(sq), None);
            }
        }
        TargetSpec::CastIntoExile => {
            let allied_sites = state.site_owner_mask(caster.controller);
            for unit in &state.units {
                if !unit.is_avatar
                    && geometry::overlaps_area(state, unit, origin, allied_sites)
                    && can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        _ => {}
    }
}

/// Consume an opposing Ward only when resolving a chosen unit, never when offering targets.
pub(super) fn unblocked_target(state: &mut GameState, ctx: &EffectCtx) -> Option<(u16, usize)> {
    let id = ctx.target_unit?;
    let idx = state.unit_index(id)?;
    let target = &state.units[idx];
    (!state.unit_protected_from_magic(target)
        && !target.protected_from_card(state, ctx.source_card)
        && ctx.source_unit.is_none_or(|caster| state.can_see_unit_from(caster, ctx.controller, target))
        && !unit_ward_blocks(&mut state.units[idx], ctx.controller)).then_some((id, idx))
}

pub(super) fn record_magic_credit(state: &mut GameState, ctx: &EffectCtx) {
    state
        .kill_credit
        .record(crate::ecs::credit::Cause::Magic, ctx.source_unit, None);
}

/// Physical spells move to the cemetery before their effect, copies have no card to move.
pub(super) fn cast_preamble<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) {
    ctx.begin_cast::<TRACE>(state, trace);
    finish_physical(state, (!copied).then_some((ctx.source_card, owner)));
}

pub(super) fn begin_immediate<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) {
    cast_preamble::<TRACE>(state, ctx, owner, copied, trace);
    record_magic_credit(state, ctx);
}

/// Shared tail of immediate-resolution spells.
pub(super) fn finish_immediate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    check_state_based_with::<TRACE, R>(state, registry, trace);
    true
}

/// Group-damage spells keep their card in escrow via ProgramFrame until damage prevention finishes.
pub(super) fn resolve_group_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    record_magic_credit(state, &ctx);
    crate::ecs::program::resolve_declared_damage::<TRACE, R>(
        state,
        ctx,
        (!copied).then_some((ctx.source_card, owner)),
        registry,
        trace,
    );
    true
}

/// Draw `count` declared cards, or finish the spell outright when there is nothing to draw.
pub(super) fn declared_draw_or_finish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    count: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let card = ctx.source_card;
    if count > 0 {
        let completion = if copied {
            Completion::Resume
        } else {
            Completion::ResolveSpell { owner }
        };
        declared_draw::start(state, ctx.controller, card, count, completion);
        declared_draw::resume::<TRACE, R>(state, registry, trace);
    } else {
        finish_physical(state, (!copied).then_some((card, owner)));
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    true
}

/// Disable every modifiable unit matching `pred` until the caster's next turn start.
fn freeze_units_where(
    state: &mut GameState,
    ctx: &EffectCtx,
    pred: impl Fn(&GameState, &Unit) -> bool,
) {
    let expiry = 1u8 << ctx.controller;
    let mut modified = false;
    for i in 0..state.units.len() {
        if pred(state, &state.units[i])
            && !state.unit_cannot_be_modified(&state.units[i])
            && !state.unit_protected_from_non_unit(&state.units[i])
        {
            state.units[i].add_disable_until_start(expiry);
            modified = true;
        }
    }
    if modified {
        state.refresh_ongoing_effects();
    }
}

use crate::generated_rule_permissions::magic::{
    DamageArea, MagicRule, Prelude, Sites, Tribe,
};

impl Tribe {
    fn mask(self) -> u32 {
        match self {
            Self::Mortal => MORTAL_MINION_TYPE,
            Self::Undead => UNDEAD_MINION_TYPE,
            Self::DemonOrUndead => DEMON_MINION_TYPE | UNDEAD_MINION_TYPE,
        }
    }
}

/// The spell's damage, less what a Ward stops. A Ward that is there as the
/// spell resolves takes the damage, even though being disabled then removes it.
fn shielded_hits(state: &GameState, ctx: &EffectCtx) -> Vec<(u16, i16)> {
    let Some(MagicRule::Damage { area, amount, .. }) = ctx.source_card.magic_rule() else { return Vec::new() };
    damage_hits(state, ctx, area, amount).iter().copied()
        .filter(|&(id, _)| state.live_unit(id).is_some_and(|unit| !unit.ward))
        .collect()
}

pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(rule) = ctx.source_card.magic_rule() else {
        return false;
    };
    match rule {
        MagicRule::Damage { before, .. } => {
            ctx.begin_cast::<TRACE>(state, trace);
            match before {
                Prelude::DisableHere => {
                    let here = Loc {
                        sq: ctx.sq,
                        region: ctx.region,
                    };
                    let hits = shielded_hits(state, &ctx);
                    freeze_units_where(state, &ctx, |s, u| !u.is_avatar && unit_at_loc(s, u, here));
                    record_magic_credit(state, &ctx);
                    let zone = crate::unit_magic::FinalZone::resolved(ctx.source_card, owner, copied);
                    crate::damage::scripted::start_effect::<TRACE, R>(
                        state, ctx, hits, crate::damage::scripted::Return::Spell(zone), registry, trace,
                    );
                    return true;
                }
                Prelude::DestroyBelow => destroy_below_sites::<TRACE>(state, ctx.controller, trace),
                Prelude::NoChange => {}
            }
            return resolve_group_damage::<TRACE, R>(
                state, ctx, owner, copied, registry, trace,
            );
        }
        MagicRule::Summon { token, sites } => {
            ctx.begin_cast::<TRACE>(state, trace);
            let physical = (!copied).then_some((ctx.source_card, owner));
            let sites = match sites {
                Sites::NearAvatar => {
                    let Some(avatar) = state.avatar_of(ctx.controller) else {
                        finish_physical(state, physical);
                        check_state_based_with::<TRACE, R>(state, registry, trace);
                        return true;
                    };
                    geometry::surrounding_squares(
                        geometry::occupied_squares(avatar), state.edges_connected(), true,
                    ) & site_mask(state)
                }
                Sites::BorderingEnemy => summon::sites_bordering_enemy(state, ctx.controller, false),
            };
            summon::summon_tokens_at_sites::<TRACE, R>(
                state,
                ctx,
                sites,
                token,
                physical,
                registry,
                trace,
            );
            return true;
        }
        MagicRule::DrawPerUniqueAlly => {
            ctx.begin_cast::<TRACE>(state, trace);
            let count = state
                .units
                .iter()
                .filter(|u| !u.is_avatar && u.controller == ctx.controller && u.card.def().rarity == Rarity::Unique)
                .count()
                .min(u8::MAX as usize) as u8;
            return declared_draw_or_finish::<TRACE, R>(
                state, ctx, owner, copied, count, registry, trace,
            );
        }
        MagicRule::DrawPerAlliedMinionRarity => {
            ctx.begin_cast::<TRACE>(state, trace);
            let mut mask = 0u8;
            for u in &state.units {
                if u.controller == ctx.controller && !u.is_avatar {
                    mask |= match u.card.def().rarity {
                        Rarity::Ordinary => 1 << 0,
                        Rarity::Exceptional => 1 << 1,
                        Rarity::Elite => 1 << 2,
                        Rarity::Unique => 1 << 3,
                    };
                }
            }
            let count = mask.count_ones() as u8;
            return declared_draw_or_finish::<TRACE, R>(
                state, ctx, owner, copied, count, registry, trace,
            );
        }
        _ => {}
    }

    // The Crematory can leave in the destruction it replaces. Check the spell separately.
    let defer_spell = matches!(
        rule,
        MagicRule::DestroyEverything | MagicRule::DestroyUniqueOrElite
    ) && crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    if defer_spell {
        ctx.begin_cast::<TRACE>(state, trace);
        record_magic_credit(state, &ctx);
    } else {
        begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
    }
    match rule {
        MagicRule::WardAlliesAtTargetSite => {
            if let Some(sq) = ctx.target_sq {
                for i in 0..state.units.len() {
                    let u = &state.units[i];
                    if u.controller == ctx.controller
                        && !u.is_avatar
                        && geometry::occupied_squares(u) & bit(sq) != 0
                        && !state.unit_protected_from_non_unit(u)
                    {
                        state.grant_ward_at(i);
                    }
                }
            }
        }
        MagicRule::KillMinionsAtTargetWaterSite => {
            if let Some(sq) = ctx.target_sq {
                mark_minions_where(state, |_, u| geometry::occupied_squares(u) & bit(sq) != 0);
            }
        }
        MagicRule::RemoveAtLocation {
            tribe,
            banish,
            destroy_artifacts,
        } => {
            if let Some(sq) = ctx.target_sq {
                let target = Loc {
                    sq,
                    region: ctx.region,
                };
                let matches = |s: &GameState, u: &Unit| {
                    unit_at_loc(s, u, target) && (s.effective_minion_types(u) & tribe.mask() != 0
                        || destroy_artifacts && super::zone_choices::is_automaton(s, u))
                };
                if banish {
                    banish_minions_where(state, matches);
                } else {
                    mark_minions_where(state, matches);
                }
                if destroy_artifacts {
                    let target_regions = geometry::regions_at(state, target);
                    destroy_artifacts_where(state, |s, a| {
                        a.sq == sq
                            && target_regions
                                & geometry::regions_at(
                                    s,
                                    Loc {
                                        sq: a.sq,
                                        region: a.region,
                                    },
                                )
                                != 0
                    });
                }
            }
        }
        MagicRule::BanishFireMinionsAndAurasAtTarget => {
            if let Some(sq) = ctx.target_sq {
                banish_minions_where(state, |_, u| {
                    geometry::occupied_squares(u) & bit(sq) != 0 && u.card.def().elements.0 & Elements::FIRE != 0
                });
                banish_auras_where(state, |a| {
                    a.sq_mask & bit(sq) != 0 && a.card.def().elements.0 & Elements::FIRE != 0
                });
            }
        }
        MagicRule::DestroyAllAtTargetSite => {
            if let Some(sq) = ctx.target_sq {
                mark_minions_where(state, |_, u| geometry::occupied_squares(u) & bit(sq) != 0);
                destroy_artifacts_where(state, |_, a| a.sq == sq);
                dispel_auras_where(state, |a| a.sq_mask & bit(sq) != 0);
            }
        }
        MagicRule::BounceMinionsAndArtifactsAtTargetSite => {
            if let Some(sq) = ctx.target_sq {
                let unit_ids = affected_minions(state, |_, u| geometry::occupied_squares(u) & bit(sq) != 0);
                for id in unit_ids {
                    if let Some(idx) = state.unit_index(id) {
                        let _ = extract_unit_at(state, idx, UnitDestination::Hand);
                    }
                }
                let art_ids: Vec<u16> = state
                    .artifacts
                    .iter()
                    .filter(|a| a.sq == sq)
                    .map(|a| a.id)
                    .collect();
                for id in art_ids {
                    if let Some(idx) = state.artifacts.iter().position(|a| a.id == id) {
                        let _ = remove_artifact_at(
                            state,
                            idx,
                            ArtifactDestination::Hand,
                            ArtifactOrder::KeepOrder,
                        );
                    }
                }
            }
        }
        MagicRule::KillAllMinionsByType { tribe } => {
            mark_minions_where(state, |s, u| {
                s.effective_minion_types(u) & tribe.mask() != 0
            });
        }
        MagicRule::DestroyEverything => {
            state.begin_destruction();
            mark_minions_where(state, |_, _| true);
            destroy_artifacts_where(state, |_, _| true);
            dispel_auras_where(state, |_| true);
            for sq in 0..state.sites.len() as u8 {
                destroy_site::<TRACE>(state, sq, ctx.controller, trace);
            }
        }
        MagicRule::DestroyUniqueOrElite => {
            state.begin_destruction();
            let is_unique_or_elite = |r: Rarity| matches!(r, Rarity::Unique | Rarity::Elite);
            mark_minions_where(state, |_, u| is_unique_or_elite(u.card.def().rarity));
            destroy_artifacts_where(state, |_, a| is_unique_or_elite(a.card.def().rarity));
            dispel_auras_where(state, |a| is_unique_or_elite(a.card.def().rarity));
            for sq in 0..state.sites.len() as u8 {
                if state.sites[usize::from(sq)]
                    .is_some_and(|s| !s.is_rubble && is_unique_or_elite(s.card.def().rarity))
                {
                    destroy_site::<TRACE>(state, sq, ctx.controller, trace);
                }
            }
        }
        MagicRule::BanishNearbyEvil => {
            let origin = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let area = nearby_mask(ctx.sq, state.edges_connected());
            banish_minions_where(state, |s, u| {
                geometry::overlaps_area(s, u, origin, area) && s.treats_as_evil(u, ctx.controller)
            });
        }
        MagicRule::BanishNearbySpiritsAndAurasDrawEach => {
            let origin = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let area = nearby_mask(ctx.sq, state.edges_connected());
            let mut count = banish_minions_where(state, |s, u| {
                geometry::overlaps_area(s, u, origin, area)
                    && s.effective_minion_types(u) & SPIRIT_MINION_TYPE != 0
            });
            let covered = squares(area)
                .filter(|&sq| geometry::locations_share_region(state, origin, geometry::aura_location(state, sq)))
                .fold(0, |mask, sq| mask | bit(sq));
            count += banish_auras_where(state, |a| a.sq_mask & covered != 0);
            if count > 0 {
                crate::resolution::draw::cards::<TRACE>(
                    state,
                    ctx.controller,
                    DeckChoice::Spellbook,
                    count,
                    trace,
                );
            }
        }
        MagicRule::FreezeTargetMinion => {
            if let Some((_, idx)) = unblocked_target(state, &ctx)
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                let expiry = 1u8 << ctx.controller;
                state.units[idx].add_disable_until_start(expiry);
                state.refresh_ongoing_effects();
            }
        }
        MagicRule::FreezeNearbyEnemies => {
            let origin = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let area = nearby_mask(ctx.sq, state.edges_connected());
            freeze_units_where(state, &ctx, |s, u| {
                !u.is_avatar
                    && u.controller != ctx.controller
                    && geometry::overlaps_area(s, u, origin, area)
            });
        }
        MagicRule::SleepTargetMinion => {
            if let Some((_, idx)) = unblocked_target(state, &ctx)
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                state.units[idx].fall_asleep();
                state.refresh_ongoing_effects();
            }
        }
        MagicRule::FullyHealBothAvatars => {
            for i in 0..state.units.len() {
                if state.units[i].is_avatar && !state.unit_protected_from_non_unit(&state.units[i]) {
                    heal_unit(state, i, Healing::Full);
                }
            }
        }
        MagicRule::ReturnFromDeathsDoor { life } => {
            if let Some(avatar) = state.avatar_of_mut(ctx.controller) {
                avatar.deaths_door = false;
                avatar.door_turn = 0;
                crate::effects::set_avatar_life(state, ctx.controller, life);
            }
        }
        MagicRule::GainManaPerAlliedSpellcasterHere { mana_per_caster } => {
            let here = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            let count = state
                .units
                .iter()
                .filter(|u| {
                    u.controller == ctx.controller
                        && unit_at_loc(state, u, here)
                        && (u.is_avatar || state.unit_keywords(u).has(Keywords::SPELLCASTER))
                })
                .count();
            let gain = (count * mana_per_caster).min(u8::MAX as usize) as u8;
            if gain > 0 {
                state.gain_mana(ctx.controller, gain);
            }
        }
        MagicRule::HealAlliesByWaterBodySize => {
            let terrain = state.terrain_masks();
            for i in 0..state.units.len() {
                if state.units[i].controller != ctx.controller {
                    continue;
                }
                let amount = body_of_water_size(state, &state.units[i], terrain);
                if amount <= 0 || state.unit_protected_from_non_unit(&state.units[i]) {
                    continue;
                }
                heal_unit(state, i, Healing::Amount(amount));
            }
        }
        MagicRule::BuffEvilSpellcasterSpiritAllies { power_bonus } => {
            let mut modified = false;
            for i in 0..state.units.len() {
                let u = &state.units[i];
                if u.controller != ctx.controller {
                    continue;
                }
                let eligible = state.treats_as_evil(u, ctx.controller)
                    || u.is_avatar
                    || state.unit_keywords(u).has(Keywords::SPELLCASTER)
                    || (!u.is_avatar && state.effective_minion_types(u) & SPIRIT_MINION_TYPE != 0);
                if eligible && !state.unit_cannot_be_modified(u) && !state.unit_protected_from_non_unit(u) {
                    state.units[i].temp_keywords.0 |= Keywords::AIRBORNE;
                    state.units[i].temp_power =
                        state.units[i].temp_power.saturating_add(power_bonus);
                    modified = true;
                }
            }
            if modified {
                state.refresh_ongoing_effects();
            }
        }
        MagicRule::ShuffleTargetMinionIntoSpellbook => {
            if let Some((_, idx)) = unblocked_target(state, &ctx) {
                crate::ecs::lifecycle::shuffle_unit_into_spellbook(state, idx);
            }
        }
        MagicRule::Damage { .. }
        | MagicRule::Summon { .. }
        | MagicRule::DrawPerUniqueAlly
        | MagicRule::DrawPerAlliedMinionRarity => unreachable!(),
    }
    let handled = finish_immediate::<TRACE, R>(state, registry, trace);
    if defer_spell {
        // A dying minion can still affect the surviving sites' Fire until it leaves.
        crate::unit_magic::FinalZone::resolved(ctx.source_card, owner, copied).after_deaths(state);
    }
    handled
}

pub(crate) fn damage_hits(state: &GameState, ctx: &EffectCtx, area: DamageArea, amount: i16) -> AreaHits {
    let mut hits = AreaHits::new();
    match area {
        DamageArea::MinionsHere => {
            let here = Loc {
                sq: ctx.sq,
                region: ctx.region,
            };
            for unit in &state.units {
                if !unit.is_avatar && unit_at_loc(state, unit, here) {
                    hits.push((unit.id, amount));
                }
            }
        }
        DamageArea::SurfaceMinions => {
            for unit in &state.units {
                if !unit.is_avatar && unit.region == Region::Surface {
                    hits.push((unit.id, amount));
                }
            }
        }
        DamageArea::OthersAtTarget => {
            if let Some(sq) = ctx.target_sq {
                let target = Loc {
                    sq,
                    region: ctx.region,
                };
                for unit in &state.units {
                    if Some(unit.id) != ctx.source_unit && unit_at_loc(state, unit, target) {
                        hits.push((unit.id, amount));
                    }
                }
            }
        }
    }
    hits
}

fn finish_physical(state: &mut GameState, physical: Option<(CardId, PlayerId)>) {
    if let Some((card, owner)) = physical {
        state.put_in_cemetery(owner, card);
    }
}

fn unit_at_loc(state: &GameState, unit: &Unit, target: Loc) -> bool {
    let regions = geometry::regions_at(state, target);
    geometry::locations(state, unit)
        .any(|loc| loc.sq == target.sq && regions & geometry::regions_at(state, loc) != 0)
}

/// Every site, Rubble included. Codex, Rubble: "treated the same as any other site".
pub(super) fn site_mask(state: &GameState) -> u32 {
    let mut mask = 0;
    for (sq, site) in state.sites.iter().enumerate() {
        if site.is_some() {
            mask |= bit(sq as u8);
        }
    }
    mask
}

/// Capture recipients before removing anyone. Hummocks blocks the entire
/// non-unit effect. Ward, Stealth and immunity to targeting or damage by
/// Magic leave untargeted destruction, banishment and recall unaffected.
fn affected_minions(state: &GameState, pred: impl Fn(&GameState, &Unit) -> bool) -> Vec<u16> {
    state.units.iter()
        .filter(|u| !u.is_avatar && pred(state, u) && !state.unit_protected_from_non_unit(u))
        .map(|u| u.id)
        .collect()
}

pub(super) fn mark_minions_where(state: &mut GameState, pred: impl Fn(&GameState, &Unit) -> bool) {
    for id in affected_minions(state, pred) {
        if let Some(index) = state.unit_index(id)
            && !state.units[index].marked_for_death
        {
            state.units[index].request_destruction();
        }
    }
}

pub(super) fn banish_minions_where(state: &mut GameState, pred: impl Fn(&GameState, &Unit) -> bool) -> usize {
    let ids = affected_minions(state, pred);
    let count = ids.len();
    for id in ids {
        banish_minion(state, id, false);
    }
    count
}

fn destroy_artifacts_where(
    state: &mut GameState,
    pred: impl Fn(&GameState, &crate::state::Artifact) -> bool,
) {
    let ids: Vec<u16> = state
        .artifacts
        .iter()
        .filter(|a| pred(state, a))
        .map(|a| a.id)
        .collect();
    crate::ecs::lifecycle::destroy_every_artifact(state, &ids);
}

fn dispel_auras_where(state: &mut GameState, pred: impl Fn(&crate::state::Aura) -> bool) {
    let ids: Vec<u16> = state
        .auras
        .iter()
        .filter(|a| pred(a))
        .map(|a| a.id)
        .collect();
    for id in ids {
        if let Some(idx) = state.auras.iter().position(|a| a.id == id) {
            let _ = dispel_aura(state, idx);
        }
    }
}

fn banish_auras_where(state: &mut GameState, pred: impl Fn(&crate::state::Aura) -> bool) -> usize {
    let ids: Vec<u16> = state
        .auras
        .iter()
        .filter(|a| pred(a))
        .map(|a| a.id)
        .collect();
    let mut count = 0;
    for id in ids {
        if let Some(idx) = state.auras.iter().position(|a| a.id == id) {
            banish_aura(state, idx);
            count += 1;
        }
    }
    count
}

fn destroy_below_sites<const TRACE: bool>(
    state: &mut GameState,
    _controller: PlayerId,
    _trace: &mut Vec<TraceHit>,
) {
    let is_below = |region: Region| matches!(region, Region::Underground | Region::Underwater);
    mark_minions_where(state, |_, u| is_below(u.region));
    destroy_artifacts_where(state, |_, a| is_below(a.region));
}

fn body_of_water_size(state: &GameState, unit: &Unit, terrain: crate::grid::TerrainMasks) -> i16 {
    let mut start = 0u32;
    for loc in geometry::locations(state, unit) {
        if matches!(loc.region, Region::Surface | Region::Underwater) {
            start |= bit(loc.sq) & terrain.water;
        }
    }
    crate::grid::connected_sites(terrain.water, start, terrain.wrap).count_ones() as i16
}

#[test]
fn synthetic_damage_uses_the_declared_area_and_amount() {
    use crate::engine::{DeckSpec, create_game};
    use crate::generated_rule_permissions::targeted::Rule;
    let card = |name| crate::cards::card_by_name(name).unwrap();
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game([deck(), deck()], 1);
    for sq in [6, 7] {
        state.sites[sq] = Some(crate::state::Site::played(card("Valley"), 0, sq as u8));
    }
    let first = crate::effects::summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let second = crate::effects::summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let ctx = EffectCtx {
        source_card: card("Sorcerer"), source_unit: None, controller: 0,
        sq: 6, region: Region::Surface, target_sq: Some(7), target_unit: Some(first),
    };
    assert_eq!(damage_hits(&state, &ctx, DamageArea::MinionsHere, 7).as_slice(), &[(first, 7)]);
    assert_eq!(damage_hits(&state, &ctx, DamageArea::OthersAtTarget, 2).as_slice(), &[(second, 2)]);
    let both = damage_hits(&state, &ctx, DamageArea::SurfaceMinions, 5);
    assert_eq!(both.as_slice(), &[(first, 5), (second, 5)]);
    let hit = crate::catalog::targeted_magic::damage_hits;
    assert_eq!(
        hit(
            &state,
            &ctx,
            Rule::DamageUnit {
                amount: 6,
                untap: false
            }
        )
        .as_slice(),
        &[(first, 6)]
    );
    state.players[0].hand = vec![card("Valley"), card("Foot Soldier")];
    assert_eq!(
        hit(
            &state,
            &ctx,
            Rule::DamageSurface {
                base: 2,
                per_site: 3
            }
        )
        .as_slice(),
        &[(second, 2)]
    );
}
