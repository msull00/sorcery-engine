//! Magic spell implementations sharing ECS lifecycle, relocation, draw, and damage primitives.

use super::selection::squares;
use super::magic::{
    begin_immediate, cast_preamble, finish_immediate, site_mask, offer_sites,
    region_sites, resolve_group_damage, unblocked_target,
};
use crate::actions::locations_within_two_steps;
use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::geometry;
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
use crate::ecs::relocate::{Relocation, plan_unit_relocation};
use crate::ecs::world::{Location, Square};
use crate::effects::{
    AreaHits, Duration, EffectCtx, ScriptRegistry, TargetSpec, TraceHit,
    banish_minion, destroy_site, flood_sites, gain_avatar_life,
};
use crate::engine::DeckChoice;
use crate::generated_cards::{
    DEMON_MINION_TYPE, MORTAL_MINION_TYPE, SPIRIT_MINION_TYPE, UNDEAD_MINION_TYPE,
};
use crate::generated_rule_permissions::targeted::{Below, Caster, KeywordEffect, Rule, SummonAt, Victims};
use crate::grid::{Loc, Region, adjacent_mask, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Unit};
use crate::summon;
impl Below {
    fn region(self) -> Region {
        match self {
            Self::Underwater => Region::Underwater,
            Self::Underground => Region::Underground,
        }
    }
}
impl Victims {
    pub(crate) const fn mask(self) -> u32 {
        match self {
            Self::Demons => DEMON_MINION_TYPE,
            Self::Mortals => MORTAL_MINION_TYPE,
        }
    }
}

/// Special cast-permission overrides for Magic spells.
pub(crate) fn permits_special_caster(state: &GameState, caster: &Unit, spell: CardId) -> bool {
    if matches!(spell.targeted(), Some((Caster::AnyAlly, _))) {
        true
    } else if matches!(spell.targeted(), Some((Caster::SpiritOrUndead, _))) {
        !caster.is_avatar
            && state.effective_minion_types(caster) & (SPIRIT_MINION_TYPE | UNDEAD_MINION_TYPE) != 0
    } else {
        crate::catalog::damage_allocation::permits_special_caster(state, caster, spell)
    }
}

/// Enumerate valid explicit targets for Magic target specs.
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
    let region_sites = region_sites(state.terrain_masks(), caster.region);

    match spec {
        TargetSpec::SiteWithinTwoSteps => {
            offer_sites(state, locations_within_two_steps(state, origin) & region_sites, &mut add);
        }
        TargetSpec::AdjacentMinion => {
            let adj = adjacent_mask(caster.sq, wrap) | bit(caster.sq);
            for unit in &state.units {
                if !unit.is_avatar
                    && geometry::overlaps_area(state, unit, origin, adj)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::AnyMinion => {
            for unit in &state.units {
                if !unit.is_avatar
                    && geometry::shares_region(state, origin, unit)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::WoundedMinion => {
            for unit in &state.units {
                if !unit.is_avatar
                    && unit.is_wounded()
                    && geometry::shares_region(state, origin, unit)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::NearbyArtifactOrDisabledMinion => {
            let area = nearby_mask(caster.sq, wrap);
            for artifact in &state.artifacts {
                if area & bit(artifact.sq) != 0
                    && geometry::locations_share_region(
                        state,
                        origin,
                        Loc { sq: artifact.sq, region: artifact.region },
                    )
                    && artifact
                        .carried_by
                        .and_then(|id| state.unit_index(id))
                        .is_none_or(|idx| state.sees_past_stealth(caster.id, caster.controller, &state.units[idx]))
                {
                    add(Some(artifact.sq), Some(artifact.id));
                }
            }
            for unit in &state.units {
                if !unit.is_avatar
                    && (unit.is_disabled() || super::zone_choices::is_automaton(state, unit))
                    && geometry::in_proximity(state, caster, unit, true)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::MinionAtCaster => {
            for unit in &state.units {
                if !unit.is_avatar
                    && unit_at_loc(state, unit, origin)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::OtherMinion { excluded } => {
            for unit in &state.units {
                if !unit.is_avatar
                    && state.effective_minion_types(unit) & excluded == 0
                    && geometry::shares_region(state, origin, unit)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        _ => {}
    }
}

/// Compute damage hits for native-damage Magic spells.
pub(crate) fn damage_hits(state: &GameState, ctx: &EffectCtx, rule: Rule) -> AreaHits {
    let mut hits = AreaHits::new();
    match rule {
        Rule::DamageUnit { amount, .. } => {
            if let Some(id) = ctx.target_unit
                && state.unit_index(id).is_some()
            {
                hits.push((id, amount));
            }
        }
        Rule::DamageSurface { base: amount, .. } => {
            if let Some(sq) = ctx.target_sq {
                let loc = Loc {
                    sq,
                    region: Region::Surface,
                };
                for unit in &state.units {
                    if unit_at_loc(state, unit, loc) {
                        hits.push((unit.id, amount));
                    }
                }
            }
        }
        _ => {}
    }
    hits
}

/// Stone Rain deals its damage once, then again for each site in hand.
pub(crate) fn damage_repeats(state: &GameState, ctx: &EffectCtx) -> usize {
    let Some((_, Rule::DamageSurface { per_site, .. })) = ctx.source_card.targeted() else {
        return 0;
    };
    let sites_in_hand = state.players[usize::from(ctx.controller)]
        .hand
        .iter()
        .filter(|c| c.def().card_type == CardType::Site)
        .count();
    sites_in_hand * usize::from(per_site.unsigned_abs())
}

fn finish_with_draw<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    draw: usize,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Spellbook, draw, trace);
    finish_immediate::<TRACE, R>(state, registry, trace)
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some((_, rule)) = ctx.source_card.targeted() else {
        return false;
    };
    match rule {
        Rule::DamageUnit { .. } | Rule::DamageSurface { .. } => {
            ctx.begin_cast::<TRACE>(state, trace);
            if matches!(rule, Rule::DamageUnit { untap: true, .. })
                && let Some(id) = ctx.target_unit
                && let Some(idx) = state.unit_index(id)
                && (state.units[idx].controller == ctx.controller || !state.units[idx].ward)
            {
                state.untap_at(idx);
            }
            resolve_group_damage::<TRACE, R>(state, ctx, owner, copied, registry, trace)
        }
        Rule::Stealth { draw_on_enemy_site } => {
            ctx.begin_cast::<TRACE>(state, trace);
            let mut drew = false;
            if let Some(id) = ctx.target_unit
                && let Some(idx) = state.unit_index(id)
            {
                if !state.unit_cannot_be_modified(&state.units[idx]) {
                    state.units[idx].stealth = true;
                    state.refresh_ongoing_effects();
                }
                let enemy = 1 - ctx.controller;
                let enemy_sites = state.site_owner_mask(enemy);
                let on_enemy = geometry::locations(state, &state.units[idx])
                    .any(|loc| enemy_sites & bit(loc.sq) != 0);
                if on_enemy {
                    drew = draw_on_enemy_site;
                }
            }
            super::magic::declared_draw_or_finish::<TRACE, R>(
                state, ctx, owner, copied, u8::from(drew), registry, trace,
            )
        }
        Rule::FloodAndDraw { airborne } => {
            ctx.begin_cast::<TRACE>(state, trace);
            if let Some(sq) = ctx.target_sq {
                flood_sites::<TRACE>(state, bit(sq), ctx.controller, Duration::EndOfTurn, trace);
                let loc = Loc {
                    sq,
                    region: Region::Surface,
                };
                let mut modified = false;
                for i in 0..state.units.len() {
                    if airborne
                        && !state.units[i].is_avatar
                        && unit_at_loc(state, &state.units[i], loc)
                        && !state.unit_cannot_be_modified(&state.units[i])
                    {
                        state.units[i].temp_keywords.0 |= Keywords::AIRBORNE;
                        modified = true;
                    }
                }
                if modified {
                    state.refresh_ongoing_effects();
                }
            }
            super::magic::declared_draw_or_finish::<TRACE, R>(
                state, ctx, owner, copied, 1, registry, trace,
            )
        }
        Rule::MovementAndDraw { steps } => {
            // The declared draw has completed before choosing this ally.
            cast_preamble::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(idx) = ctx.target_unit.and_then(|id| state.unit_index(id))
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                let unit = &mut state.units[idx];
                unit.temp_movement = unit.temp_movement.saturating_add(steps);
                state.refresh_ongoing_effects();
            }
            true
        }
        Rule::SacrificeSite { draw_sites } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(sq) = ctx.target_sq
                && crate::effects::sacrifice_site::<TRACE>(state, sq, ctx.controller, trace)
            {
                crate::resolution::draw::cards::<TRACE>(
                    state,
                    ctx.controller,
                    DeckChoice::Atlas,
                    draw_sites,
                    trace,
                );
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::DisarmEnemies { strike_first } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            let enemy = 1 - ctx.controller;
            for i in 0..state.artifacts.len() {
                let Some(bearer_id) = state.artifacts[i].carried_by else {
                    continue;
                };
                let Some(bearer_idx) = state.unit_index(bearer_id) else {
                    continue;
                };
                let bearer = &state.units[bearer_idx];
                if bearer.controller == enemy
                    && crate::catalog::equipment_rules::can_drop_artifact(state, bearer, &state.artifacts[i])
                {
                    state.artifacts[i].carried_by = None;
                }
            }
            let mut modified = false;
            for i in 0..state.units.len() {
                if state.units[i].controller == ctx.controller
                    && !state.unit_cannot_be_modified(&state.units[i])
                {
                    if strike_first {
                        state.units[i].temp_keywords.0 |= Keywords::STRIKE_FIRST;
                    }
                    modified = true;
                }
            }
            if modified {
                state.refresh_ongoing_effects();
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::ControlThisTurn { untap } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((_, idx)) = unblocked_target(state, &ctx)
                && !state.units[idx].is_avatar
                    && state.units[idx].controller != ctx.controller
                    && !state.unit_cannot_be_modified(&state.units[idx])
                {
                    let began = state.control_timestamp();
                    state.units[idx].temp_control = Some((ctx.controller, began));
                    if untap {
                        state.untap_at(idx);
                    }
                    state.refresh_ongoing_effects();
                }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::MinionsDamageSites { amount, skip_untap } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            super::artifact_allocation::Allocation::start::<TRACE, R>(
                state, ctx.source_card, amount, skip_untap, registry, trace,
            );
            true
        }
        Rule::WardTarget => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(sq) = ctx.target_sq {
                if let Some(site) = state.sites[usize::from(sq)].as_mut() {
                    site.ward = true;
                }
            } else if let Some(id) = ctx.target_unit {
                crate::effects::grant_ward(state, id);
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::BurrowTarget => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((_, idx)) = unblocked_target(state, &ctx) {
                crate::movement::subsurface::burrow_unit(state, ctx.controller, idx);
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::DivideMaxLife { divisor } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            for p in 0..2 {
                if let Some(avatar) = state.avatar_of(p) {
                    let half = avatar.max_life() / divisor;
                    crate::catalog::minion_conditions::set_avatar_max_life(state, p, half);
                }
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::Transform { form } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            let subject = if super::magic::target_spec(ctx.source_card) == TargetSpec::MortalMinion {
                ctx.target_unit.filter(|&id| state.unit_index(id)
                    .is_some_and(|index| !state.unit_protected_from_non_unit(&state.units[index])))
            } else {
                unblocked_target(state, &ctx).map(|(id, _)| id)
            };
            if let Some(id) = subject {
                crate::ecs::identity::transform_minion(state, ctx.controller, id, form);
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::Banish { include_carried } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((id, _)) = unblocked_target(state, &ctx) {
                banish_minion(state, id, include_carried);
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::SurfaceAll { from, token, count } => {
            if let Some(sq) = ctx.target_sq {
                ctx.begin_cast::<TRACE>(state, trace);
                super::magic::record_magic_credit(state, &ctx);
                let physical = (!copied).then_some((ctx.source_card, owner));
                let at = Loc { sq, region: from.region() };
                crate::movement::subsurface::Raise::Spell { physical, token, count }
                    .at::<TRACE, R>(state, ctx.controller, at, registry, trace);
                true
            } else {
                begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
                finish_immediate::<TRACE, R>(state, registry, trace)
            }
        }
        Rule::KillTarget => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((_, idx)) = unblocked_target(state, &ctx) {
                state.units[idx].request_destruction();
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::Boost {
            keyword,
            power,
            heal,
            draw,
        } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            match keyword {
                KeywordEffect::GrantCharge => grant_temp_keyword(state, ctx.target_unit, Keywords::CHARGE),
                KeywordEffect::GrantLethal => grant_temp_keyword(state, ctx.target_unit, Keywords::LETHAL),
                KeywordEffect::NoKeyword => {}
            }
            if power != 0 {
                modify_temp_power(state, ctx.target_unit, power);
            }
            if heal > 0 && !ctx.avatar_is_protected(state, ctx.controller) {
                gain_avatar_life(state, ctx.controller, heal);
            }
            finish_with_draw::<TRACE, R>(state, ctx.controller, draw, registry, trace)
        }
        Rule::Summon {
            at,
            token,
            count,
            draw,
        } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            let loc = match at {
                SummonAt::Square => ctx.target_sq.map(|sq| (sq, site_summon_region(state, token, sq, ctx.region))),
                SummonAt::Unit => ctx
                    .target_unit
                    .and_then(|id| state.unit_index(id))
                    .map(|i| (state.units[i].sq, state.units[i].region)),
            };
            let mut batch = summon::EntryBatch::default();
            if let Some((sq, region)) = loc {
                summon_tokens_at(state, &mut batch, token, ctx.controller, sq, region, count);
            }
            if draw > 0 {
                batch.draw_after_entry(ctx.controller, draw as u8);
            }
            batch.settle::<TRACE, R>(state, registry, trace);
            true
        }
        Rule::SilenceThisTurn { tap, draw } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((_, idx)) = unblocked_target(state, &ctx)
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                state.units[idx].temp_silence = true;
                state.units[idx].silenced = true;
                if tap {
                    state.units[idx].tapped = true;
                }
                state.refresh_ongoing_effects();
            }
            finish_with_draw::<TRACE, R>(state, ctx.controller, draw, registry, trace)
        }
        Rule::SummonCollectionPair { first, second } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(sq) = ctx.target_sq {
                for target in [first, second] {
                    if crate::collection::take_copy(state, ctx.controller, target) {
                        let dest = Loc {
                            sq,
                            region: site_summon_region(state, target, sq, ctx.region),
                        };
                        let _ = summon::enter(
                            state,
                            target,
                            ctx.controller,
                            ctx.controller,
                            dest,
                        );
                    }
                }
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::AirborneUntilStart { draw } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(id) = ctx.target_unit
                && let Some(idx) = state.unit_index(id)
                && !state.unit_cannot_be_modified(&state.units[idx])
            {
                let mask = state.units[idx]
                    .airborne_until_start
                    .map_or(0, std::num::NonZeroU8::get)
                    | (1u8 << ctx.controller);
                state.units[idx].airborne_until_start = std::num::NonZeroU8::new(mask);
                state.refresh_ongoing_effects();
            }
            finish_with_draw::<TRACE, R>(state, ctx.controller, draw, registry, trace)
        }
        Rule::SacrificeMinions { power_each } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            let mut counts = [0i8; 2];
            for i in 0..state.units.len() {
                if !state.units[i].is_avatar {
                    let ctrl = usize::from(state.units[i].controller);
                    counts[ctrl] = counts[ctrl].saturating_add(power_each);
                    state.units[i].request_sacrifice();
                }
            }
            for p in 0..2u8 {
                let bonus = counts[usize::from(p)];
                if bonus > 0
                    && let Some(av_id) = state.avatar_of(p).map(|av| av.id)
                    && let Some(idx) = state.unit_index(av_id)
                    && !state.unit_cannot_be_modified(&state.units[idx])
                {
                    state.units[idx].power_mod = state.units[idx].power_mod.saturating_add(bonus);
                }
            }
            state.refresh_ongoing_effects();
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::DestroyOccupiedSiteAndArtifacts => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some((_, Loc { sq, .. })) = super::magic::acting_ally_at_site(state, &ctx) {
                state.begin_destruction();
                // Raze refers to the site, so it reaches artifacts on both levels.
                let artifacts: smallvec::SmallVec<[u16; 4]> = state.artifacts.iter()
                    .filter(|artifact| artifact.sq == sq).map(|artifact| artifact.id).collect();
                let automatons = super::zone_choices::automatons_where(state, |at| at.sq == sq);
                crate::ecs::lifecycle::destroy_artifacts(state, &artifacts);
                for id in automatons {
                    crate::effects::kill_unit_id(state, id);
                }
                destroy_site::<TRACE>(state, sq, ctx.controller, trace);
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::RecoverDeadMinion => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if let Some(slot) = ctx.target_unit {
                let idx = usize::from(slot);
                let pile = state.effective_cemetery_owner(ctx.controller);
                let p = &mut state.players[usize::from(pile)];
                if p.cemetery.get(idx).is_some_and(|card| card.def().cast_type() == CardType::Minion) {
                    let recovered = p.remove_cemetery_card(idx);
                    state.players[usize::from(ctx.controller)].hand.push(recovered);
                }
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::KillTribeAndTarget { tribe } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            // Ward only blocks destruction of the chosen target, not the tribe.
            if let Some((_, idx)) = unblocked_target(state, &ctx) {
                state.units[idx].request_destruction();
            }
            super::magic::mark_minions_where(state, |state, unit| {
                state.effective_minion_types(unit) & tribe.mask() != 0
            });
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::DestroyArtifactOrDisabledMinion => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            if ctx.target_sq.is_none() {
                if let Some((_, idx)) = unblocked_target(state, &ctx)
                    && (state.units[idx].is_disabled() || super::zone_choices::is_automaton(state, &state.units[idx]))
                {
                    state.units[idx].request_destruction();
                }
            } else if let (Some(sq), Some(id)) = (ctx.target_sq, ctx.target_unit)
                && let Some(art_idx) = state.artifacts.iter().position(|a| a.id == id && a.sq == sq)
            {
                let _ = remove_artifact_at(
                    state,
                    art_idx,
                    ArtifactDestination::Cemetery,
                    ArtifactOrder::KeepOrder,
                );
            }
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::TapAlliesToRevealAndCast => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            crate::revelation::chants(state, ctx);
            finish_immediate::<TRACE, R>(state, registry, trace)
        }
        Rule::RandomLanding { include_self } => {
            use crate::damage::scripted::{self, Return};
            ctx.begin_cast::<TRACE>(state, trace);
            super::magic::record_magic_credit(state, &ctx);
            let after = Return::Spell(crate::unit_magic::FinalZone::resolved(ctx.source_card, owner, copied));
            if unblocked_target(state, &ctx).is_some() {
                crate::random::landing::<TRACE, R>(state, ctx, include_self, after, registry, trace);
            } else {
                scripted::start_effect::<TRACE, R>(state, ctx, Vec::new(), after, registry, trace);
            }
            true
        }
        Rule::SummonAdjacent { token, count } => {
            begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
            let mut batch = summon::EntryBatch::default();
            if let Some((_, idx)) = unblocked_target(state, &ctx) {
                let wrap = state.edges_connected();
                let mut adj = 0u32;
                let mut occupied = 0u32;
                for loc in geometry::locations(state, &state.units[idx]) {
                    occupied |= bit(loc.sq);
                    adj |= adjacent_mask(loc.sq, wrap);
                }
                for sq in squares(adj & !occupied & site_mask(state)) {
                    summon_tokens_at(
                        state,
                        &mut batch,
                        token,
                        ctx.controller,
                        sq,
                        Region::Surface,
                        count,
                    );
                }
            }
            batch.settle::<TRACE, R>(state, registry, trace);
            true
        }
    }
}

/// Chaos Twister: put the target on `sq`, then deal its power to each unit there.
pub(crate) fn land<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    sq: u8,
    include_self: bool,
    after: crate::damage::scripted::Return,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut hits = Vec::new();
    if let Some((id, index)) = ctx.target_unit.and_then(|id| Some((id, state.unit_index(id)?))) {
        let terrain = state.terrain_masks();
        let void = terrain.void & bit(sq) != 0;
        let at = Loc { sq, region: if void { Region::Void } else { Region::Surface } };
        let dest = Location { square: Square::try_from(sq).unwrap(), region: at.region };
        let unit = &state.units[index];
        if unit.cage().is_some() || (!void && !geometry::legal_placement(state, unit, at, terrain)) {
            after.finish::<TRACE, R>(state, Vec::new(), registry, trace);
            return;
        }
        if void && !state.unit_keywords(unit).has(Keywords::VOIDWALK) {
            banish_minion(state, id, false);
        } else if let Ok(plan) = plan_unit_relocation(state, index, dest, Relocation::Forced) {
            plan.commit();
            if !void && geometry::occupies(state, &state.units[index], at) {
                let power = state.unit_power(&state.units[index]);
                hits = state.units.iter()
                    .filter(|unit| (include_self || unit.id != id) && geometry::occupies(state, unit, at))
                    .map(|unit| (unit.id, power))
                    .collect();
            }
        }
    }
    crate::damage::scripted::start_effect::<TRACE, R>(state, ctx, hits, after, registry, trace);
}

/// A summon "to a site" may use either of its locations. The caster's region
/// decides if the minion can live there, and the surface otherwise.
fn site_summon_region(state: &GameState, card: CardId, sq: u8, region: Region) -> Region {
    let lives = match region {
        Region::Underground => card.def().keywords.has(Keywords::BURROWING),
        Region::Underwater => card.def().keywords.has(Keywords::SUBMERGE),
        Region::Surface | Region::Void => false,
    };
    if lives && state.terrain_masks().locations(region) & bit(sq) != 0 { region } else { Region::Surface }
}

fn unit_at_loc(state: &GameState, unit: &Unit, loc: Loc) -> bool {
    geometry::occupies(state, unit, loc)
}

pub(crate) fn site_ward_blocks(state: &mut GameState, actor: PlayerId, sq: u8) -> bool {
    if let Some(site) = state.sites[usize::from(sq)].as_mut()
        && site.ward
        && site.controller != actor
    {
        site.ward = false;
        return true;
    }
    false
}

fn grant_temp_keyword(state: &mut GameState, target: Option<u16>, kw: u32) {
    if let Some(id) = target
        && let Some(idx) = state.unit_index(id)
        && !state.unit_cannot_be_modified(&state.units[idx])
    {
        state.units[idx].temp_keywords.0 |= kw;
        state.refresh_ongoing_effects();
    }
}

fn modify_temp_power(state: &mut GameState, target: Option<u16>, delta: i8) {
    if let Some(id) = target
        && let Some(idx) = state.unit_index(id)
        && !state.unit_cannot_be_modified(&state.units[idx])
    {
        state.units[idx].temp_power = state.units[idx].temp_power.saturating_add(delta);
        state.refresh_ongoing_effects();
    }
}

/// Add the tokens to `batch`, which then runs their entry into the site.
pub(crate) fn summon_tokens_at(
    state: &mut GameState,
    batch: &mut summon::EntryBatch,
    token: CardId,
    controller: PlayerId,
    sq: u8,
    region: Region,
    count: u8,
) {
    let dest = Loc { sq, region };
    let ban = summon::order_banishes(state, token, controller, dest);
    for _ in 0..count {
        if state.remaining_unit_slots() == 0 {
            break;
        }
        if let Some(id) = summon::enter_in_batch(state, token, controller, dest, ban) {
            batch.push(id);
        }
    }
}
