pub(crate) mod constrict;
pub(crate) mod following;
pub(crate) mod forced;
pub(crate) mod pursuit;
pub(crate) mod shot;
pub(crate) mod site;
pub(crate) mod site_displacement;
pub(crate) mod spell;
pub(crate) mod subsurface;
pub(crate) mod traps;

use crate::ecs::geometry;
use crate::cards::Keywords;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::ecs::relocate::plan_displacement;
use crate::engine::{Action, check_state_based_with};
use crate::grid::{Loc, NUM_SQUARES, Region, TerrainMasks};
use crate::stackvec::StackVec;
use crate::state::{Aura, GameState, Phase, Unit};

const REGIONS: [Region; 4] = [
    Region::Surface,
    Region::Underground,
    Region::Underwater,
    Region::Void,
];

/// Compact ordered locations. Zero marks the end of the encoded steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct MovePath(
    #[cfg_attr(feature = "ecs-replay", serde(with = "crate::ecs::snapshot::decimal_u64"))]
    u64,
);

#[cfg(feature = "ecs-replay")]
impl<'de> serde::Deserialize<'de> for MovePath {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = crate::ecs::snapshot::decimal_u64::deserialize(deserializer)?;
        let path = Self(code);
        let mut remaining = code;
        if path.len() > Self::MAX {
            return Err(serde::de::Error::custom("movement path has too many steps"));
        }
        while remaining != 0 {
            let encoded = remaining & ((1 << Self::BITS) - 1);
            if !(1..=(NUM_SQUARES * REGIONS.len()) as u64).contains(&encoded) {
                return Err(serde::de::Error::custom("invalid encoded movement step"));
            }
            remaining >>= Self::BITS;
        }
        Ok(path)
    }
}

impl MovePath {
    const BITS: usize = 7;
    const MAX: usize = u64::BITS as usize / Self::BITS;

    pub fn from_steps(steps: &[Loc]) -> Option<Self> {
        if steps.is_empty() || steps.len() > Self::MAX {
            return None;
        }
        let mut path = Self::default();
        for &step in steps {
            if usize::from(step.sq) >= NUM_SQUARES {
                return None;
            }
            path = path.append(step)?;
        }
        Some(path)
    }

    fn append(self, step: Loc) -> Option<Self> {
        let len = self.len();
        (len < Self::MAX)
            .then(|| Self(self.0 | (((location_key(step) + 1) as u64) << (len * Self::BITS))))
    }

    pub fn len(self) -> usize {
        (u64::BITS as usize - self.0.leading_zeros() as usize).div_ceil(Self::BITS)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn steps(self) -> impl Iterator<Item = Loc> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let key = (bits & ((1 << Self::BITS) - 1)) as usize - 1;
            bits >>= Self::BITS;
            Some(Loc {
                sq: (key % NUM_SQUARES) as u8,
                region: REGIONS[key / NUM_SQUARES],
            })
        })
    }

    pub fn destination(self) -> Option<Loc> {
        self.steps().last()
    }

    fn used_step(self, start: Loc, from: Loc, to: Loc) -> bool {
        let mut previous = start;
        for step in self.steps() {
            if previous == from && step == to {
                return true;
            }
            previous = step;
        }
        false
    }
}

fn location_key(loc: Loc) -> usize {
    loc.region as usize * NUM_SQUARES + usize::from(loc.sq)
}

fn at(unit: &Unit) -> Loc {
    Loc {
        sq: unit.sq,
        region: unit.region,
    }
}

fn position(unit: &Unit, loc: Loc) -> Unit {
    let mut placed = *unit;
    if loc != at(unit) {
        placed.sq = loc.sq;
        placed.region = loc.region;
        placed.carried_by = None;
        placed.burrowed_safely = false;
    }
    placed
}

pub(crate) fn steps_from(state: &GameState, unit: &Unit, terrain: TerrainMasks) -> impl Iterator<Item = Loc> {
    let masks = state.reachable_by(unit, terrain, 1);
    REGIONS
        .into_iter()
        .zip(masks)
        .flat_map(|(region, mut squares)| {
            std::iter::from_fn(move || {
                if squares == 0 {
                    return None;
                }
                let sq = squares.trailing_zeros() as u8;
                squares &= squares - 1;
                Some(Loc { sq, region })
            })
        })
}

pub(crate) fn shortest_path(state: &GameState, unit: &Unit, dest: Loc) -> Option<MovePath> {
    let start = at(unit);
    if dest == start || usize::from(dest.sq) >= NUM_SQUARES {
        return None;
    }
    let terrain = state.terrain_masks();
    let range = usize::from(state.movement_range(unit));
    let empty = MovePath::default();

    if steps_from(state, unit, terrain).any(|step| step == dest) {
        return empty.append(dest);
    }
    let mut queue = StackVec::<(Loc, MovePath, usize), { NUM_SQUARES * 4 }>::new();
    let mut visited = [usize::MAX; NUM_SQUARES * 4];
    queue.push((start, empty, 0));
    visited[location_key(start)] = 0;
    let mut next = 0;
    while next < queue.len() {
        let (from, path, spent) = queue[next];
        next += 1;
        let unit_here = position(unit, from);
        for step in steps_from(state, &unit_here, terrain) {
            let cost = usize::from(!crate::catalog::artifacts_avatars::step_is_free(
                state, &unit_here, from, step,
            ));
            let next_spent = spent + cost;
            let key = location_key(step);
            if next_spent > range || visited[key] <= next_spent {
                continue;
            }
            let Some(path) = path.append(step) else {
                continue;
            };
            if step == dest {
                return Some(path);
            }
            visited[key] = next_spent;
            queue.push((step, path, next_spent));
        }
    }
    None
}

/// The shortest route to every location in reach, counting only the steps that cost movement.
/// Routes that never return to a location follow, shortest first and at most `extra` of them.
pub(crate) fn offer_free_routes(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    range: u8,
    extra: usize,
    offer: &mut impl FnMut(MovePath, Loc),
) {
    let start = at(unit);
    let mut edges: [Option<smallvec::SmallVec<[(Loc, u8); 8]>>; NUM_SQUARES * 4] = [const { None }; NUM_SQUARES * 4];
    let mut best = [u8::MAX; NUM_SQUARES * 4];
    best[location_key(start)] = 0;
    let mut queue = std::collections::VecDeque::from([(start, MovePath::default(), 0u8, true)]);
    let mut spare = extra;
    while let Some((from, path, spent, shortest)) = queue.pop_front() {
        let steps = edges[location_key(from)].get_or_insert_with(|| {
            let placed = position(unit, from);
            steps_from(state, &placed, terrain)
                .map(|step| (step, u8::from(!crate::catalog::artifacts_avatars::step_is_free(state, &placed, from, step))))
                .collect()
        });
        for &(step, cost) in steps.iter() {
            let spent = spent + cost;
            if spent > range || step == start || path.steps().any(|been| been == step) {
                continue;
            }
            let better = shortest && spent < best[location_key(step)];
            if !better && spare == 0 {
                continue;
            }
            let Some(next) = path.append(step) else { continue };
            if better {
                best[location_key(step)] = spent;
            } else {
                spare -= 1;
            }
            offer(next, step);
            queue.push_back((step, next, spent, better));
        }
    }
}

pub(crate) fn valid_path(state: &GameState, unit: &Unit, path: MovePath) -> bool {
    if path.is_empty() {
        return false;
    }
    let range = usize::from(state.movement_range(unit));
    let terrain = state.terrain_masks();
    let start = at(unit);
    let mut prefix = MovePath::default();
    let mut placed = *unit;
    let mut spent = 0usize;
    for step in path.steps() {
        if prefix.used_step(start, at(&placed), step)
            || !steps_from(state, &placed, terrain).any(|option| option == step)
        {
            return false;
        }
        if !crate::catalog::artifacts_avatars::step_is_free(state, &placed, at(&placed), step) {
            spent += 1;
            if spent > range {
                return false;
            }
        }
        prefix = prefix.append(step).unwrap();
        placed = position(&placed, step);
    }
    true
}

pub(crate) fn offer_paths(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    range: u8,
    offer: &mut impl FnMut(MovePath, Loc),
) {
    // Many routes share a location, especially with free steps. Only the outgoing
    // edges are shared. Each route has its own spent movement and used steps.
    type Edges = smallvec::SmallVec<[(Loc, u8); 8]>;
    let start = at(unit);
    let edges = [const { std::cell::OnceCell::new() }; NUM_SQUARES * 4 + 1];
    let outgoing = |from: Loc, initial: bool| -> &Edges {
        // Returning to the start after dismounting differs from starting mounted.
        let key = if initial { NUM_SQUARES * 4 } else { location_key(from) };
        edges[key].get_or_init(|| {
            let mut placed = position(unit, from);
            if !initial {
                placed.carried_by = None;
            }
            steps_from(state, &placed, terrain).map(|step| {
                let free = crate::catalog::artifacts_avatars::step_is_free(state, &placed, from, step);
                (step, u8::from(!free))
            }).collect()
        })
    };

    fn visit<'a>(
        start: Loc, from: Loc, remaining: u8, path: MovePath,
        outgoing: &impl Fn(Loc, bool) -> &'a Edges,
        offer: &mut impl FnMut(MovePath, Loc),
    ) {
        if path.len() == MovePath::MAX { return; }
        for &(step, cost) in outgoing(from, path.is_empty()) {
            if cost > remaining || path.used_step(start, from, step) { continue; }
            if let Some(next) = path.append(step) {
                offer(next, step);
                visit(start, step, remaining - cost, next, outgoing, offer);
            }
        }
    }
    visit(start, start, range, MovePath::default(), &outgoing, offer);
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum PrintedSiteMovement {
    None,
    Immediate,
    Damage,
}

pub(crate) struct SiteVisit {
    id: u16,
    from: Option<Loc>,
    to: Loc,
    final_step: bool,
    lone: Option<u16>,
    acting: Acting,
}

/// Which cards act on a visit. The players' triggers can come at different points of the storyline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Acting {
    Everyone,
    /// The site itself.
    Site,
    /// The other cards that watch for an entry, such as Giant Shark and the auras on the site.
    Watchers,
}

impl SiteVisit {
    pub(crate) fn entry(id: u16, to: Loc, lone: bool) -> Self {
        Self {
            id,
            from: None,
            to,
            final_step: false,
            lone: lone.then_some(id),
            acting: Acting::Everyone,
        }
    }

    pub(crate) fn only(self, acting: Acting) -> Self {
        Self { acting, ..self }
    }
}

pub(crate) fn fire_printed_site_movement<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: crate::state::Site,
    SiteVisit {
        id,
        from,
        to,
        final_step,
        lone,
        acting,
    }: SiteVisit,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> PrintedSiteMovement {
    let (site_acts, watchers_act) = (acting != Acting::Watchers, acting != Acting::Site);
    if watchers_act && site.sq == to.sq && from.is_none_or(|f| f.sq != to.sq) {
        pursuit::enter(state, id, to);
    }
    if state.phase == Phase::Over
        || state.unit_index(id).is_none_or(|slot| state.unit_ignores_site_abilities(&state.units[slot]))
    {
        return PrintedSiteMovement::None;
    }
    // Leaving a site is not entering it.
    let departing = from.is_some_and(|from| from.sq == site.sq) && to.sq != site.sq;
    let modifiers_changed = !departing
        && crate::catalog::site_modifiers::on_minion_entered_site(state, id, site.sq, from.is_none(), acting);
    let sites_changed = !departing && site_acts
        && crate::catalog::site_triggers::on_minion_entered_site(state, id, site.sq, from.is_none(), lone);
    let identity_changed = !departing && watchers_act && crate::catalog::identity_control::on_minion_entered_site(state, id, site, from);
    let flights_changed = !departing && watchers_act && crate::catalog::minion_flights::on_minion_entered_site(state, id, from, to);
    let changed = modifiers_changed || sites_changed || identity_changed || flights_changed;
    if state.phase == Phase::Over || !site_acts || state.unit_index(id).is_none() || state.site_is_silenced(site.sq) {
        return if changed { PrintedSiteMovement::Immediate } else { PrintedSiteMovement::None };
    }
    if let Some(hook) = registry.site_movement(site.card) {
        hook(state, site, id, from, to, final_step);
        if TRACE {
            trace_site_movement(site, from, trace);
        }
        return PrintedSiteMovement::Immediate;
    }
    let Some(amount) = registry.site_movement_damage(site.card)
        .and_then(|damage| damage(state, site, id, from, to))
    else {
        return if changed { PrintedSiteMovement::Immediate } else { PrintedSiteMovement::None };
    };
    if TRACE {
        trace_site_movement(site, from, trace);
    }
    crate::damage::scripted::start_site::<TRACE, R>(state, site, to.region, id, amount, registry, trace);
    PrintedSiteMovement::Damage
}

fn trace_site_movement(site: crate::state::Site, from: Option<Loc>, trace: &mut Vec<TraceHit>) {
    trace.push(TraceHit {
        card: site.card,
        controller: site.controller,
        hook_kind: if from.is_some() { HookKind::SiteMovement } else { HookKind::SiteEntry },
    });
}

pub(crate) fn walk<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    path: MovePath,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    Walk::new(id, path).finish::<TRACE, R>(state, registry, trace);
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct AvatarRide {
    id: u16,
    from: Loc,
    to: Loc,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Walk {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) defending: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) shot_used: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) shot_passed: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    pub(crate) awaiting_shot: bool,
    pub(crate) id: u16,
    remaining: MovePath,
    last_move: Option<(Loc, Loc)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pending_entry: Option<(Loc, Loc)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    relocation_hooks: Option<RelocationHooks>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "CrossingDamage::is_empty"))]
    crossings: CrossingDamage,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pending_ride: Option<AvatarRide>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    last_ride: Option<AvatarRide>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pending_submerge: Option<(Loc, Loc)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    halted: bool,
    /// Forced steps ignore the unit's own movement rules and may move a disabled unit.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    forced: bool,
    /// Aino's own step may also cross between the realm's top and bottom edges.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    edge_hop: bool,
    /// Locations a unit under Blaze has left during this walk.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    trail: Vec<Loc>,
}

impl Walk {
    pub(crate) fn new(id: u16, remaining: MovePath) -> Self {
        Self {
            id,
            remaining,
            last_move: None,
            defending: false, shot_used: false, shot_passed: false, awaiting_shot: false,
            pending_entry: None,
            relocation_hooks: None,
            crossings: CrossingDamage::default(),
            pending_ride: None,
            last_ride: None,
            pending_submerge: None,
            halted: false,
            forced: false,
            edge_hop: false,
            trail: Vec::new(),
        }
    }

    pub(crate) fn edge_hop(id: u16, remaining: MovePath) -> Self {
        Self { edge_hop: true, ..Self::new(id, remaining) }
    }

    pub(crate) fn forced(id: u16, remaining: MovePath) -> Self {
        Self { forced: true, ..Self::new(id, remaining) }
    }

    pub(crate) fn finish<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if self.run::<TRACE, R>(state, registry, trace).is_none()
            && (state.death_flow.is_some() || crate::resolution::death::executing_wave(state))
        {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::Walk(self));
        }
    }

    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        self.run_with_callbacks::<TRACE, R>(state, false, registry, trace)
    }

    pub(crate) fn run_move_and_attack<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        self.run_with_callbacks::<TRACE, R>(state, true, registry, trace)
    }

    /// Run the walk. Once it has stopped, a unit under Blaze burns the trail it left,
    /// even when the unit died on the way.
    fn run_with_callbacks<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        ordinary_callbacks: bool,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        let finished = self.walk_steps::<TRACE, R>(state, ordinary_callbacks, registry, trace)?;
        if !self.trail.is_empty() && state.phase != Phase::Over {
            let trail = std::mem::take(&mut self.trail);
            crate::catalog::forced_travel::burn_trail::<TRACE, R>(state, self.id, &trail, registry, trace);
            if state.death_flow.is_some() || crate::resolution::death::wait_for_arrival(state) {
                return None;
            }
        }
        Some(finished)
    }

    fn walk_steps<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        ordinary_callbacks: bool,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        let id = self.id;
        loop {
            if self.crossings.advance::<TRACE, R>(state, registry, trace) {
                return None;
            }
            if let Some(hooks) = self.relocation_hooks.as_mut() {
                if hooks.advance::<TRACE, R>(state, registry, trace) {
                    return None;
                }
                self.relocation_hooks = None;
                if crate::resolution::death::wait_for_arrival(state) {
                    return None;
                }
                check_state_based_with::<TRACE, R>(state, registry, trace);
                if state.death_flow.is_some() {
                    return None;
                }
            }
            if let Some((from, to)) = self.pending_entry.take() {
                if state.phase == Phase::Over {
                    return Some(false);
                }
                if let Some(index) = state.unit_index(id).filter(|&i| at(&state.units[i]) == to) {
                    if ordinary_callbacks
                        && from.region == Region::Surface
                        && to.region == Region::Underwater
                        && state.units[index].card.movement_rules().contains(&MovementRule::DragOnSubmerge)
                    {
                        self.pending_submerge = Some((from, to));
                    }
                    self.relocation_hooks = RelocationHooks::for_step(
                        state, id, from, to, self.remaining.is_empty(),
                    );
                    self.last_move = Some((from, to));
                    continue;
                } else {
                    self.halted = true;
                    self.remaining = MovePath::default();
                    if self.pending_ride.is_none() {
                        return Some(false);
                    }
                }
            }
            if let Some((from, to)) = self.pending_submerge.take()
                && state.phase != Phase::Over
                && let Some(index) = state.unit_index(id)
                && at(&state.units[index]) == to
                && let Some(choice) = crate::movement::subsurface::eel_drag(
                    state, geometry::at_anchor(&state.units[index], from), to,
                )
            {
                choice.ask(state, crate::movement::spell::AfterFire::step_callback());
                return None;
            }
            if let Some(ride) = self.pending_ride.take()
                && state.phase != Phase::Over
                && state.unit_index(ride.id).is_some_and(|index| at(&state.units[index]) == ride.to)
            {
                self.relocation_hooks = RelocationHooks::for_step(
                    state, ride.id, ride.from, ride.to, self.remaining.is_empty(),
                );
                self.last_ride = Some(ride);
                continue;
            }
            self.awaiting_shot = false;
            if (ordinary_callbacks || self.defending) && pursuit::waiting(state) {
                return None;
            }
            if (ordinary_callbacks || self.defending) && !self.shot_used && !self.shot_passed
                && let Some(slot) = state.unit_index(id)
            {
                let mover = &state.units[slot];
                if let Some(crate::generated_rule_permissions::Interaction::RangedDuringBasicMove{include_origin})=mover.card.interaction() && (include_origin || self.last_move.is_some()) && !mover.silenced && mover.is_alive()
                    && crate::combat::projectile::ranged_range(state, mover) > 0
                    && (self.last_move.is_some() || valid_path(state, mover, self.remaining))
                {
                    self.awaiting_shot = true;
                    return None;
                }
            }
            let Some(step) = self.remaining.steps().next() else { break };
            self.shot_passed = false;
            self.remaining.0 >>= MovePath::BITS;
            let Some(slot) = state.unit_index(id) else {
                return Some(false);
            };
            let unit = state.units[slot];
            let from = at(&unit);
            let terrain = state.terrain_masks();
            if state.phase == Phase::Over
                || if self.forced {
                    !crate::movement::forced::step_legal(state, &unit, step, terrain)
                } else {
                    unit.is_disabled()
                        || !(steps_from(state, &unit, terrain).any(|option| option == step)
                            || (self.edge_hop && crate::catalog::minion_flights::edge_pair(&unit, step)))
                }
            {
                self.halted = true;
                self.remaining = MovePath::default();
                break;
            }
            detach_riders_at_border(state, &unit, step, terrain);
            let walls = CrossingWalls::capture(state, terrain.wrap);
            let riding_avatar = state.avatar_of(unit.controller).copied().filter(|avatar| {
                avatar.carried_by.is_some() && avatar.id != unit.id
            });
            state.relocate_unit(slot, step.sq, step.region, !self.forced);
            if crate::catalog::forced_travel::burning(state, id) {
                // A Megamoeba still occupies the location it steps from, so it hasn't departed.
                let moved = state.units[slot];
                self.trail.extend(crate::ecs::geometry::locations(state, &unit)
                    .filter(|&left| !crate::ecs::geometry::occupies(state, &moved, left)));
            }
            if let Some(avatar) = riding_avatar
                && let Some(to) = state.unit_index(avatar.id).map(|index| at(&state.units[index]))
                && to != at(&avatar)
            {
                self.pending_ride = Some(AvatarRide { id: avatar.id, from: at(&avatar), to });
            }
            if TRACE {
                trace.push(TraceHit {
                    card: unit.card,
                    controller: unit.controller,
                    hook_kind: if self.forced {
                        HookKind::ForcedStep { mover: id, to: step }
                    } else {
                        HookKind::MovementStep { mover: id, to: step }
                    },
                });
            }
            self.pending_entry = Some((from, step));
            self.crossings = walls.single(state, slot);
        }
        if state.phase != Phase::Over
            && let Some((from, to)) = self.last_move.take()
        {
            crate::catalog::vaults::stopped::<TRACE>(state, id, from, to, trace);
            if ordinary_callbacks
                && let Some(index) = state.unit_index(id)
                && let Some(choice) = crate::movement::subsurface::adtonitum_stop(
                    state, geometry::at_anchor(&state.units[index], from), to,
                )
            {
                choice.ask(state, crate::movement::spell::AfterFire::step_callback());
                return None;
            }
            if let Some(choice) = crate::movement::subsurface::unburrow_desert(state, id, from, to) {
                choice.ask(state, crate::movement::spell::AfterFire::step_callback());
                return None;
            }
        }
        if state.phase != Phase::Over && let Some(ride) = self.last_ride.take() {
            crate::catalog::vaults::stopped::<TRACE>(state, ride.id, ride.from, ride.to, trace);
        }
        Some(!self.halted && state.unit_index(id).is_some() && state.phase != Phase::Over)
    }
}

fn crosses_wall(unit: &Unit, from: Loc, to: Loc, squares: u32) -> bool {
    matches!(from.region, Region::Surface | Region::Void)
        && matches!(to.region, Region::Surface | Region::Void)
        && geometry::crossed_edge(unit, from, to, squares)
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum WallDamage {
    Fire,
    Brambles,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct CrossingHit {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    declared: bool,
    wall: Aura,
    kind: WallDamage,
    hits: StackVec<(u16, i16), 40>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CrossingDamage(std::collections::VecDeque<CrossingHit>);

type WallOrder = crate::turn::order::TriggerOrder<u16, { crate::state::AURA_CAPACITY }>;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CrossingOrder {
    active: crate::state::PlayerId,
    orders: [WallOrder; 2],
    prompt: Option<crate::ecs::prompt::PromptFrame<(), Action>>,
}

impl CrossingOrder {
    fn start(state: &mut GameState, hits: &std::collections::VecDeque<CrossingHit>) -> bool {
        let mut orders = [WallOrder::default(), WallOrder::default()];
        for hit in hits {
            orders[usize::from(hit.wall.controller)].push(hit.wall.id);
        }
        if orders.iter().all(|order| order.remaining().len() <= 1) {
            return false;
        }
        let mut crossing = Box::new(Self {
            active: state.active_player,
            orders,
            prompt: None,
        });
        crossing.next_prompt(state);
        state.wall_crossing_order = Some(crossing);
        crate::resolution::death::wait_for_crossing_order(state);
        true
    }

    fn next_prompt(&mut self, state: &mut GameState) {
        for player in crate::turn::order::storyline_order(self.active) {
            let order = &mut self.orders[usize::from(player)];
            if order.complete_if_forced() {
                continue;
            }
            let actions = order
                .remaining()
                .iter()
                .map(|&aura_id| Action::OrderWallCrossing { aura_id })
                .collect::<smallvec::SmallVec<_>>();
            self.prompt = Some(crate::ecs::prompt::PromptFrame::open(
                state,
                player,
                (),
                actions,
            ));
            break;
        }
    }

    pub(crate) fn prompt(&self) -> Option<&crate::ecs::prompt::PromptFrame<(), Action>> {
        self.prompt.as_ref()
    }

    pub(crate) fn respond(
        state: &mut GameState,
        player: crate::state::PlayerId,
        action: Action,
    ) -> Result<(), &'static str> {
        let Action::OrderWallCrossing { aura_id } = action else {
            return Err("choose a wall crossing trigger");
        };
        let order = state
            .wall_crossing_order
            .as_mut()
            .expect("active wall crossing order");
        let prompt = order.prompt.as_mut().expect("active wall crossing prompt");
        prompt
            .accept(player, &action)
            .map_err(|_| "illegal wall crossing order")?;
        order
            .prompt
            .take()
            .expect("accepted wall crossing order")
            .finish();
        order.orders[usize::from(player)]
            .choose(|&id| id == aura_id)
            .expect("offered wall crossing trigger");
        let mut order = state
            .wall_crossing_order
            .take()
            .expect("active wall crossing order");
        order.next_prompt(state);
        state.wall_crossing_order = Some(order);
        Ok(())
    }

    fn finish(mut self, crossings: &mut CrossingDamage) {
        for player in crate::turn::order::storyline_order(self.active) {
            while let Some(id) = self.orders[usize::from(player)].next_declared() {
                let index = crossings
                    .0
                    .iter()
                    .position(|hit| hit.wall.id == id)
                    .expect("declared wall crossing trigger");
                let mut hit = crossings.0.remove(index).expect("wall crossing occurrence");
                hit.declared = true;
                crossings.0.push_back(hit);
            }
        }
    }
}

impl CrossingDamage {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn advance<const TRACE: bool, R: ScriptRegistry>(
        &mut self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> bool {
        if state.phase != Phase::Over && self.0.len() > 1 && !self.0[0].declared {
            if let Some(order) = state.wall_crossing_order.take() {
                debug_assert!(order.prompt().is_none());
                order.finish(self);
            } else if CrossingOrder::start(state, &self.0) {
                return true;
            }
        }
        while state.phase != Phase::Over {
            let Some(CrossingHit { wall, kind, mut hits, .. }) = self.0.pop_front() else {
                break;
            };
            if !state.auras.iter().any(|aura| aura.id == wall.id && aura.card == wall.card) {
                continue;
            }
            for index in (0..hits.len()).rev() {
                if state.unit_index(hits[index].0).is_none() {
                    hits.remove(index);
                }
            }
            if hits.is_empty() {
                continue;
            }
            if TRACE {
                let squares = wall.sq_mask;
                trace.push(TraceHit {
                    card: wall.card,
                    controller: wall.controller,
                    hook_kind: match kind {
                        WallDamage::Fire => HookKind::WallOfFire { squares },
                        WallDamage::Brambles => HookKind::WallOfBrambles { squares },
                    },
                });
            }
            let ctx = EffectCtx {
                source_card: wall.card,
                source_unit: wall.animation.map(|_| wall.id),
                controller: wall.controller,
                sq: wall.border.map_or(wall.sq_mask.trailing_zeros() as u8, |border| border.square),
                region: Region::Surface,
                target_unit: None,
                target_sq: None,
            };
            crate::damage::scripted::start_effect::<TRACE, R>(
                state, ctx, hits.iter().copied(), crate::damage::scripted::Return::Settlement,
                registry, trace,
            );
            if state.death_flow.is_some() || crate::resolution::death::wait_for_arrival(state) {
                return true;
            }
        }
        false
    }
}

pub(crate) struct CrossingWalls {
    walls: StackVec<(Aura, WallDamage), 8>,
    airborne: StackVec<u16, 40>,
    origins: StackVec<(u16, Loc), 40>,
}

impl CrossingWalls {
    pub(crate) fn for_flight(state: &GameState, wrap: bool) -> Self {
        let mut walls = Self::capture(state, wrap);
        for index in (0..walls.walls.len()).rev() {
            if matches!(walls.walls[index].1, WallDamage::Brambles) {
                walls.walls.remove(index);
            }
        }
        walls
    }

    /// Capture the original edges and movement abilities before any relocation.
    pub(crate) fn capture(state: &GameState, wrap: bool) -> Self {
        let mut walls = StackVec::new();
        let mut has_brambles = false;
        for (&aura, damage) in crate::sites::rules::damaging_walls(state, wrap) {
            let mut wall = aura;
            wall.controller = crate::ecs::forms::aura_controller(state, &aura);
            has_brambles |= matches!(damage, WallDamage::Brambles);
            walls.push((wall, damage));
        }
        // Crossings with a forced order can resolve immediately.
        if walls.len() > 1 {
            walls.sort_by_key(|(wall, _)| wall.controller == state.active_player);
        }
        let mut airborne = StackVec::new();
        if has_brambles {
            for unit in &state.units {
                if state.unit_keywords(unit).has(Keywords::AIRBORNE) {
                    airborne.push(unit.id);
                }
            }
        }
        let mut origins = StackVec::new();
        if !walls.is_empty() {
            for unit in &state.units {
                origins.push((unit.id, at(unit)));
            }
        }
        Self { walls, airborne, origins }
    }

    fn hit(&self, wall: Aura, damage: WallDamage, unit: &Unit, from: Loc, to: Loc) -> Option<(u16, i16)> {
        // An animated wall's own movement is not a crossing of itself.
        if unit.id == wall.id || !crosses_wall(unit, from, to, wall.sq_mask) {
            return None;
        }
        let amount = match damage {
            WallDamage::Fire => 3,
            WallDamage::Brambles if unit.controller != wall.controller
                && from.region == Region::Surface && to.region == Region::Surface
                && !self.airborne.contains(&unit.id) => 2,
            WallDamage::Brambles => return None,
        };
        Some((unit.id, amount))
    }

    pub(crate) fn single(&self, state: &GameState, mover: usize) -> CrossingDamage {
        if self.walls.is_empty() {
            return CrossingDamage::default();
        }
        let mut movers = state.realm.with_riders(1 << mover, (1 << state.units.len()) - 1);
        for slot in crate::catalog::cage::prisoners_of_minion(state, state.units[mover].id) {
            movers |= 1 << slot;
        }
        let mut crossings = CrossingDamage::default();
        for &(wall, damage) in &self.walls {
            let mut hits = StackVec::<(u16, i16), 40>::new();
            for (index, unit) in state.units.iter().enumerate() {
                if movers & (1 << index) != 0
                    && let Some((_, from)) = self.origins.iter().find(|(id, _)| *id == unit.id)
                    && let Some(hit) = self.hit(wall, damage, unit, *from, at(unit))
                {
                    hits.push(hit);
                }
            }
            if !hits.is_empty() {
                crossings.0.push_back(CrossingHit { declared: false, wall, kind: damage, hits });
            }
        }
        crossings
    }

    pub(crate) fn batch(&self, moved: &ForcedMoves) -> CrossingDamage {
        let mut crossings = CrossingDamage::default();
        for &(wall, damage) in &self.walls {
            let mut hits = StackVec::<(u16, i16), 40>::new();
            for &(unit, to) in moved {
                if let Some(hit) = self.hit(wall, damage, &unit, at(&unit), to) {
                    hits.push(hit);
                }
            }
            if !hits.is_empty() {
                crossings.0.push_back(CrossingHit { declared: false, wall, kind: damage, hits });
            }
        }
        crossings
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Displacement {
    EnemyMove,
    Submerge,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MovementRule {
    ProtectNearby(Displacement),
    DragOnSubmerge,
    DamageOtherOnStop(i16),
}

pub(crate) fn nearby_protection(state: &GameState, unit: &Unit, action: Displacement) -> bool {
    state.units.iter().any(|source| {
        source.controller == unit.controller
            && source.card.movement_rules().contains(&MovementRule::ProtectNearby(action))
            && !source.is_disabled()
            && !source.silenced
            && geometry::in_proximity(state, source, unit, true)
    })
}

pub(crate) fn protected_from_forced_move(
    state: &GameState, actor: crate::state::PlayerId, unit: &Unit,
) -> bool {
    use crate::cards::Keywords;
    (!unit.is_disabled() && state.unit_keywords(unit).has(Keywords::IMMUNE_TO_FORCED_MOVEMENT))
        || crate::catalog::artifacts_avatars::protected_from_forced_move(unit)
        || (unit.controller != actor && nearby_protection(state, unit, Displacement::EnemyMove))
}

// Keep a carrier and two riders inline. Larger groups spill in order.
pub(crate) type ForcedMoves = smallvec::SmallVec<[(Unit, Loc); 3]>;
pub(crate) type PushDestinations = [Option<u8>; NUM_SQUARES];

pub(crate) fn blocked_border_moves(
    state: &GameState,
    unit: &Unit,
    destination: Region,
    terrain: TerrainMasks,
) -> u32 {
    if !matches!(unit.region, Region::Surface | Region::Void)
        || !matches!(destination, Region::Surface | Region::Void)
        || (terrain.ground_borders.is_empty() && terrain.air_borders.is_empty())
    {
        return 0;
    }
    let airborne = state.unit_keywords(unit).has(crate::cards::Keywords::AIRBORNE);
    let low_power = !terrain.air_borders.is_empty()
        && !unit.is_avatar
        && !airborne
        && !state.has_three_power(unit);
    let (surface, air) = terrain.crossing_borders(airborne, unit.is_avatar, low_power);
    let borders = if unit.region == Region::Surface && destination == Region::Surface {
        surface
    } else {
        air
    };
    borders.blocked_from(unit.sq, terrain.wrap)
}

/// A carrier can traverse a border that an individual rider cannot cross.
pub(crate) fn detach_riders_at_border(state: &mut GameState, mover: &Unit, to: Loc, terrain: TerrainMasks) {
    if terrain.ground_borders.is_empty() && terrain.air_borders.is_empty() {
        return;
    }
    let mut moving = StackVec::<(Unit, Loc), 40>::new();
    moving.push((*mover, to));
    while let Some((carrier, destination)) = moving.pop() {
        for index in 0..state.units.len() {
            let rider = state.units[index];
            if rider.carried_by != Some(carrier.id) {
                continue;
            }
            let to = geometry::rider_destination(&rider, &carrier, destination, terrain);
            let blocked = if rider.footprint.is_some() || carrier.footprint.is_some() {
                !geometry::may_force_to(state, &rider, to, terrain)
            } else {
                blocked_border_moves(state, &rider, to.region, terrain) & crate::grid::bit(to.sq) != 0
            };
            if blocked {
                let carrier = geometry::at_anchor(&carrier, destination);
                if !geometry::units_share_location(state, &rider, &carrier) {
                    state.units[index].carried_by = None;
                }
            } else {
                moving.push((rider, to));
            }
        }
    }
}

pub(crate) fn push_units(
    state: &mut GameState, actor: crate::state::PlayerId, destinations: &PushDestinations,
    selected: u64,
) -> ForcedMoves {
    if selected == 0 {
        return ForcedMoves::new();
    }
    let terrain = state.terrain_masks();
    let mut eligible = 0u64;
    for (index, unit) in state.units.iter().enumerate() {
        let Some(to) = destinations[unit.sq as usize] else { continue };
        if !crate::movement::forced::step_legal(state, unit, Loc { sq: to, region: unit.region }, terrain)
            || protected_from_forced_move(state, actor, unit)
            || crate::catalog::minion_flights::in_belly(state, unit)
        {
            continue;
        }
        eligible |= 1u64 << index;
    }

    relocate_together(state, destinations, selected, eligible)
}

pub(crate) fn relocate_together(
    state: &mut GameState, destinations: &PushDestinations, selected: u64, eligible: u64,
) -> ForcedMoves {
    plan_displacement(state, destinations, selected, eligible)
        .expect("displacement must preserve world invariants")
        .commit()
}

pub(crate) fn trace_step(trace: &mut Vec<TraceHit>, unit: Unit, to: Loc, own_step: bool) {
    trace.push(TraceHit {
        card: unit.card,
        controller: unit.controller,
        hook_kind: if own_step {
            HookKind::MovementStep { mover: unit.id, to }
        } else {
            HookKind::ForcedStep { mover: unit.id, to }
        },
    });
}


#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum RelocationHook {
    Site { sq: u8, from: Option<Loc>, to: Loc, lone: Option<u16> },
    Printed { source: crate::ecs::site_genesis::Occurrence, from: Option<Loc>, to: Loc, lone: Option<u16> },
    Ambush { from: Loc, to: Loc },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct RelocationHooks {
    id: u16,
    controller: crate::state::PlayerId,
    anchor: Loc,
    final_step: bool,
    remaining: smallvec::SmallVec<[RelocationHook; 4]>,
}

impl RelocationHooks {
    pub(crate) fn for_step(state: &mut GameState, id: u16, from: Loc, to: Loc, final_step: bool) -> Option<Self> {
        let entrant = state.units[state.unit_index(id)?];
        let before = geometry::at_anchor(&entrant, from);
        Some(Self::new(state, before, entrant, to, final_step, None))
    }

    pub(crate) fn for_relocation(state: &mut GameState, before: Unit, to: Loc, final_step: bool, grouped: u32) -> Option<Self> {
        let entrant = state.units[state.unit_index(before.id)?];
        if at(&entrant) != to { return None; }
        Some(Self::new(state, before, entrant, to, final_step, Some(grouped)))
    }

    pub(crate) fn for_site_entry(state: &GameState, id: u16, to: Loc) -> Option<Self> {
        let entrant = &state.units[state.unit_index(id)?];
        if !geometry::occupies(state, entrant, to) {
            return None;
        }
        Some(Self {
            id,
            controller: entrant.controller,
            anchor: at(entrant),
            final_step: false,
            remaining: smallvec::smallvec![RelocationHook::Site { sq: to.sq, from: None, to, lone: Some(id) }],
        })
    }

    fn new(state: &mut GameState, before: Unit, entrant: Unit, to: Loc, final_step: bool, grouped: Option<u32>) -> Self {
        use RelocationHook::{Ambush, Site};
        let mut hooks = Self {
            id: entrant.id,
            controller: entrant.controller,
            anchor: to,
            final_step,
            remaining: smallvec::SmallVec::new(),
        };
        let from = at(&before);
        let entered = geometry::occupied_squares(&entrant) & !geometry::occupied_squares(&before);
        if at(&entrant) != to {
            return hooks;
        }
        crate::catalog::site_modifiers::note_first_entrants(state, [(entrant.id, entered)]);
        crate::catalog::site_modifiers::retain_gate_voidwalk(state, &before, to);
        if geometry::banish_void_entry(state, entrant.id, entered) {
            return hooks;
        }
        let lone_at = |sq| match grouped {
            Some(mask) => (mask & crate::grid::bit(sq) == 0).then_some(entrant.id),
            None => crate::catalog::site_triggers::lone_step_enemy(state, &entrant, sq),
        };
        if entrant.footprint.is_none() {
            if from.sq != to.sq {
                hooks.remaining.push(Site { sq: from.sq, from: Some(from), to, lone: None });
                hooks.remaining.push(Site { sq: to.sq, from: Some(from), to, lone: lone_at(to.sq) });
            }
            hooks.remaining.push(Ambush { from, to });
            return hooks;
        }
        let previous: smallvec::SmallVec<[Loc; 4]> = geometry::locations(state, &before).collect();
        let current: smallvec::SmallVec<[Loc; 4]> = geometry::locations(state, &entrant).collect();
        for &departed in previous.iter().filter(|at| !current.contains(at)) {
            let destination = current.iter().copied().find(|at| at.sq == departed.sq).unwrap_or(to);
            hooks.remaining.push(Site { sq: departed.sq, from: Some(departed), to: destination, lone: None });
        }
        for &arrived in current.iter().filter(|at| !previous.contains(at)) {
            let origin = previous.iter().copied().find(|at| at.sq == arrived.sq).unwrap_or(from);
            if origin.sq != arrived.sq {
                hooks.remaining.push(Site { sq: arrived.sq, from: Some(origin), to: arrived, lone: lone_at(arrived.sq) });
            }
            hooks.remaining.push(Ambush { from: origin, to: arrived });
        }
        hooks
    }

    pub(crate) fn advance<const TRACE: bool, R: ScriptRegistry>(
        &mut self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> bool {
        if !state.unit_index(self.id).is_some_and(|index| at(&state.units[index]) == self.anchor) {
            return false;
        }
        let id = self.id;
        let final_step = self.final_step;
        let printed_damage_pending =
            |state: &mut GameState, site, from, to, lone, trace: &mut Vec<TraceHit>| {
                fire_printed_site_movement::<TRACE, R>(
                    state,
                    site,
                    SiteVisit {
                        id,
                        from,
                        to,
                        final_step,
                        lone,
                        acting: Acting::Everyone,
                    },
                    registry,
                    trace,
                ) == PrintedSiteMovement::Damage
                    && (crate::resolution::death::executing_wave(state)
                        || crate::resolution::death::wait_for_arrival(state))
            };
        while !self.remaining.is_empty() && state.phase != Phase::Over {
            match self.remaining.remove(0) {
                RelocationHook::Site { sq, from, to, lone } => {
                    if from.is_some_and(|f| f.sq == sq) {
                        crate::catalog::minion_restrictions::on_unit_departed_site(state, self.id, sq);
                        if state.death_flow.is_some() {
                            return true;
                        }
                    }
                    let Some(site) = state.sites[sq as usize].filter(|site| !site.is_rubble) else {
                        continue;
                    };
                    if crate::catalog::druid::resolve_site_entry::<TRACE, R>(
                        state, site, self.id, from, to, registry, trace,
                    ) && (crate::resolution::death::executing_wave(state) || crate::resolution::death::wait_for_arrival(state)) {
                        self.remaining.insert(0, RelocationHook::Printed { source: site.into(), from, to, lone });
                        return true;
                    }
                    if printed_damage_pending(state, site, from, to, lone, trace) {
                        return true;
                    }
                }
                RelocationHook::Printed { source, from, to, lone } => {
                    if from.is_none() && !state.unit_index(self.id).is_some_and(|index| {
                        geometry::occupies(state, &state.units[index], to)
                    }) {
                        continue;
                    }
                    if let Some(site) = source.find(state).filter(|site| !site.is_rubble)
                        && printed_damage_pending(state, site, from, to, lone, trace)
                    {
                        return true;
                    }
                }
                RelocationHook::Ambush { from, to } => {
                    crate::catalog::minion_restrictions::on_unit_moved_to(state, self.id, from, to);
                    surface_ambush::<TRACE, R>(state, self.id, self.controller, from, to, registry, trace);
                    if state.death_flow.is_some()
                        || crate::catalog::special_actions::on_arrival(state, self.id, from, to)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn surface_ambush<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, id: u16, controller: crate::state::PlayerId, from: Loc, to: Loc,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    if from == to || to.region != Region::Surface {
        return;
    }
    let mut ambushers = StackVec::<u16, 40>::new();
    for mummy in &state.units {
        if mummy.burrowed_safely && mummy.sq == to.sq && mummy.region == Region::Underground
            && matches!(mummy.card.summon_modifier(),Some(crate::generated_rule_permissions::SummonModifier::UndergroundAmbush {enemy_only,..}) if !enemy_only || mummy.controller!=controller) && !mummy.is_disabled() && !mummy.silenced
        {
            ambushers.push(mummy.id);
        }
    }
    for &mummy in &ambushers {
        if state.phase == Phase::Over || state.unit_index(id).is_none() {
            break;
        }
        let Some(slot) = state.unit_index(mummy) else { continue };
        let unit = state.units[slot];
        if !unit.burrowed_safely || unit.sq != to.sq || unit.region != Region::Underground {
            continue;
        }
        state.relocate_unit(slot, to.sq, to.region, false);
        if TRACE {
            trace.push(TraceHit {
                card: unit.card,
                controller: unit.controller,
                hook_kind: HookKind::ForcedMove { mover: mummy, to },
            });
            trace.push(TraceHit {
                card: unit.card,
                controller: unit.controller,
                hook_kind: HookKind::Ambush,
            });
        }
        crate::combat::fight_moved_unit::<TRACE, R>(state, unit, id, to, registry, trace);
    }
}
