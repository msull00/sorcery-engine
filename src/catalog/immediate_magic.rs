//! Magic spell implementations sharing ECS lifecycle, relocation, draw, strike, and damage primitives.

use super::magic::{begin_immediate, unblocked_target};
use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::geometry;
use crate::ecs::relocate::{Relocation, plan_unit_relocation};
use crate::ecs::world::Location;
use crate::effects::{
    EffectCtx, ScriptRegistry, TargetSpec, TraceHit,
    SiteDamage, damage_site_from,
};
use crate::engine::{DeckChoice, check_state_based_with};
use crate::generated_cards::{MONSTER_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::grid::{GRID_H, GRID_W, Loc, Region, adjacent_area, adjacent_mask, bit, nearby_mask};
use crate::state::{GameState, PlayerId, Unit};

/// One continuous effect. Repeated casts trigger separate draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct DrawOnAttack {
    pub target: u16,
    pub drawer: PlayerId,
    pub source: CardId,
}

/// Persistent turn/duration state for Magic spells.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ImmediateMagic {
    /// Number of doublings to spend on the next allied strike event.
    pub(crate) strike_doublings: [u8; 2],
    /// Strike source and player receiving life for damage dealt.
    pub(crate) heal_on_strike: Vec<(u16, PlayerId)>,
    /// Stealthed unit, new controller and when the effect began.
    pub(crate) control_while_stealthed: Vec<(u16, PlayerId, u16)>,
    /// Allied power bonus with Charge and suppression of adverse effects this turn.
    pub(crate) empowerment: [u8; 2],
    /// Damage prevented per other nearby ally until the controller's next turn.
    pub(crate) prevention_per_ally: [u8; 2],
    /// Attacks against these Avatars cannot be defended for the rest of this turn.
    pub(crate) draw_on_attack: Vec<DrawOnAttack>,
}

impl ImmediateMagic {
    pub(crate) const EMPTY: Self = Self {
        strike_doublings: [0; 2],
        heal_on_strike: Vec::new(),
        control_while_stealthed: Vec::new(),
        empowerment: [0; 2],
        prevention_per_ally: [0; 2],
        draw_on_attack: Vec::new(),
    };
}

impl ImmediateMagic {
    /// Each simultaneous strike has already recorded these replacement effects.
    pub(crate) fn spend_strike_doublings(&mut self, player: PlayerId) {
        self.strike_doublings[usize::from(player)] = 0;
    }

    /// Spend the healing waiting for this unit's next strike: how many times each player heals.
    pub(crate) fn take_strike_healing(&mut self, striker: u16) -> [u8; 2] {
        let mut healing = [0; 2];
        self.heal_on_strike.retain(|&(id, player)| {
            healing[usize::from(player)] += u8::from(id == striker);
            id != striker
        });
        healing
    }

    #[cfg(feature = "ecs-replay")]
    pub(crate) fn is_empty(&self) -> bool {
        self.strike_doublings == [0, 0]
            && self.heal_on_strike.is_empty()
            && self.control_while_stealthed.is_empty()
            && self.empowerment == [0, 0]
            && self.prevention_per_ally == [0, 0]
            && self.draw_on_attack.is_empty()
    }

    /// A minion under Infiltrate has lost its Stealth, but its control hasn't changed back yet.
    pub(crate) fn infiltrator_seen(&self, units: &[crate::state::Unit]) -> bool {
        self.control_while_stealthed.iter()
            .any(|&(id, ..)| units.iter().any(|unit| unit.id == id && !unit.stealth))
    }

    pub(crate) fn expire_end(&mut self) {
        self.strike_doublings = [0, 0];
        self.heal_on_strike.clear();
        self.empowerment = [0, 0];
        self.draw_on_attack.clear();
    }

    pub(crate) fn expire_start(&mut self, player: PlayerId) {
        self.prevention_per_ally[usize::from(player)] = 0;
    }
}

/// Enumerate valid explicit targets for Magic target specs.
pub(crate) fn magic_choices(
    spec: TargetSpec,
    state: &GameState,
    caster: &Unit,
    spell: crate::cards::CardId,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    let origin = Loc { sq: caster.sq, region: caster.region };
    let wrap = state.edges_connected();
    let terrain = state.terrain_masks();

    match spec {
        TargetSpec::FireHarpoons => {
            let adj_water = adjacent_area(caster.sq, wrap) & terrain.water;
            for unit in &state.units {
                if unit.is_avatar
                    || !matches!(unit.region, Region::Surface | Region::Underwater)
                    || !super::magic::can_target_unit(state, caster, spell, unit)
                {
                    continue;
                }
                let on_adj_water = geometry::locations(state, unit)
                    .any(|loc| loc.region != Region::Void && adj_water & bit(loc.sq) != 0);
                if on_adj_water {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::EnemyMinion => {
            for unit in &state.units {
                if !unit.is_avatar
                    && unit.controller != caster.controller
                    && geometry::shares_region(state, origin, unit)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    add(None, Some(unit.id));
                }
            }
        }
        TargetSpec::IntoTheAbyss => {
            for unit in &state.units {
                if unit.is_avatar
                    || !geometry::shares_region(state, origin, unit)
                    || !super::magic::can_target_unit(state, caster, spell, unit)
                {
                    continue;
                }
                // Option 1: Submerge (unit on Surface of a Water site).
                // A larger one can't submerge unless all its sites are water (Codex, Oversized Units).
                if unit.region == Region::Surface && geometry::occupied_squares(unit) & !terrain.water == 0 {
                    add(Some(unit.sq), Some(unit.id));
                }
                // Option 2: Pull into an adjacent void.
                let mut adj_voids = 0u32;
                for loc in geometry::locations(state, unit) {
                    adj_voids |= adjacent_mask(loc.sq, wrap) & terrain.void;
                }
                while adj_voids != 0 {
                    let sq = adj_voids.trailing_zeros() as u8;
                    adj_voids &= adj_voids - 1;
                    add(Some(sq), Some(unit.id));
                }
            }
        }
        TargetSpec::AnyAvatar | TargetSpec::PlayerAvatar | TargetSpec::Opponent => {
            for unit in &state.units {
                if unit.is_avatar
                    && geometry::shares_region(state, origin, unit)
                    && super::magic::can_target_unit(state, caster, spell, unit)
                {
                    // The only opposing Avatar is implicit in the two-seat action.
                    if spec != TargetSpec::Opponent {
                        add(None, Some(unit.id));
                    } else if unit.controller != caster.controller {
                        add(None, None);
                    }
                }
            }
        }
        TargetSpec::Telekinesis => {
            if !crate::actions::can_pick_up(state, caster) {
                return;
            }
            let area = nearby_mask(caster.sq, wrap);
            for artifact in &state.artifacts {
                let def = artifact.card.def();
                if artifact.carried_by == Some(caster.id)
                    || def.is_monument
                    || def.keywords.has(Keywords::AUTOMATON)
                    || area & bit(artifact.sq) == 0
                {
                    continue;
                }
                let visible = artifact
                    .carried_by
                    .and_then(|id| state.unit_index(id))
                    .is_none_or(|idx| state.sees_past_stealth(caster.id, caster.controller, &state.units[idx]));
                let same_region = geometry::regions_at(state, origin)
                    & geometry::regions_at(state, Loc { sq: artifact.sq, region: artifact.region })
                    != 0;
                if visible && same_region {
                    add(None, Some(artifact.id));
                }
            }
        }
        TargetSpec::TrialByWater => {
            // The ally needs a nearby minion. Terrain determines whether
            // the submerge succeeds after targeting (and Ward) resolves.
            for unit in &state.units {
                if unit.is_avatar
                    || !geometry::shares_region(state, origin, unit)
                    || !super::magic::can_target_unit(state, caster, spell, unit)
                {
                    continue;
                }
                if has_submerging_ally(state, caster.controller, unit) {
                    add(None, Some(unit.id));
                }
            }
        }
        _ => {}
    }
}

fn has_submerging_ally(state: &GameState, player: PlayerId, victim: &Unit) -> bool {
    state.units.iter().any(|ally| {
        ally.id != victim.id
            && super::magic::ally_can_act(player, ally)
            && geometry::in_proximity(state, ally, victim, true)
    })
}

/// A strike granted by a spell still interacts even if Ward prevents the damage.
fn strike_ally_site(state: &mut GameState, ctx: &EffectCtx) -> Option<(u16, u8)> {
    let (index, at) = super::magic::acting_ally_at_site(state, ctx)?;
    let unit = state.units[index];
    let power = crate::catalog::equipment_rules::site_strike_damage(state, &unit, state.unit_attack(&unit));
    damage_site_from(state, at.sq, power, &EffectCtx::from_unit(&unit), SiteDamage::Strike);
    state.units[index].interact();
    Some((unit.id, at.sq))
}

/// Shared tail of immediate-resolution spells.
fn end_immediate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if state.collection_prompt.is_none()
        && state.flood_choice.is_none()
        && crate::random::pending(state).is_none()
        && crate::resolution::draw::pending(state).is_none()
        && crate::damage::scripted::pending_return(state).is_none()
        && state.pending_search.is_none()
    {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    true
}

pub(crate) use crate::generated_rule_permissions::immediate::ImmediateMagicRule;

pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(rule) = ctx.source_card.immediate_magic_rule() else {
        return false;
    };
    apply_rule::<TRACE, R>(state, ctx, owner, copied, registry, trace, rule)
}

pub(crate) fn apply_rule<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    rule: ImmediateMagicRule,
) -> bool {
    let card = ctx.source_card;
    match rule {
        ImmediateMagicRule::TargetDrawsAndTakesMaxCost { draw } => {
            ctx.begin_cast::<TRACE>(state, trace);
            super::magic::record_magic_credit(state, &ctx);
            let zone = crate::unit_magic::FinalZone::resolved(card, owner, copied);
            if let Some((id, idx)) = unblocked_target(state, &ctx) {
                crate::resolution::draw::reveal_for_damage::<TRACE>(
                    state, card, state.units[idx].controller, id, draw, Some(zone), trace,
                );
            } else {
                zone.transfer(state);
            }
            return end_immediate::<TRACE, R>(state, registry, trace);
        }
        ImmediateMagicRule::DamagePullAndDraw { damage, .. } => {
            use crate::damage::scripted::{self, Return};
            super::zone_choices::begin::<TRACE>(state, ctx, owner, copied, trace);
            if let Some((id, _)) = unblocked_target(state, &ctx) {
                scripted::start_effect::<TRACE, R>(
                    state, ctx, [(id, damage)], Return::Pull(ctx), registry, trace,
                );
            } else {
                super::zone_choices::draw_after_pull::<TRACE, R>(state, ctx, registry, trace);
            }
            return true;
        }
        ImmediateMagicRule::DrawPerDistinctNearbyUndeadOrInstrument => {
            ctx.begin_cast::<TRACE>(state, trace);
            let count = count_necronomiconcert_band(state, ctx);
            return super::magic::declared_draw_or_finish::<TRACE, R>(
                state, ctx, owner, copied, count, registry, trace,
            );
        }
        ImmediateMagicRule::AllyStrikesEachEnemyHere => {
            return super::damage_allocation::spin::<TRACE, R>(state, ctx, owner, copied, registry, trace);
        }
        _ => {}
    }

    begin_immediate::<TRACE>(state, &ctx, owner, copied, trace);
    match rule {
        ImmediateMagicRule::WardAndTransformSite { form } => {
            if let Some((_, at)) = super::magic::acting_ally_at_site(state, &ctx)
                && let Some(site) = state.sites[usize::from(at.sq)].as_mut()
            {
                site.ward = true;
                crate::collection::offer_site_form(state, ctx.controller, card, at.sq, form);
            }
        }
        ImmediateMagicRule::NextStrikeDamageBonus { stacks } => {
            let slot = &mut state.immediate_magic.strike_doublings[usize::from(ctx.controller)];
            *slot = slot.saturating_add(stacks);
        }
        ImmediateMagicRule::StrikeAndTransformSite { form } => {
            if let Some((_, sq)) = strike_ally_site(state, &ctx) {
                crate::collection::offer_site_form(state, ctx.controller, card, sq, form);
            }
        }
        ImmediateMagicRule::TriggerDeathriteStealthAndDraw { draw } => {
            if let Some(id) = ctx.target_unit
                && let Some(idx) = state.unit_index(id)
            {
                let unit = state.units[idx];
                crate::engine::fire_deathrite::<TRACE, R>(state, unit, registry, trace);
                if let Some(idx) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[idx])
                {
                    state.units[idx].stealth = true;
                    state.refresh_ongoing_effects();
                }
            }
            if draw > 0 {
                crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, usize::from(draw), trace);
            }
        }
        ImmediateMagicRule::NextStrikeHealsAndDraw { draw } => {
            if let Some(id) = ctx.target_unit
                && state.unit_index(id).is_some()
            {
                state.immediate_magic.heal_on_strike.push((id, ctx.controller));
            }
            if draw > 0 {
                crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, usize::from(draw), trace);
            }
        }
        ImmediateMagicRule::StrikeSiteAndDamageNearby { damage } => {
            if let Some((id, sq)) = strike_ally_site(state, &ctx) {
                use crate::damage::scripted::{self, Return};
                let nearby_sites = nearby_mask(sq, state.edges_connected());
                let hits: Vec<_> = state.units.iter()
                    .filter(|other| {
                        other.id != id && geometry::locations(state, other)
                            .any(|loc| loc.region != Region::Void && nearby_sites & bit(loc.sq) != 0)
                    })
                    .map(|u| (u.id, damage))
                    .collect();
                scripted::start_effect::<TRACE, R>(state, ctx, hits, Return::Settlement, registry, trace);
                return true;
            }
        }
        ImmediateMagicRule::DealOuterVoidSpellsKeepVoidwalkOrMonster => {
            let mut voids = 0usize;
            for row in 0..GRID_H as u8 {
                for col in [0u8, (GRID_W - 1) as u8] {
                    let sq = row * (GRID_W as u8) + col;
                    if state.sites[usize::from(sq)].is_none() {
                        voids += 1;
                    }
                }
            }
            let player = usize::from(ctx.controller);
            let deal_count = voids.min(state.players[player].spellbook.len());
            let mut keep = smallvec::SmallVec::<[CardId; 8]>::new();
            for _ in 0..deal_count {
                let c = state.players[player].take_spellbook_top().expect("deal limited to available spells");
                let def = c.def();
                if def.cast_type() == CardType::Minion
                    && (def.keywords.has(Keywords::VOIDWALK)
                        || state.types_off_realm(ctx.controller, c) & MONSTER_MINION_TYPE != 0)
                {
                    keep.push(c);
                } else {
                    state.players[player].banished.push(c);
                }
            }
            crate::resolution::draw::draw_dealt::<TRACE>(state, ctx.controller, keep, trace);
        }
        ImmediateMagicRule::StealMinionWhileStealthed => {
            if let Some((id, idx)) = unblocked_target(state, &ctx) {
                state.units[idx].tapped = true;
                if !state.unit_cannot_be_modified(&state.units[idx]) {
                    state.units[idx].stealth = true;
                    state.immediate_magic.control_while_stealthed.retain(|(uid, _, _)| *uid != id);
                    let after = state.control_timestamp();
                    state.immediate_magic.control_while_stealthed.push((id, ctx.controller, after));
                }
                state.refresh_ongoing_effects();
            }
        }
        ImmediateMagicRule::SubmergeOrPullToVoid => {
            if let Some(dest_sq) = ctx.target_sq
                && let Some((id, idx)) = unblocked_target(state, &ctx)
            {
                if state.sites[usize::from(dest_sq)].is_some() {
                    crate::movement::subsurface::sink_unit::<TRACE>(state, ctx.controller, id, trace);
                } else if !crate::movement::protected_from_forced_move(state, ctx.controller, &state.units[idx])
                    && let Some(to) = geometry::pulled_into_void(state, &state.units[idx], dest_sq)
                    && let Ok(to) = Location::try_from(to)
                    && let Ok(plan) = plan_unit_relocation(state, idx, to, Relocation::Forced)
                {
                    plan.commit();
                }
            }
        }
        ImmediateMagicRule::AvatarUndefendableAndDrawOnAttack => {
            if let Some((id, _)) = unblocked_target(state, &ctx) {
                state.immediate_magic.draw_on_attack.push(DrawOnAttack {
                    target: id,
                    drawer: ctx.controller,
                    source: card,
                });
            }
        }
        ImmediateMagicRule::EmpowerAlliesThisTurn { power } => {
            let bonus = &mut state.immediate_magic.empowerment[usize::from(ctx.controller)];
            *bonus = bonus.saturating_add(power);
            state.refresh_ongoing_effects();
        }
        ImmediateMagicRule::PreventPerNearbyAlly { reduction } => {
            let amount = &mut state.immediate_magic.prevention_per_ally[usize::from(ctx.controller)];
            *amount = amount.saturating_add(reduction);
        }
        ImmediateMagicRule::SnatchNearbyArtifact => {
            if let Some(art_id) = ctx.target_unit
                && let Some(art_idx) = state.artifacts.iter().position(|a| a.id == art_id)
                && let Some(caster_id) = ctx.source_unit
                && let Some(caster_idx) = state.unit_index(caster_id)
            {
                let caster_loc = (state.units[caster_idx].sq, state.units[caster_idx].region);
                state.artifacts[art_idx].carried_by = Some(caster_id);
                state.artifacts[art_idx].sq = caster_loc.0;
                state.artifacts[art_idx].region = caster_loc.1;
                state.refresh_ongoing_effects();
            }
        }
        ImmediateMagicRule::SubmergeTargetMinion => {
            // As with Drown, it fails unless every site that an oversized unit occupies is water.
            if let Some(id) = ctx.target_unit
                && let Some(idx) = state.unit_index(id)
                && has_submerging_ally(state, ctx.controller, &state.units[idx])
                && unblocked_target(state, &ctx).is_some()
            {
                crate::movement::subsurface::sink_unit::<TRACE>(state, ctx.controller, id, trace);
            }
        }
        ImmediateMagicRule::ExchangeLifeTotals => {
            if unblocked_target(state, &ctx).is_some()
                && let [Some(left), Some(right)] = [0, 1].map(|p| state.avatar_of(p).map(|u| u.life))
            {
                for (p, life) in [(0, right), (1, left)] {
                    crate::effects::set_avatar_life(state, p, life);
                }
            }
        }
        ImmediateMagicRule::AllyStrikesEachEnemyHere
        | ImmediateMagicRule::DamagePullAndDraw { .. }
        | ImmediateMagicRule::TargetDrawsAndTakesMaxCost { .. }
        | ImmediateMagicRule::DrawPerDistinctNearbyUndeadOrInstrument => unreachable!(),
    }
    end_immediate::<TRACE, R>(state, registry, trace)
}

fn count_necronomiconcert_band(state: &GameState, ctx: EffectCtx) -> u8 {
    let origin = Loc { sq: ctx.sq, region: ctx.region };
    let wrap = state.edges_connected();
    let area = nearby_mask(ctx.sq, wrap);
    let mut seen = Vec::<u16>::new();
    for unit in &state.units {
        if !unit.is_avatar
            && state.effective_minion_types(unit) & UNDEAD_MINION_TYPE != 0
            && geometry::shares_region(state, origin, unit)
            && geometry::occupied_squares(unit) & area != 0
        {
            let name = unit.card.0;
            if !seen.contains(&name) {
                seen.push(name);
            }
        }
    }
    for artifact in &state.artifacts {
        let name = artifact.card.0;
        if artifact.card.is_instrument()
            && area & bit(artifact.sq) != 0
            && geometry::regions_at(state, origin)
                & geometry::regions_at(state, Loc { sq: artifact.sq, region: artifact.region })
                != 0
            && !seen.contains(&name)
        {
            seen.push(name);
        }
    }
    seen.len().min(u8::MAX as usize) as u8
}
