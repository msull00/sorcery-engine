//! One-step pushes and flights from site effects.

use crate::ecs::geometry;
use crate::effects::{ScriptRegistry, TraceHit};
use crate::grid::{CardinalDirection, Loc, NUM_SQUARES, Region, adjacent_mask, bit};
use crate::movement::{CrossingWalls, push_units, protected_from_forced_move};
use crate::movement::spell::AfterFire;
use crate::state::{GameState, PlayerId, Unit};

/// Whether `actor` can force `unit` one step to `to` within its region.
pub(crate) fn push_legal(state: &GameState, actor: PlayerId, unit: &Unit, to: u8) -> bool {
    unit.region != Region::Void
        && !protected_from_forced_move(state, actor, unit)
        && crate::movement::forced::step_legal(
            state,
            unit,
            Loc { sq: to, region: unit.region },
            state.terrain_masks(),
        )
}

/// Every square `actor` can push `unit` to in one step.
pub(crate) fn push_destinations<'a>(
    state: &'a GameState, actor: PlayerId, unit: &'a Unit, terrain: crate::grid::TerrainMasks,
) -> impl Iterator<Item = u8> + 'a {
    let adjacent = if unit.region == Region::Void || protected_from_forced_move(state, actor, unit) {
        0
    } else {
        adjacent_mask(unit.sq, terrain.wrap)
    };
    geometry::squares(adjacent).filter(move |&sq| {
        crate::movement::forced::step_legal(state, unit, Loc { sq, region: unit.region }, terrain)
    })
}

/// Push the selected units together, one step from each square with a destination, then settle
/// departures, crossings, arrivals and deaths through the shared grouped-push pipeline.
pub(crate) fn push_together<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    actor: PlayerId,
    destinations: &[Option<u8>; NUM_SQUARES],
    selected: u64,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let walls = CrossingWalls::capture(state, state.edges_connected());
    let moves = push_units(state, actor, destinations, selected);
    AfterFire::pushed::<TRACE, R>(moves, walls, state, registry, trace);
}

/// Push one unit one step.
pub(crate) fn push_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    actor: PlayerId,
    unit_id: u16,
    to: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.unit_index(unit_id) else { return };
    let mut destinations = [None; NUM_SQUARES];
    destinations[usize::from(state.units[index].sq)] = Some(to);
    push_together::<TRACE, R>(state, actor, &destinations, 1u64 << index, registry, trace);
}

/// Mudslide: every unit at a land site in column `col` slides one step west or east.
pub(crate) fn slide_column<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    actor: PlayerId,
    col: u8,
    east: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let terrain = state.terrain_masks();
    let direction = if east { CardinalDirection::East } else { CardinalDirection::West };
    let column = (0..crate::grid::GRID_H)
        .fold(0, |mask, y| mask | bit(crate::grid::sq_of(usize::from(col), y)));
    let affected = terrain.land & column;
    let destinations = std::array::from_fn(|sq| direction.adjacent(sq as u8, terrain.wrap));
    let mut selected = 0u64;
    for (index, unit) in state.units.iter().enumerate() {
        if geometry::occupied_squares(unit) & affected != 0 {
            selected |= 1u64 << index;
        }
    }
    push_together::<TRACE, R>(state, actor, &destinations, selected, registry, trace);
}

/// Nearby surface sites a unit atop `site_sq` can be flown to. Flying crosses borders as if
/// Airborne, but the unit stays on the surface.
pub(crate) fn fly_destinations(state: &GameState, actor: PlayerId, unit: &Unit, site_sq: u8) -> Vec<u8> {
    if unit.region != Region::Surface || protected_from_forced_move(state, actor, unit) {
        return Vec::new();
    }
    let terrain = state.terrain_masks();
    let near = crate::grid::nearby_mask(site_sq, terrain.wrap) & !bit(site_sq);
    geometry::squares(near)
        .filter(|&to| {
            state.sites[usize::from(to)].is_some()
                && geometry::may_fly_to(state, unit, Loc { sq: to, region: Region::Surface }, terrain)
        })
        .collect()
}

/// Fly one unit to `to`, then settle its departure and arrival.
pub(crate) fn fly_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    unit_id: u16,
    to: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.unit_index(unit_id) else { return };
    let moves = crate::catalog::cage::teleport_unit_with_moves(state, index, Loc { sq: to, region: Region::Surface });
    crate::catalog::cage::Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
}
