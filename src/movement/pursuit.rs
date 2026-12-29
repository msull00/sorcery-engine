//! Resolve water pursuit before continuing the interrupted basic move.
use crate::engine::PromptReply;
use super::{MovePath, shot::Path};
use crate::{
    ecs::geometry,
    effects::{ScriptRegistry, TraceHit},
    engine::Action,
    movement::forced::{ForcedMovement, Leg, Tail, own_shortest_routes},
    grid::{Loc, Region},
    state::{GameState, Phase, PlayerId},
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Trigger {
    pub(crate) source: u16,
    target: u16,
    at: Loc,
    player: PlayerId,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Pursuit {
    pending: VecDeque<Trigger>,
    seen: Vec<(u16, u16)>,
    routes: Vec<MovePath>,
    interrupted: Option<Path>,
    /// An entry whose later triggers wait for the hunt to end.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    entries: Option<Box<crate::summon::EntryBatch>>,
}

/// Whether `u` hunts `target` when it enters `body`, a body of water.
fn hunts(s: &GameState, u: &crate::state::Unit, target: u16, body: u32) -> bool {
    let Some(crate::generated_rule_permissions::WaterPursuit::FightOnArrival { enemies_only }) = u.card.water_pursuit() else {
        return false;
    };
    u.id != target
        && !(enemies_only && s.unit_index(target).is_none_or(|i| s.units[i].controller == u.controller))
        && !u.silenced
        && u.is_alive()
        && body & (1 << u.sq) != 0
}

/// The player whose Giant Shark acts when `target` enters `at`.
pub(crate) fn hunter(s: &GameState, target: u16, at: Loc) -> Option<PlayerId> {
    if !matches!(at.region, Region::Surface | Region::Underwater)
        || !s.units.iter().any(|u| u.card.water_pursuit().is_some())
    {
        return None;
    }
    let body = crate::catalog::minion_combat::water_body_mask(at.sq, s.terrain_masks());
    s.realm.units.iter().find(|u| hunts(s, u, target, body)).map(|u| u.controller)
}

pub(crate) fn enter(s: &mut GameState, target: u16, at: Loc) {
    if !matches!(at.region, Region::Surface | Region::Underwater)
        || !s.units.iter().any(|u| u.card.water_pursuit().is_some())
    {
        return;
    }
    let body = crate::catalog::minion_combat::water_body_mask(at.sq, s.terrain_masks());
    for u in &s.realm.units {
        if !hunts(s, u, target, body) {
            continue;
        }
        let batch = s.pursuit.get_or_insert_with(Default::default);
        // Reciprocal pursuits cannot repeatedly trigger the same pair in one chain.
        if batch.seen.contains(&(u.id, target)) {
            continue;
        }
        batch.seen.push((u.id, target));
        batch.pending.push_back(Trigger {
            source: u.id,
            target,
            at,
            player: u.controller,
        });
    }
}
fn present(s: &GameState, id: u16, at: Loc) -> bool {
    s.unit_index(id)
        .is_some_and(|i| s.units[i].is_alive() && geometry::occupies(s, &s.units[i], at))
}
fn shortest(s: &GameState, t: Trigger) -> Vec<MovePath> {
    if !present(s, t.target, t.at) {
        return vec![];
    }
    let water = s.terrain_masks().water;
    own_shortest_routes(s, t.source, t.at, |step| water & (1 << step.sq) != 0)
}
pub(crate) fn waiting(s: &GameState) -> bool {
    s.pursuit
        .as_ref()
        .is_some_and(|b| b.interrupted.is_none() && !b.pending.is_empty())
}
pub(crate) fn interrupt(s: &mut GameState, path: Path) {
    s.pursuit.as_mut().unwrap().interrupted = Some(path)
}
/// Hold the rest of an entry until every hunter it woke has fought.
pub(crate) fn hold_entries(s: &mut GameState, batch: crate::summon::EntryBatch) {
    let pursuit = s.pursuit.as_mut().expect("a waiting pursuit");
    debug_assert!(pursuit.entries.is_none());
    pursuit.entries = Some(Box::new(batch));
}
/// Whether a hunt has just been set off that an entry can wait for.
pub(crate) fn interrupts_entry(s: &GameState) -> bool {
    s.death_flow.is_none() && s.pursuit.as_ref().is_some_and(|b| b.entries.is_none() && !b.pending.is_empty())
}
pub(crate) fn player(s: &GameState) -> Option<PlayerId> {
    let b = s.pursuit.as_ref()?;
    (!b.routes.is_empty()).then(|| b.pending[0].player)
}
pub(crate) fn offer(s: &GameState, out: &mut Vec<Action>) {
    let b = s.pursuit.as_ref().unwrap();
    out.extend(b.routes.iter().map(|&path| Action::Pursue {
        source_id: b.pending[0].source,
        path,
    }));
}
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    PromptReply { player: p, action: a, registry: r, trace: tr }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Action::Pursue { source_id, path } = a else {
        return Err("choose a pursuit route");
    };
    if player(s) != Some(p) {
        return Err("wrong pursuit controller");
    }
    let b = s.pursuit.as_mut().unwrap();
    if b.pending[0].source != source_id || !b.routes.contains(&path) {
        return Err("invalid pursuit route");
    }
    b.routes.clear();
    let t = b.pending.pop_front().unwrap();
    follow::<TRACE, R>(s, t, path, r, tr);
    Ok(())
}
fn follow<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    t: Trigger,
    path: MovePath,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    let leg = Leg {
        id: t.source,
        dest: t.at,
        path: (!path.is_empty()).then_some(path),
        own_step: true,
    };
    ForcedMovement::new(t.player, [leg], Tail::Pursue(t)).run::<TRACE, R>(s, r, tr);
}
pub(crate) fn fight<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    t: Trigger,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    if present(s, t.source, t.at) && present(s, t.target, t.at) {
        let u = s.units[s.unit_index(t.source).unwrap()];
        crate::combat::fight_moved_unit::<TRACE, R>(s, u, t.target, t.at, r, tr);
    }
}
pub(crate) fn holds_entries(s: &GameState) -> bool {
    s.pursuit.as_ref().is_some_and(|b| b.entries.is_some())
}
/// Finish an entry that a hunt holds, before the effects that follow an action.
pub(crate) fn resume_entries<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    run::<TRACE, R>(s, true, r, tr);
}
pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    run::<TRACE, R>(s, false, r, tr);
}
fn run<const TRACE: bool, R: ScriptRegistry>(
    s: &mut GameState,
    entries_only: bool,
    r: &R,
    tr: &mut Vec<TraceHit>,
) {
    while s.pursuit.as_ref().is_some_and(|b| !entries_only || b.entries.is_some()) && s.phase != Phase::Over && !s.has_pending_response() {
        let Some(t) = s.pursuit.as_ref().unwrap().pending.front().copied() else {
            // The entry interrupted any move, so it finishes first.
            if let Some(batch) = s.pursuit.as_mut().unwrap().entries.take() {
                if s.pursuit.as_ref().unwrap().interrupted.is_none() {
                    s.pursuit = None;
                }
                crate::engine::check_state_based_with::<TRACE, R>(s, r, tr);
                batch.resume::<TRACE, R>(s, r, tr);
                continue;
            }
            match s.pursuit.take().unwrap().interrupted {
                Some(Path::Attack(m)) => m.resume::<TRACE, R>(s, r, tr),
                Some(Path::Defend(d)) => d.resume::<TRACE, R>(s, r, tr),
                None => return,
            }
            continue;
        };
        let routes = shortest(s, t);
        let b = s.pursuit.as_mut().unwrap();
        if routes.len() > 1 {
            b.routes = routes;
            return;
        }
        b.pending.pop_front();
        if let Some(path) = routes.first() {
            follow::<TRACE, R>(s, t, *path, r, tr)
        }
    }
}
