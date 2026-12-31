//! The Druid's front-face Bruin ability and back-face site ability.

use crate::effects::{HookKind, ScriptRegistry, TraceHit, place_token};
use crate::engine::{Action, Activation};
use crate::grid::{Loc, bit, nearby_mask};
use crate::state::{GameState, Phase, Site, Unit};

use crate::generated_rule_permissions::CompanionRule;

fn is_druid(unit: &Unit) -> bool {
    unit.is_avatar && unit.card.companion_rule().is_some()
}

fn can_activate(unit: &Unit) -> bool {
    is_druid(unit) && !unit.flipped && !unit.tapped && !unit.silenced && !unit.is_disabled()
}

pub(crate) fn offer(state: &GameState, unit: &Unit, out: &mut Vec<Action>) {
    if state.phase == Phase::Main && can_activate(unit) {
        out.push(Action::activate(unit.id, Activation::SummonCompanion));
    }
}

pub(crate) fn activate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: crate::state::PlayerId,
    source_id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let index = state.unit_index(source_id).ok_or("missing companion source")?;
    let druid = state.units[index];
    if state.phase != Phase::Main || druid.controller != player || !can_activate(&druid) {
        return Err("illegal companion summon");
    }
    let CompanionRule::SummonThenFlip { tap, .. } = druid.card.companion_rule().ok_or("no companion")?;
    state.units[index].tapped = true;
    state.units[index].interact();
    if TRACE {
        trace.push(TraceHit {
            card: druid.card,
            controller: druid.controller,
            hook_kind: HookKind::Activate,
        });
    }
    let mut batch = crate::summon::EntryBatch::default();
    if let Some(id) = place_token(state, tap, druid.controller, druid.sq, druid.region) {
        batch.push(id);
    }
    batch.flip_after_entry(druid.id);
    batch.resume::<TRACE, R>(state, registry, trace);
    Ok(())
}

pub(crate) fn resolve_site_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    id: u16,
    from: Option<Loc>,
    to: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(damage) = site_entry_damage(state, site, id, from, to) else { return false };
    resolve_declared_site_entry::<TRACE, R>(state, site, id, to, damage, registry, trace);
    true
}

pub(crate) fn resolve_declared_site_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: Site,
    id: u16,
    to: Loc,
    damage:i16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    trace_site_entry::<TRACE>(site, trace);
    crate::damage::scripted::start_site::<TRACE, R>(state, site, to.region, id, damage, registry, trace);
}

fn trace_site_entry<const TRACE: bool>(site: Site, trace: &mut Vec<TraceHit>) {
    if TRACE {
        trace.push(TraceHit {
            card: site.card,
            controller: site.controller,
            hook_kind: HookKind::SiteEntry,
        });
    }
}

/// The sites whose granted ability would damage `unit` as it enters, so its route matters.
pub(crate) fn damaging_sites(state: &GameState, unit: &Unit) -> u32 {
    if !state.units.iter().any(|other| is_druid(other) && other.flipped && other.controller != unit.controller) {
        return 0;
    }
    state
        .sites
        .iter()
        .flatten()
        .filter(|site| {
            let at = Loc { sq: site.sq, region: unit.region };
            site_entry_damage(state, **site, unit.id, None, at).is_some()
        })
        .fold(0, |mask, site| mask | bit(site.sq))
}

pub(crate) fn site_entry_damage(
    state: &GameState, site: Site, id: u16, from: Option<Loc>, to: Loc,
) -> Option<i16> {
    if state.phase == Phase::Over
        || to.sq != site.sq
        || from.is_some_and(|at| at.sq == site.sq)
        || crate::sites::rules::site_is_fixed(state, &site)
        || crate::courts::site_is_disabled(state, &site)
        || state
            .unit_index(id)
            .is_none_or(|index| state.units[index].controller == site.controller
                || state.unit_ignores_site_abilities(&state.units[index]))
        || !state.avatar_of(site.controller).is_some_and(|avatar| {
            is_druid(avatar)
                && avatar.flipped
                && !avatar.silenced
                && !avatar.is_disabled()
                && crate::ecs::geometry::locations(state, avatar)
                    .any(|at| nearby_mask(at.sq, state.edges_connected()) & bit(site.sq) != 0)
        }) { return None; }
    let CompanionRule::SummonThenFlip {enemy_entry_damage,..} = state.avatar_of(site.controller)?.card.companion_rule()?;
    Some(enemy_entry_damage)
}
