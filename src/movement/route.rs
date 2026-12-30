//! A full packed path can be a prefix of a longer declaration. No unit
//! moves until the player commits the route. Only the next edges are
//! enumerated, even when the remaining free-movement graph contains cycles.

use super::{MovePath, RoutePreview, at, step_cost, voluntary_steps};
use crate::ecs::geometry;
use crate::effects::ScriptRegistry;
use crate::engine::{Action, PromptReply};
use crate::grid::{Loc, bit};
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Declaration {
    pub(crate) player: PlayerId,
    unit_id: u16,
    prefix: MovePath,
    extra: Vec<Loc>,
    // None once a declared step depends on a future arrival. In that
    // case the remaining budget is known only during resolution.
    spent: Option<u8>,
    defend_at: Option<Loc>,
    compulsory_ends: Option<[u32; 4]>,
}

impl Declaration {
    /// A route with a compulsory endpoint must be reachable without
    /// relying on arrival triggers. Only free declarations can supply
    /// speculative steps outside the generated menu.
    pub(crate) fn explicit_unit(&self) -> Option<u16> {
        (self.defend_at.is_none() && self.compulsory_ends.is_none()).then_some(self.unit_id)
    }

    fn steps(&self) -> impl Iterator<Item = Loc> {
        self.prefix.steps().chain(self.extra.iter().copied())
    }

    fn preview(&self, state: &GameState) -> Option<RoutePreview> {
        self.spent?;
        let unit = state.live_unit(self.unit_id)?;
        // A return to the origin after dismounting is still unmounted.
        Some(RoutePreview::along(state, unit, self.steps()))
    }

    fn position(&self, state: &GameState) -> Option<Unit> {
        let route = self.preview(state)?;
        let projection = state.movement_projection(&route.unit);
        let terrain = state.terrain_masks();
        let mut scratch = None;
        Some(route.mover(state, projection, terrain, &mut scratch))
    }

    fn used(&self, start: Loc, from: Loc, to: Loc) -> bool {
        let mut previous = start;
        for next in self.steps() {
            if previous == from && next == to {
                return true;
            }
            previous = next;
        }
        false
    }

    fn check_chunk(&self, state: &GameState, path: MovePath) -> Result<Option<u8>, &'static str> {
        let start = at(&state.live_unit(self.unit_id).ok_or("missing mover")?);
        let from = self.steps().last().expect("full prefix");
        if path.is_empty()
            || path.repeats_step(from)
            || path.edges(from).any(|(a, b)| self.used(start, a, b))
        {
            return Err("empty or repeated route extension");
        }
        // Keep offering individual steps as long as the declared route
        // can be projected. Never fire triggers to forecast extra edges.
        Ok(self.preview(state).and_then(|route| {
            super::project_path(state, route, path, self.spent?).map(|(_, spent)| spent)
        }))
    }

    fn extensions(&self, state: &GameState, placed: &Unit) -> impl Iterator<Item = (Loc, u8)> {
        let start = at(&state.live_unit(self.unit_id).expect("declaring mover"));
        let limit = state.movement_range(placed);
        voluntary_steps(state, placed, state.terrain_masks()).filter_map(move |step| {
            let spent = self.spent?.checked_add(step_cost(state, placed, step))?;
            (spent <= limit && !self.used(start, at(placed), step)).then_some((step, spent))
        })
    }

    fn can_finish(&self, state: &GameState, placed: Option<&Unit>) -> bool {
        if self.explicit_unit().is_some() {
            return true;
        }
        let Some(placed) = placed else { return false };
        self.defend_at
            .is_none_or(|dest| geometry::occupies(state, placed, dest))
            && self
                .compulsory_ends
                .is_none_or(|ends| ends[placed.region as usize] & bit(placed.sq) != 0)
    }

    pub(crate) fn offer(&self, state: &GameState, out: &mut Vec<Action>) {
        let placed = self.position(state);
        if self.can_finish(state, placed.as_ref()) {
            out.push(Action::FinishSelection);
        } else {
            // Discard a dead-end prefix without committing an illegal endpoint.
            out.push(Action::ChooseStep { dest: None });
        }
        if let Some(placed) = placed {
            out.extend(
                self.extensions(state, &placed)
                    .map(|(step, _)| Action::ChooseStep { dest: Some(step) }),
            );
        }
    }
}

// Mandatory attacks filter the ordinary list of offered destinations. Keep
// that restriction while the player extends a route past its representative.
fn compulsory_ends(state: &GameState, id: u16, registry: &impl ScriptRegistry) -> Option<[u32; 4]> {
    if !crate::catalog::minion_triggers::has_attack_obligations(state) {
        return None;
    }
    let mut ends = [0; 4];
    for action in state
        .grouped_actions_with(state.action_player(), registry)
        .actions
    {
        let dest = match action {
            Action::MoveUnit { unit_id, dest } if unit_id == id => dest,
            // A zero-step activation means this unit has no compulsory destination.
            Action::MoveByPath {
                unit_id,
                path,
                attack: None,
            } if unit_id == id => path.destination()?,
            _ => continue,
        };
        ends[dest.region as usize] |= bit(dest.sq);
    }
    Some(ends)
}

fn full_prefix(state: &GameState, unit: &Unit, prefix: MovePath) -> Option<(Declaration, bool)> {
    if prefix.len() != MovePath::CAPACITY {
        return None;
    }
    let projection = super::prefix_state(state, unit, prefix);
    let route = Declaration {
        player: unit.controller,
        unit_id: unit.id,
        prefix,
        extra: Vec::new(),
        spent: projection.map(|(_, spent)| spent),
        defend_at: None,
        compulsory_ends: None,
    };
    let can_extend =
        projection.is_some_and(|(placed, _)| route.extensions(state, &placed).next().is_some());
    Some((route, can_extend))
}

pub(crate) fn can_extend_prefix(state: &GameState, unit: &Unit, prefix: MovePath) -> bool {
    full_prefix(state, unit, prefix).is_some_and(|(_, can_extend)| can_extend)
}

/// Only a full prefix needs another decision. A compulsory move with no
/// projected continuation already has its final destination.
pub(crate) fn begin(
    state: &mut GameState,
    unit: Unit,
    prefix: MovePath,
    defend_at: Option<Loc>,
    registry: &impl ScriptRegistry,
) -> bool {
    let Some((mut route, can_extend)) = full_prefix(state, &unit, prefix) else {
        return false;
    };
    route.defend_at = defend_at;
    if defend_at.is_none() {
        route.compulsory_ends = compulsory_ends(state, unit.id, registry);
    }
    if route.explicit_unit().is_none() && !can_extend {
        return false;
    }
    state.route_declaration = Some(Box::new(route));
    true
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply {
        player,
        action,
        registry,
        trace,
    }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let route = state.route_declaration.as_ref().ok_or("no route pending")?;
    if player != route.player {
        return Err("wrong route chooser");
    }
    match action {
        Action::MoveByPath {
            unit_id,
            path,
            attack: None,
        } if route.explicit_unit() == Some(unit_id) => {
            let spent = route.check_chunk(state, path)?;
            let route = state.route_declaration.as_mut().expect("pending route");
            route.extra.extend(path.steps());
            route.spent = spent;
        }
        Action::ChooseStep { dest: Some(step) } => {
            let placed = route.position(state).ok_or("no projected extension")?;
            let (_, spent) = route
                .extensions(state, &placed)
                .find(|&(candidate, _)| candidate == step)
                .ok_or("illegal route extension")?;
            let route = state.route_declaration.as_mut().expect("pending route");
            route.extra.push(step);
            route.spent = Some(spent);
        }
        Action::ChooseStep { dest: None }
            if !route.can_finish(state, route.position(state).as_ref()) =>
        {
            state.route_declaration = None;
        }
        Action::FinishSelection if route.can_finish(state, route.position(state).as_ref()) => {
            let index = state.unit_index(route.unit_id).ok_or("missing mover")?;
            let route = state.route_declaration.take().expect("pending route");
            if route.defend_at.is_some() {
                crate::combat::finish_defense_route::<TRACE, R>(
                    state,
                    index,
                    route.prefix,
                    &route.extra,
                    registry,
                    trace,
                );
            } else {
                crate::engine::move_and_attack::<TRACE, R>(
                    state,
                    state.units[index],
                    route.prefix,
                    &route.extra,
                    None,
                    registry,
                    trace,
                )?;
            }
        }
        _ => return Err("invalid route choice"),
    }
    Ok(())
}
