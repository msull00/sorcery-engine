//! Forced movement along a path. Each unit takes its steps one at a time through the shared
//! movement walker, so walls, borders, site entry and ambush callbacks run at every step.
//! The unit's own movement allowance does not apply, and a disabled unit can be moved.

use std::collections::VecDeque;

use crate::cards::CardId;
use crate::ecs::geometry;
use crate::effects::{ScriptRegistry, TraceHit};
use crate::grid::{Loc, NUM_SQUARES, TerrainMasks, adjacent_mask, bit};
use crate::movement::{MovePath, Walk, location_key, protected_from_forced_move, steps_from};
use crate::state::{GameState, Phase, PlayerId, Unit};

#[cfg_attr(not(test), allow(dead_code))]
const MAX_ROUTES: usize = 64;

fn at(unit: &Unit) -> Loc {
    Loc { sq: unit.sq, region: unit.region }
}

/// Whether `unit` can be forced one step to `step`. Forced movement stays in the unit's region
/// and respects borders and entry bans, but not the unit's own movement abilities.
pub(crate) fn step_legal(state: &GameState, unit: &Unit, step: Loc, terrain: TerrainMasks) -> bool {
    if geometry::expands(unit) {
        return super::step_origins(state, unit, step, true).next().is_some();
    }
    step_from_anchor(state, unit, step, terrain)
}

pub(super) fn step_from_anchor(state: &GameState, unit: &Unit, step: Loc, terrain: TerrainMasks) -> bool {
    step.region == unit.region
        && step.sq != unit.sq
        && adjacent_mask(unit.sq, terrain.wrap) & bit(step.sq) != 0
        && (unit.footprint.is_none() || geometry::translation_retains_regions(unit, step, terrain))
        && geometry::may_force_to(state, unit, step, terrain)
}

/// Every route with the fewest steps from the unit to `dest`, ignoring its movement allowance.
/// Empty when the unit is already there, `dest` is in another region, or no route exists.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn shortest_routes(state: &GameState, id: u16, dest: Loc) -> Vec<MovePath> {
    let Some(unit) = state.unit_index(id).map(|index| state.units[index]) else {
        return Vec::new();
    };
    let start = at(&unit);
    if dest == start || dest.region != start.region {
        return Vec::new();
    }
    let terrain = state.terrain_masks();
    let mut distance = [u8::MAX; NUM_SQUARES];
    let mut before = [0u32; NUM_SQUARES];
    let mut queue = VecDeque::from([start.sq]);
    distance[usize::from(start.sq)] = 0;
    while let Some(from) = queue.pop_front() {
        let anchor = geometry::at_anchor(&unit, Loc { sq: from, region: start.region });
        let next = distance[usize::from(from)] + 1;
        for to in geometry::squares(adjacent_mask(from, terrain.wrap)) {
            let seen = distance[usize::from(to)];
            if (seen != u8::MAX && seen != next)
                || !step_legal(state, &anchor, Loc { sq: to, region: start.region }, terrain)
            {
                continue;
            }
            if seen == u8::MAX {
                distance[usize::from(to)] = next;
                queue.push_back(to);
            }
            before[usize::from(to)] |= bit(from);
        }
    }
    if distance[usize::from(dest.sq)] == u8::MAX {
        return Vec::new();
    }
    let mut routes = Vec::new();
    let mut reversed = vec![dest.sq];
    collect_routes(&before, start, &mut reversed, &mut routes);
    routes
}

/// Every shortest route that brings any portion of a unit to `dest`, using
/// its own ways of moving but ignoring its allowance. A unit already there
/// has one empty route. Restrictions such as Waterbound see the whole body.
pub(crate) fn own_shortest_routes(
    state: &GameState, id: u16, dest: Loc, allowed: impl Fn(&Unit) -> bool,
) -> Vec<MovePath> {
    own_shortest_routes_until(state, id, allowed, |unit| geometry::occupies(state, unit, dest))
}

/// Search all acceptable endpoints together so ties are kept only at the
/// shortest distance, even when both units occupy several locations.
pub(super) fn own_shortest_routes_until(
    state: &GameState, id: u16, allowed: impl Fn(&Unit) -> bool, reached: impl Fn(&Unit) -> bool,
) -> Vec<MovePath> {
    let mut routes = Vec::new();
    let Some(unit) = state.live_unit(id) else { return routes };
    let terrain = state.terrain_masks();
    let start = at(&unit);
    let mut distance = [usize::MAX; NUM_SQUARES * 4];
    distance[location_key(start)] = 0;
    let mut queue = VecDeque::from([(start, MovePath::default())]);
    while let Some((here, path)) = queue.pop_front() {
        // Several anchors can cover the destination at different distances.
        if routes.first().is_some_and(|first: &MovePath| path.len() > first.len()) {
            break;
        }
        let mut scratch = None;
        let placed = super::route_endpoint(
            state,
            &unit,
            here,
            path,
            crate::ecs::layers::MovementProjection::None,
            terrain,
            &mut scratch,
        );
        if reached(&placed) {
            routes.push(path);
            continue;
        }
        if !routes.is_empty() {
            continue;
        }
        for next in steps_from(state, &placed, terrain) {
            let known = &mut distance[location_key(next)];
            if *known < path.len() + 1 || !allowed(&super::position(&placed, next)) {
                continue;
            }
            if let Some(path) = path.append(next) {
                *known = path.len();
                queue.push_back((next, path));
            }
        }
    }
    routes
}

#[cfg_attr(not(test), allow(dead_code))]
fn collect_routes(
    before: &[u32; NUM_SQUARES],
    start: Loc,
    reversed: &mut Vec<u8>,
    routes: &mut Vec<MovePath>,
) {
    if routes.len() >= MAX_ROUTES {
        return;
    }
    let here = *reversed.last().expect("route has a destination");
    if here == start.sq {
        let steps: Vec<Loc> = reversed[..reversed.len() - 1]
            .iter()
            .rev()
            .map(|&sq| Loc { sq, region: start.region })
            .collect();
        routes.extend(MovePath::from_steps(&steps));
        return;
    }
    for from in geometry::squares(before[usize::from(here)]) {
        reversed.push(from);
        collect_routes(before, start, reversed, routes);
        reversed.pop();
    }
}

/// One unit's movement. `own_step` legs are lures, where the unit takes its own step.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Leg {
    pub(crate) id: u16,
    /// `None` when the unit is already at `dest`.
    pub(crate) path: Option<MovePath>,
    pub(crate) dest: Loc,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) own_step: bool,
}

impl Leg {
    /// A leg that follows `steps` from the unit's current location. The last step is `dest`.
    pub(crate) fn along(state: &GameState, id: u16, steps: &[Loc]) -> Option<Self> {
        let unit = state.units[state.unit_index(id)?];
        let dest = steps.last().copied().unwrap_or(at(&unit));
        Some(Self { id, path: MovePath::from_steps(steps), dest, own_step: false })
    }

    pub(crate) fn lure(mut self) -> Self {
        self.own_step = true;
        self
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Tail {
    Pursue(crate::movement::pursuit::Trigger),
    WardOnArrival { id: u16 },
    None,
    DamageAllocation(crate::catalog::damage_allocation::AfterMove),
    Travel(crate::catalog::forced_travel::AfterMove),
    IdentityMove(crate::catalog::identity_control::AfterMove),
    MinionFlight(crate::catalog::minion_flights::AfterMove),
    SpellMove(crate::catalog::spell_sequences::AfterMove),
    DrawAfterPull(crate::effects::EffectCtx),
    TurnStart,
    KillOthersOnArrival { mover: u16, dest: Loc },
    Constrict { source_id: u16, target_id: u16, at: Loc },
}

/// Where each leg ended, passed to the tail once every leg has run.
pub(crate) struct Outcome<'a> {
    legs: &'a [Progress],
}

/// Retain only the result, never a second copy of the traversed path.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Progress {
    id: u16,
    dest: Loc,
    completed_walk: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    extension_from: Option<Loc>,
}

impl Outcome<'_> {
    pub(crate) fn extension(&self, id: u16) -> Option<[Loc; 2]> {
        let leg = self.legs.iter().find(|leg| leg.id == id && leg.completed_walk)?;
        Some([leg.extension_from?, leg.dest])
    }

    /// Effects requiring an actual entry exclude a stationary, prevented or
    /// interrupted walk, even if a replacement put the unit at the destination.
    pub(crate) fn entered(&self, state: &GameState, id: u16) -> bool {
        self.legs.iter().any(|leg| leg.id == id && leg.completed_walk
            && state.unit_index(id).is_some_and(|i| {
                let unit = &state.units[i];
                unit.is_alive() && geometry::occupies(state, unit, leg.dest)
            }))
    }


    /// Units that are at their leg's destination now, including units that did not need to move.
    pub(crate) fn arrived(&self, state: &GameState) -> Vec<u16> {
        let mut ids = Vec::new();
        for leg in self.legs {
            if !ids.contains(&leg.id)
                && state.unit_index(leg.id).is_some_and(|index| geometry::occupies(state, &state.units[index], leg.dest))
            {
                ids.push(leg.id);
            }
        }
        ids
    }
}

/// Units moved one after another, each along its own path, then a card-specific tail.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ForcedMovement {
    actor: PlayerId,
    waiting: VecDeque<Leg>,
    finished: Vec<Progress>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    walk: Option<Walk>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    leave_artifact: Option<CardId>,
    /// A paused flight must finish its movement before resuming the parent summon.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    flight_entry: Option<Box<(crate::summon::EntryBatch, Option<crate::summon::Arrival>)>>,
    tail: Tail,
}

impl ForcedMovement {
    pub(crate) fn new(actor: PlayerId, legs: impl IntoIterator<Item = Leg>, tail: Tail) -> Self {
        Self {
            actor,
            waiting: legs.into_iter().collect(),
            finished: Vec::new(),
            walk: None,
            leave_artifact: None,
            flight_entry: None,
            tail,
        }
    }

    pub(crate) fn leaving(mut self, artifact: CardId) -> Self {
        self.leave_artifact = Some(artifact);
        self
    }

    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        Box::new(self).drive::<TRACE, R>(state, registry, trace);
    }

    /// A move with a strike at every step waits for redirection, prevention
    /// and deaths before the next leg can begin.
    pub(crate) fn after_strike<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if state.death_flow.is_some() || crate::damage::scripted::wait_for_choice(state) {
            crate::resolution::death::suspend_step(
                state, crate::resolution::death::Continuation::ForcedMovement(Box::new(self)),
            );
        } else {
            self.run::<TRACE, R>(state, registry, trace);
        }
    }

    // An automatic Genesis flight can pause at a site before the summoning
    // code gets its first chance to hand over the entry batch.
    pub(crate) fn awaits_entry(&self, id: u16) -> bool {
        matches!(self.tail, Tail::MinionFlight(_))
            && self.flight_entry.is_none()
            && self.finished.last().is_some_and(|leg| leg.id == id)
    }

    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        if let Tail::Travel(crate::catalog::forced_travel::AfterMove::Shot { zone: Some(zone), .. }) = self.tail {
            zone.transfer(state);
        }
        if let Some(entry) = &self.flight_entry {
            entry.0.finish_canceled(state);
        }
    }

    /// Resume after the settlement that suspended the walk has finished.
    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self: Box<Self>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if let Some((_, Some(arrival))) = state.minion_flights.entry.as_deref()
            && self.awaits_entry(arrival.id)
        {
            self.flight_entry = state.minion_flights.entry.take();
        }
        self.drive::<TRACE, R>(state, registry, trace);
    }

    fn drive<const TRACE: bool, R: ScriptRegistry>(
        mut self: Box<Self>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        loop {
            if state.phase == Phase::Over {
                self.finish_canceled(state);
                return;
            }
            if let Some(walk) = self.walk.as_mut() {
                let Some(completed) = walk.run_with_callbacks::<TRACE, R>(
                    state, super::WalkCaller::Effect { leave_artifact: self.leave_artifact }, registry, trace,
                ) else {
                    if matches!(self.tail, Tail::MinionFlight(_)) && self.flight_entry.is_none() {
                        self.flight_entry = state.minion_flights.entry.take();
                    }
                    if state.death_flow.is_none() && super::pursuit::ordering_arrivals(state) {
                        super::pursuit::interrupt_effect(state, super::pursuit::Interrupted::Walk(self));
                    } else if state.death_flow.is_some() || crate::resolution::death::executing_wave(state) {
                        crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::ForcedMovement(self));
                    }
                    return;
                };
                let leg = self.finished.last_mut().expect("scheduled walk");
                leg.completed_walk = completed;
                leg.extension_from = walk.extension_from;
                self.walk = None;
            }
            let Some(leg) = self.waiting.pop_front() else { break };
            self.finished.push(Progress { id: leg.id, dest: leg.dest, completed_walk: false, extension_from: None });
            let Some(path) = leg.path else { continue };
            let Some(unit) = state.unit_index(leg.id).map(|index| state.units[index]) else {
                continue;
            };
            if !leg.own_step
                && (protected_from_forced_move(state, self.actor, &unit)
                    || crate::catalog::minion_flights::in_belly(state, &unit))
            {
                continue;
            }
            let mut walk = if leg.own_step { Walk::new(leg.id, path) } else { Walk::forced(leg.id, path) };
            if !leg.own_step && geometry::expands(&unit) {
                // Slide has already selected the moving part and follows
                // it all the way in the chosen direction.
                if matches!(self.tail, Tail::DamageAllocation(crate::catalog::damage_allocation::AfterMove::Slide { .. })) {
                    walk.choosing_origin = true;
                }
                walk.origin_chooser = Some(self.actor);
            }
            self.walk = Some(walk);
        }
        let legs = std::mem::take(&mut self.finished);
        let outcome = Outcome { legs: &legs };
        match self.tail {
            Tail::None => {}
            Tail::WardOnArrival { id } => {
                if outcome.entered(state, id) && let Some(index) = state.unit_index(id) {
                    state.grant_ward_at(index);
                }
            }
            Tail::DamageAllocation(after) => after.run::<TRACE, R>(state, &outcome, registry, trace),
            Tail::Travel(after) => after.run::<TRACE, R>(state, &outcome, registry, trace),
            Tail::IdentityMove(after) => after.run::<TRACE, R>(state, &outcome, registry, trace),
            Tail::MinionFlight(after) => {
                let resumed = self.flight_entry.is_some();
                if let Some(entry) = self.flight_entry {
                    let (batch, arrival) = *entry;
                    crate::catalog::minion_flights::defer_entry(state, batch, arrival);
                }
                after.run::<TRACE, R>(state, &outcome, registry, trace);
                if resumed && state.minion_flights.prompt.is_none()
                    && let Some(entry) = state.minion_flights.entry.take()
                {
                    let (batch, arrival) = *entry;
                    batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
                }
            }
            Tail::SpellMove(after) => after.run::<TRACE, R>(state, &outcome, registry, trace),
            Tail::DrawAfterPull(ctx) => crate::catalog::zone_choices::draw_after_pull::<TRACE, R>(state, ctx, registry, trace),
            Tail::Pursue(t) => crate::movement::pursuit::fight::<TRACE,R>(state, t, registry, trace),
            Tail::Constrict { source_id, target_id, at } => crate::movement::constrict::bind::<TRACE,R>(state,source_id,target_id,at,registry,trace),
            Tail::KillOthersOnArrival { mover, dest } => {
                if outcome.entered(state, mover) {
                    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(mover), None);
                    crate::hooks::permanents::start_of_turn::kill_other_minions(state, mover, dest);
                }
                crate::turn::start::resume_after_movement::<TRACE, R>(state, registry, trace);
            }
            Tail::TurnStart => crate::turn::start::resume_after_movement::<TRACE, R>(state, registry, trace),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{DeckSpec, create_game};
    use crate::grid::Region;
    use crate::state::Site;

    fn realm() -> GameState {
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Avatar of Earth"),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 1);
        state.phase = Phase::Main;
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state
    }

    fn surface(sq: u8) -> Loc {
        Loc { sq, region: Region::Surface }
    }

    fn slug(state: &mut GameState, owner: PlayerId, sq: u8) -> u16 {
        summon_token_at(state, "Ten-tonne Slug", owner, sq, Region::Surface).unwrap()
    }

    fn square_of(state: &GameState, id: u16) -> u8 {
        state.units[state.unit_index(id).unwrap()].sq
    }

    fn run(state: &mut GameState, legs: Vec<Leg>) {
        ForcedMovement::new(0, legs, Tail::None).run::<false, _>(state, &NoopRegistry, &mut Vec::new());
    }

    fn walk(state: &mut GameState, id: u16, steps: &[Loc]) {
        let leg = Leg::along(state, id, steps).unwrap();
        run(state, vec![leg]);
    }

    #[test]
    fn terminal_flight_releases_child_and_parent_spells_once() {
        use crate::resolution::death::{self, Continuation};
        use crate::summon::EntryBatch;
        let mut state = realm();
        let inner = card_by_name("Knighthood").unwrap();
        let outer = card_by_name("Raise Dead").unwrap();
        let mut movement = ForcedMovement::new(0, [], Tail::MinionFlight(
            crate::catalog::minion_flights::AfterMove::Rolled { wheel: 2, left: 1 },
        ));
        movement.flight_entry = Some(Box::new((EntryBatch::for_spell(Some((inner, 0))), None)));
        death::wait_for_crossing_order(&mut state);
        death::suspend_step(&mut state, Continuation::ForcedMovement(Box::new(movement)));
        death::suspend_step(&mut state, Continuation::SummonEntries(EntryBatch::for_spell(Some((outer, 1)))));
        state.phase = Phase::Over;
        for _ in 0..2 {
            death::resume::<true, _>(&mut state, &NoopRegistry, &mut Vec::new());
            assert_eq!(state.players[0].cemetery.as_slice(), &[inner]);
            assert_eq!(state.players[1].cemetery.as_slice(), &[outer]);
            assert!(state.death_flow.is_none());
        }
    }

    #[test]
    fn shortest_routes_lists_every_tied_route_and_ignores_movement_allowance() {
        let mut state = realm();
        let id = slug(&mut state, 0, 0);
        assert_eq!(shortest_routes(&state, id, surface(6)).len(), 2, "two diagonal routes");
        assert_eq!(shortest_routes(&state, id, surface(2)).len(), 1);
        let far = shortest_routes(&state, id, surface(19));
        assert_eq!(far.len(), 35, "3 east and 4 north steps in any order");
        assert!(far.iter().all(|route| route.len() == 7), "a Slug moves 1, yet the route is 7 steps long");
        assert!(shortest_routes(&state, id, surface(0)).is_empty());
        assert!(shortest_routes(&state, id, Loc { sq: 6, region: Region::Underground }).is_empty());
    }

    #[test]
    fn shortest_routes_go_around_squares_a_unit_cannot_be_forced_into() {
        let mut state = realm();
        let id = slug(&mut state, 0, 0);
        state.sites[1] = None;
        let routes = shortest_routes(&state, id, surface(2));
        assert!(routes.iter().all(|route| !route.steps().any(|step| step.sq == 1)));
        assert_eq!(routes[0].len(), 4, "up, along and down around the void");
    }

    #[test]
    fn a_leg_moves_its_unit_step_by_step_even_when_the_unit_is_disabled() {
        let mut state = realm();
        let id = slug(&mut state, 0, 0);
        let index = state.unit_index(id).unwrap();
        state.units[index].disabled = true;
        let route = shortest_routes(&state, id, surface(19)).remove(0);
        let steps: Vec<Loc> = route.steps().collect();
        walk(&mut state, id, &steps);
        assert_eq!(square_of(&state, id), 19);
    }

    #[test]
    fn a_leg_stops_before_a_step_the_unit_cannot_be_forced_into() {
        let mut state = realm();
        let id = slug(&mut state, 0, 0);
        state.sites[3] = None;
        let steps: Vec<Loc> = (1..=4).map(surface).collect();
        walk(&mut state, id, &steps);
        assert_eq!(square_of(&state, id), 2);
    }

    #[test]
    fn legs_run_in_order_and_units_already_at_their_destination_stay() {
        let mut state = realm();
        let first = slug(&mut state, 0, 0);
        let second = slug(&mut state, 1, 5);
        let stay = slug(&mut state, 1, 10);
        let legs = vec![
            Leg::along(&state, first, &[surface(1), surface(2)]).unwrap(),
            Leg::along(&state, second, &[surface(6)]).unwrap(),
            Leg { id: stay, path: None, dest: surface(10), own_step: false },
        ];
        run(&mut state, legs);
        assert_eq!([first, second, stay].map(|id| square_of(&state, id)), [2, 6, 10]);
    }

    #[test]
    fn a_unit_immune_to_forced_movement_is_left_where_it_is_but_a_lure_still_moves_it() {
        let mut state = realm();
        let immune = summon_token_at(&mut state, "Talamh Dreig", 1, 5, Region::Surface).unwrap();
        walk(&mut state, immune, &[surface(6)]);
        assert_eq!(square_of(&state, immune), 5);
        let lure = Leg::along(&state, immune, &[surface(6)]).unwrap().lure();
        run(&mut state, vec![lure]);
        assert_eq!(square_of(&state, immune), 6);
    }
}
