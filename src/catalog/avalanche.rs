//! Avalanche disables the original swept cohort and carries units one crossing at a time.

use crate::ecs::geometry;
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::grid::{CardinalDirection, Loc, NUM_SQUARES, Region, bit};
use crate::movement::{CrossingWalls, ForcedMoves, PushSource, push_units};
use crate::movement::spell::{AfterFire, AfterFireTail};
use crate::state::{GameState, Phase, PlayerId};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Sweep {
    controller: PlayerId,
    direction: CardinalDirection,
    next: u8,
    area: u32,
}

pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    forward: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let direction = if (ctx.controller == 0)==forward {
        CardinalDirection::North
    } else {
        CardinalDirection::South
    };
    let mut area = 0;
    let mut next = Some(ctx.sq);
    while let Some(sq) = next.filter(|&sq| state.sites[usize::from(sq)].is_some()) {
        area |= bit(sq);
        next = direction.step(sq, 1);
    }

    // Disabling can remove movement abilities and passive protections. Determine
    // the complete starting cohort before changing any unit or starting a step.
    disable_surface(state, ctx.controller, area);
    Sweep {
        controller: ctx.controller,
        direction,
        next: ctx.sq,
        area,
    }
    .resume::<TRACE, R>(state, registry, trace);
}

fn disable_surface(state: &mut GameState, controller: PlayerId, area: u32) {
    let expiry = 1 << controller;
    let mut eligible = 0u64;
    for (index, unit) in state.units.iter().enumerate() {
        if !unit.is_avatar
            && !unit.marked_for_death
            && unit.disable_until_start_mask() & expiry == 0
            && geometry::locations(state, unit)
                .any(|at| at.region == Region::Surface && area & bit(at.sq) != 0)
            && !state.unit_cannot_be_modified(unit)
            && !state.unit_ignores_site_abilities(unit)
        {
            eligible |= 1 << index;
        }
    }
    if eligible == 0 {
        return;
    }
    for (index, unit) in state.units.iter_mut().enumerate() {
        if eligible & (1 << index) != 0 {
            unit.add_disable_until_start(expiry);
            unit.ward = false;
            unit.stealth = false;
        }
    }
    state.refresh_ongoing_effects();
}

impl Sweep {
    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if state.phase == Phase::Over {
            return;
        }
        let from = self.next;
        if state.sites[usize::from(from)].is_some() {
            // New occupants can enter the moving front during a Deathrite or stop.
            disable_surface(state, self.controller, bit(from));
        }
        let Some(to) = self.direction.step(from, 1).filter(|&to| {
            self.area & bit(to) != 0
                && state.sites[usize::from(from)].is_some()
                && state.sites[usize::from(to)].is_some()
        }) else {
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
            return;
        };
        self.next = to;
        let source = Loc {
            sq: from,
            region: Region::Surface,
        };
        let selected = state
            .units
            .iter()
            .enumerate()
            .fold(0, |mask, (index, unit)| {
                mask | (u64::from(
                    !unit.marked_for_death
                        && geometry::occupies(state, unit, source),
                ) << index)
            });
        let destinations =
            std::array::from_fn::<_, NUM_SQUARES, _>(|sq| self.direction.step(sq as u8, 1));
        let walls = CrossingWalls::capture(state, state.edges_connected());
        let moved = push_units(state, PushSource::Site(self.controller), &destinations, selected);
        let crossings = walls.batch(&moved);
        AfterFire::crossed::<TRACE, R>(
            moved,
            Some(AfterFireTail::Avalanche(self)),
            crossings,
            false,
            state,
            registry,
            trace,
        );
    }

    pub(crate) fn after_push<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        moved: &ForcedMoves,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        crate::catalog::vaults::stopped_together::<TRACE>(state, moved, trace);
        if !crate::catalog::vaults::suspend(state, crate::resolution::declared_draw::Continuation::Avalanche(self)) {
            self.resume::<TRACE, R>(state, registry, trace);
        }
    }
}
