pub(crate) mod constrict;
pub(crate) mod following;
pub(crate) mod forced;
pub(crate) mod pursuit;
pub(crate) mod route;
pub(crate) mod shot;
pub(crate) mod site;
pub(crate) mod site_displacement;
pub(crate) mod spell;
pub(crate) mod subsurface;
pub(crate) mod traps;

use crate::ecs::geometry;
use crate::cards::{CardId, Keywords};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::ecs::relocate::plan_displacement;
use crate::engine::{Action, check_state_based_with};
use crate::grid::{Loc, NUM_SQUARES, Region, TerrainMasks, bit};
use crate::stackvec::StackVec;
use crate::state::{Aura, GameState, Phase, PlayerId, Unit};

const REGIONS: [Region; 4] = [
    Region::Surface,
    Region::Underground,
    Region::Underwater,
    Region::Void,
];

/// Ordered locations packed nine to a word. Keeping this inline makes
/// movement actions copyable without allocating a path per offer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MovePath([u64; 3]);

// Preserve the original decimal string for all paths that fit in a word.
// Each additional word continues the route in the same order.
#[cfg(feature = "ecs-replay")]
impl serde::Serialize for MovePath {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let [first, second, third] = self.0;
        if second == 0 {
            crate::ecs::snapshot::decimal_u64::serialize(&first, serializer)
        } else if third == 0 {
            serializer.collect_str(&format_args!("{first}.{second}"))
        } else {
            serializer.collect_str(&format_args!("{first}.{second}.{third}"))
        }
    }
}

#[cfg(feature = "ecs-replay")]
impl<'de> serde::Deserialize<'de> for MovePath {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        let mut path = Self::default();
        for (index, part) in text.split('.').enumerate() {
            let mut word: u64 = part.parse().map_err(D::Error::custom)?;
            if word.to_string() != part || (index > 0 && word == 0)
                || path.len() != index * Self::PER_WORD
            {
                return Err(D::Error::custom("noncanonical movement path"));
            }
            let Some(slot) = path.0.get_mut(index) else {
                return Err(D::Error::custom("movement path has too many steps"));
            };
            if word >> (Self::BITS * Self::PER_WORD) != 0 {
                return Err(D::Error::custom("invalid movement word"));
            }
            *slot = word;
            while word != 0 {
                if !(1..=(NUM_SQUARES * REGIONS.len()) as u64).contains(&(word & Self::MASK)) {
                    return Err(D::Error::custom("invalid encoded movement step"));
                }
                word >>= Self::BITS;
            }
        }
        Ok(path)
    }
}

#[cfg(all(test, feature = "ecs-replay"))]
#[test]
fn movement_replay_preserves_legacy_codes_and_validates_every_word() {
    let steps: Vec<_> = (0..27)
        .map(|i| Loc {
            sq: i % 20,
            region: if i % 2 == 0 { Region::Surface } else { Region::Underwater },
        })
        .collect();
    for n in 0..=steps.len() {
        let path = if n == 0 {
            MovePath::default()
        } else {
            MovePath::from_steps(&steps[..n]).unwrap()
        };
        let encoded = serde_json::to_value(path).unwrap();
        if n <= 9 {
            let legacy = steps[..n].iter().enumerate().fold(0u64, |word, (i, step)| {
                let id = u64::from(step.sq) + 1 + 20 * step.region as u64;
                word | (id << (7 * i))
            });
            assert_eq!(encoded, legacy.to_string());
        }
        assert_eq!(serde_json::from_value::<MovePath>(encoded).unwrap(), path);
    }
    let word = serde_json::to_value(MovePath::from_steps(&steps[..9]).unwrap()).unwrap();
    let word = word.as_str().unwrap();
    for bad in ["", "01", "0.1", "1.1", "81", "128", "9223372036854775808"] {
        assert!(serde_json::from_value::<MovePath>(serde_json::json!(bad)).is_err());
    }
    for suffix in [
        "",
        "01",
        "0",
        "1.1",
        "81",
        "128",
        "9223372036854775808",
        &format!("{word}.{word}.1"),
    ] {
        let bad = format!("{word}.{suffix}");
        assert!(serde_json::from_value::<MovePath>(serde_json::json!(bad)).is_err());
    }
}

impl MovePath {
    const BITS: usize = 7;
    const MASK: u64 = (1 << Self::BITS) - 1;
    const PER_WORD: usize = u64::BITS as usize / Self::BITS;
    /// Maximum steps in one action. A longer voluntary route is completed
    /// with ChooseStep and FinishSelection after submitting this prefix.
    pub const CAPACITY: usize = 3 * Self::PER_WORD;

    pub fn from_steps(steps: &[Loc]) -> Option<Self> {
        if steps.is_empty() || steps.len() > Self::CAPACITY {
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

    pub(crate) fn append(mut self, step: Loc) -> Option<Self> {
        let len = self.len();
        let word = self.0.get_mut(len / Self::PER_WORD)?;
        *word |= ((location_key(step) + 1) as u64) << (len % Self::PER_WORD * Self::BITS);
        Some(self)
    }

    fn advance(&mut self) {
        for i in 0..self.0.len() - 1 {
            self.0[i] = (self.0[i] >> Self::BITS)
                | ((self.0[i + 1] & Self::MASK) << ((Self::PER_WORD - 1) * Self::BITS));
        }
        *self.0.last_mut().unwrap() >>= Self::BITS;
    }

    pub fn len(self) -> usize {
        self.0.iter().rposition(|&word| word != 0).map_or(0, |i| {
            i * Self::PER_WORD
                + (u64::BITS as usize - self.0[i].leading_zeros() as usize).div_ceil(Self::BITS)
        })
    }

    pub fn is_empty(self) -> bool {
        self.0[0] == 0
    }

    pub fn steps(self) -> impl Iterator<Item = Loc> {
        (0..self.len()).map(move |i| {
            let word = self.0[i / Self::PER_WORD];
            let key = ((word >> (i % Self::PER_WORD * Self::BITS)) & Self::MASK) as usize - 1;
            Loc {
                sq: (key % NUM_SQUARES) as u8,
                region: REGIONS[key / NUM_SQUARES],
            }
        })
    }

    pub fn destination(self) -> Option<Loc> {
        self.steps().last()
    }

    fn edges(self, mut from: Loc) -> impl Iterator<Item = (Loc, Loc)> {
        self.steps().map(move |to| (std::mem::replace(&mut from, to), to))
    }

    fn used_step(self, start: Loc, from: Loc, to: Loc) -> bool {
        self.edges(start).any(|edge| edge == (from, to))
    }

    fn repeats_step(self, start: Loc) -> bool {
        let mut prefix = MovePath::default();
        for (from, to) in self.edges(start) {
            if prefix.used_step(start, from, to) { return true; }
            prefix = prefix.append(to).expect("prefix fits");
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
        geometry::retain_location(&mut placed, loc);
        placed.sq = loc.sq;
        placed.region = loc.region;
        placed.carried_by = None;
        placed.burrowed_safely = false;
    }
    placed
}

pub(crate) fn along_path(unit: &Unit, dest: Loc, path: MovePath) -> Unit {
    if geometry::expands(unit) {
        path.steps().fold(*unit, |placed, step| position(&placed, step))
    } else {
        position(unit, dest)
    }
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

/// Legal origins of a single pseudopod. Each candidate must be able to
/// cross its own border. Other portions stay where they were.
pub(crate) fn step_origins<'a>(
    state: &'a GameState, unit: &'a Unit, dest: Loc, forced: bool,
) -> impl Iterator<Item = Loc> + 'a {
    let terrain = state.terrain_masks();
    geometry::locations(state, unit).filter(move |&from| {
        if from == dest { return false; }
        let mut part = *unit;
        geometry::anchor_on(&mut part, from);
        if forced {
            forced::step_from_anchor(state, &part, dest, terrain)
        } else {
            state.step_from_portion(&part, terrain)[dest.region as usize] & bit(dest.sq) != 0
        }
    })
}

/// Codex, Closest. Search from the moving Avatar, since its legal edges
/// can be directional. Each square in a layer remembers all equally short
/// first steps, without enumerating individual tied paths.
pub(crate) fn closest_steps(state: &GameState, source: &Unit, targets: u32) -> u32 {
    let mut frontier = bit(source.sq);
    if targets == 0 || targets & frontier != 0 { return 0; }
    let terrain = state.terrain_masks();
    let mut first = [0u32; NUM_SQUARES];
    let mut seen = frontier;
    while frontier != 0 {
        let mut next = 0;
        for sq in geometry::squares(frontier) {
            let here = position(source, Loc { sq, region: source.region });
            let reachable = state.reachable_by(&here, terrain, 1)[source.region as usize] & !seen;
            for step in geometry::squares(reachable) {
                first[usize::from(step)] |= if sq == source.sq { bit(step) } else { first[usize::from(sq)] };
            }
            next |= reachable;
        }
        if next & targets != 0 {
            return geometry::squares(next & targets).fold(0, |mask, sq| mask | first[usize::from(sq)]);
        }
        seen |= next;
        frontier = next;
    }
    0
}

pub(crate) fn shortest_path(state: &GameState, unit: &Unit, dest: Loc) -> Option<MovePath> {
    if (dest == at(unit) && !geometry::expands(unit)) || usize::from(dest.sq) >= NUM_SQUARES {
        return None;
    }
    let mut found = None;
    explore(state, unit, state.terrain_masks(), |path, step| {
        if step == dest { found = Some(path); }
        found.is_none()
    });
    found
}

/// Every location the unit can move to, one legal step at a time.
pub(crate) fn destinations(state: &GameState, unit: &Unit, terrain: TerrainMasks) -> [u32; 4] {
    let mut masks = [0; 4];
    explore(state, unit, terrain, |_, step| {
        masks[step.region as usize] |= bit(step.sq);
        true
    });
    if !geometry::expands(unit) { masks[unit.region as usize] &= !bit(unit.sq); }
    masks
}

/// A movement ability can disappear or come back when a mover crosses
/// a silence or disable boundary. Re-evaluate ongoing effects at hypothetical
/// positions without firing arrival triggers or mutating the actual game.
fn projected(
    state: &GameState,
    mut unit: Unit,
    projection: crate::ecs::layers::MovementProjection,
    terrain: TerrainMasks,
    scratch: &mut Option<GameState>,
) -> Unit {
    use crate::ecs::layers::MovementProjection;
    match projection {
        MovementProjection::None => unit,
        MovementProjection::BoundOnly(keywords) => {
            let occupied = geometry::occupied_squares(&unit);
            let disabled = (keywords.has(Keywords::WATERBOUND) && terrain.water & occupied == 0)
                || (keywords.has(Keywords::LANDBOUND) && terrain.land & occupied == 0);
            unit.location_disabled = disabled;
            if disabled {
                unit.ward = false;
                unit.stealth = false;
            }
            unit
        }
        MovementProjection::Full => {
            let Some(slot) = state.unit_index(unit.id) else { return unit };
            let preview = match scratch {
                Some(buf) => {
                    buf.clone_from(state);
                    buf
                }
                None => scratch.insert(state.clone()),
            };
            preview.units[slot] = unit;
            crate::resting::mark(preview, unit.id);
            preview.refresh_ongoing_effects();
            preview.units[slot]
        }
    }
}

/// Route selection can cross a Gate before the real unit has moved.
/// Keep the prospective grant separate from its own temporary abilities.
#[derive(Clone, Copy)]
struct RoutePreview {
    unit: Unit,
    gate: bool,
}

impl RoutePreview {
    fn new(unit: Unit) -> Self {
        Self { unit, gate: false }
    }

    fn step(self, state: &GameState, to: Loc) -> Self {
        Self {
            gate: crate::catalog::site_modifiers::gate_voidwalk_at(state, &self.unit, to, self.gate),
            unit: position(&self.unit, to),
        }
    }

    fn along(state: &GameState, unit: Unit, steps: impl Iterator<Item = Loc>) -> Self {
        steps.fold(Self::new(unit), |here, step| here.step(state, step))
    }

    fn mover(
        self,
        state: &GameState,
        projection: crate::ecs::layers::MovementProjection,
        terrain: TerrainMasks,
        scratch: &mut Option<GameState>,
    ) -> Unit {
        let mut unit = self.unit;
        if self.gate {
            unit.temp_keywords.0 |= Keywords::VOIDWALK;
        }
        projected(state, unit, projection, terrain, scratch)
    }
}

fn route_endpoint(
    state: &GameState,
    unit: &Unit,
    dest: Loc,
    path: MovePath,
    projection: crate::ecs::layers::MovementProjection,
    terrain: TerrainMasks,
    scratch: &mut Option<GameState>,
) -> Unit {
    if path.is_empty() { return *unit; }
    // An ordinary endpoint cannot retain a Gate grant. No need to
    // replay the preceding edges for each branch of the move menu.
    if dest.region == Region::Void || geometry::is_void_site(state, dest.sq) {
        RoutePreview::along(state, *unit, path.steps()).mover(state, projection, terrain, scratch)
    } else {
        projected(state, along_path(unit, dest, path), projection, terrain, scratch)
    }
}

/// A disabling location is a legal endpoint. The next voluntary step
/// requires the mover to be able to continue, even when that step is free.
fn voluntary_steps(state: &GameState, unit: &Unit, terrain: TerrainMasks) -> impl Iterator<Item = Loc> {
    (!unit.is_disabled()).then(|| steps_from(state, unit, terrain)).into_iter().flatten()
}

fn step_cost(state: &GameState, unit: &Unit, dest: Loc) -> u8 {
    u8::from(!crate::catalog::artifacts_avatars::step_is_free(state, unit, at(unit), dest))
}

/// Visit locations in order of their distance, each with a shortest path to it.
/// Offers and moves share this search, so a unit can always make a move it is offered.
fn explore(state: &GameState, unit: &Unit, terrain: TerrainMasks, mut visit: impl FnMut(MovePath, Loc) -> bool) {
    use crate::ecs::layers::MovementProjection;
    let start = at(unit);
    let projection = state.movement_projection(unit);
    let full = projection == MovementProjection::Full;
    let free_steps = full || crate::catalog::artifacts_avatars::may_step_freely(state, unit)
        || crate::catalog::site_triggers::updraft_ridge_in(state, unit, terrain.land | terrain.water);
    let allowance = usize::from(state.movement_range(unit));
    let mut scratch = None;
    // A free step can reach a location again with more movement left.
    let mut queue = smallvec::SmallVec::<[(Loc, MovePath, usize); 24]>::new();
    let mut visited = [usize::MAX; NUM_SQUARES * 4];
    queue.push((start, MovePath::default(), 0));
    if !geometry::expands(unit) { visited[location_key(start)] = 0; }
    let mut next = 0;
    while next < queue.len() {
        let (from, path, spent) = queue[next];
        next += 1;
        let unit_here = route_endpoint(state, unit, from, path, projection, terrain, &mut scratch);
        let range = if full { usize::from(state.movement_range(&unit_here)) } else { allowance };
        // Only a free step can follow once the movement is spent.
        if spent >= range && !free_steps {
            continue;
        }
        for step in voluntary_steps(state, &unit_here, terrain) {
            let cost = usize::from(step_cost(state, &unit_here, step));
            let next_spent = spent + cost;
            let key = location_key(step);
            if next_spent > range || visited[key] <= next_spent {
                continue;
            }
            let Some(path) = path.append(step) else {
                continue;
            };
            if !visit(path, step) {
                return;
            }
            visited[key] = next_spent;
            if full || free_steps || next_spent < allowance {
                queue.push((step, path, next_spent));
            }
        }
    }
}

/// List short alternatives, while reserving room for every reachable destination.
/// A location reached with less spent movement can unlock further destinations.
/// Longer detours remain selectable through `GameState::route_extensions`.
pub(crate) fn offer_paths(
    state: &GameState,
    unit: &Unit,
    terrain: TerrainMasks,
    range: u8,
    mut offer: impl FnMut(MovePath),
) {
    use crate::ecs::layers::MovementProjection;
    const ALTERNATIVES: usize = 200;
    let start = at(unit);
    let projection = state.movement_projection(unit);
    let full = projection == MovementProjection::Full;
    let mut scratch = None;
    type Edges = smallvec::SmallVec<[(Loc, u8); 8]>;
    let mut edges: [Option<(u8, Edges)>; NUM_SQUARES * 4 + 1] = [const { None }; NUM_SQUARES * 4 + 1];
    let mut best = [u8::MAX; NUM_SQUARES * 4];
    let mut queue = std::collections::VecDeque::from([(start, MovePath::default(), 0u8)]);
    let mut spare = ALTERNATIVES;
    while let Some((from, path, spent)) = queue.pop_front() {
        if path.len() == MovePath::CAPACITY { continue; }
        // A return to the starting square can differ from starting mounted.
        let key = if path.is_empty() { NUM_SQUARES * 4 } else { location_key(from) };
        // Each extension changes the footprint and hence the next set of origins.
        if geometry::expands(unit) { edges[key] = None; }
        let (limit, steps) = edges[key].get_or_insert_with(|| {
            let mut placed = route_endpoint(state, unit, from, path, projection, terrain, &mut scratch);
            if !path.is_empty() { placed.carried_by = None; }
            let mut choices: Edges = voluntary_steps(state, &placed, terrain)
                .map(|step| (step, step_cost(state, &placed, step)))
                .collect();
            // Break ties from the mover's side. Mirroring the board must
            // mirror even the shorter list of alternative routes.
            if unit.controller == 1 {
                choices.sort_unstable_by_key(|(step, _)| (step.region as u8, std::cmp::Reverse(step.sq)));
            }
            (if full { state.movement_range(&placed) } else { range }, choices)
        });
        for &(step, cost) in steps.iter() {
            let spent = spent + cost;
            if spent > *limit || path.used_step(start, from, step) {
                continue;
            }
            let known = &mut best[location_key(step)];
            if spent < *known {
                *known = spent;
            } else if spare > 0 {
                spare -= 1;
            } else {
                continue;
            }
            let next = path.append(step).expect("checked route length");
            offer(next);
            queue.push_back((step, next, spent));
        }
    }
}

/// A declaration may depend on a future trigger, such as Mariner’s Curse
/// submerging the mover. Validate the first step and the ban on repeating
/// directed edges. Walk checks the actual origin, budget and legality of
/// each subsequent step when the previous arrival has resolved.
pub(crate) fn valid_path(state: &GameState, unit: &Unit, path: MovePath) -> bool {
    let Some(first) = path.steps().next() else { return false };
    steps_from(state, unit, state.terrain_masks()).any(|dest| dest == first)
        && !path.repeats_step(at(unit))
}

/// Range of Motion uses ongoing effects but cannot presume a triggered
/// ability will fire. This stricter test also validates menu extensions.
pub(crate) fn reachable_path(state: &GameState, unit: &Unit, path: MovePath) -> bool {
    !path.is_empty() && prefix_state(state, unit, path).is_some()
}

fn prefix_state(state: &GameState, unit: &Unit, path: MovePath) -> Option<(Unit, u8)> {
    if path.repeats_step(at(unit)) { return None; }
    project_path(state, RoutePreview::new(*unit), path, 0)
}

fn project_path(state: &GameState, mut route: RoutePreview, path: MovePath, mut spent: u8) -> Option<(Unit, u8)> {
    let projection = state.movement_projection(&route.unit);
    let terrain = state.terrain_masks();
    let mut scratch = None;
    let mut placed = route.mover(state, projection, terrain, &mut scratch);
    for step in path.steps() {
        if !voluntary_steps(state, &placed, terrain).any(|option| option == step) {
            return None;
        }
        spent = spent.checked_add(step_cost(state, &placed, step))?;
        if spent > state.movement_range(&placed) { return None; }
        route = route.step(state, step);
        placed = route.mover(state, projection, terrain, &mut scratch);
    }
    Some((placed, spent))
}

/// Granted steps and paid moves prohibit repeating a directed edge.
fn new_steps<'a>(
    state: &'a GameState, unit: &Unit, placed: &'a Unit, path: MovePath,
) -> impl Iterator<Item = Loc> + 'a {
    let start = at(unit);
    voluntary_steps(state, placed, state.terrain_masks())
        .filter(move |&step| !path.used_step(start, at(placed), step))
}

/// A grant counts steps itself, independently of printed movement and free steps.
pub(crate) fn granted_steps(state: &GameState, id: u16, path: MovePath, offer: impl FnMut(Loc)) {
    let Some(unit) = state.live_unit(id) else { return };
    let terrain = state.terrain_masks();
    let mut scratch = None;
    let placed = RoutePreview::along(state, unit, path.steps())
        .mover(state, state.movement_projection(&unit), terrain, &mut scratch);
    new_steps(state, &unit, &placed, path).for_each(offer);
}

impl GameState {
    /// Extend a voluntary route by one step without moving or tapping the unit.
    /// Start with an empty path. At [MovePath::CAPACITY], submit the full
    /// prefix. If the path can continue, choose more steps with
    /// [Action::ChooseStep] and commit with [Action::FinishSelection].
    /// Hosted games use the authenticated session method.
    pub fn route_extensions(&self, unit_id: u16, prefix: MovePath) -> Vec<MovePath> {
        let Some(unit) = self.live_unit(unit_id) else { return Vec::new() };
        if prefix.len() == MovePath::CAPACITY { return Vec::new(); }
        let Some((placed, spent)) = prefix_state(self, &unit, prefix) else { return Vec::new() };
        let limit = self.movement_range(&placed);
        new_steps(self, &unit, &placed, prefix)
            .filter(|&step| spent + step_cost(self, &placed, step) <= limit)
            .filter_map(|step| prefix.append(step))
            .collect()
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum PrintedSiteMovement {
    None,
    Immediate,
    Damage,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SiteVisit {
    pub(crate) id: u16,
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

    /// The same site can see a summon or a step. Only offer its trigger
    /// for ordering when that particular entry satisfies the condition.
    pub(crate) fn reaction<R: ScriptRegistry>(
        self, state: &GameState, site: crate::state::Site, unit: &Unit, registry: &R,
    ) -> PrintedSiteMovement {
        use crate::sites::rules::SiteTrigger;
        if site.is_rubble || self.acting == Acting::Watchers
            || state.unit_ignores_site_abilities(unit) || state.site_is_silenced(site.sq)
        {
            return PrintedSiteMovement::None;
        }
        if registry.site_movement_damage(site.card)
            .is_some_and(|damage| damage(state, site, self.id, self.from, self.to).is_some())
        {
            return PrintedSiteMovement::Damage;
        }
        let asks = match site.card.site_trigger() {
            Some(SiteTrigger::FirstLoneEnemyDiscardOrStrike { .. }) =>
                self.lone.is_some() && site.controller != unit.controller && !site.triggered_this_turn,
            Some(SiteTrigger::OnSummonKillNearbyEnemyBeast { .. }) =>
                self.from.is_none() && !unit.is_avatar && unit.controller == site.controller,
            Some(SiteTrigger::OnUndeadEntryPushAnotherOneStep) => !unit.is_avatar
                && state.belongs_to(unit, crate::generated_cards::UNDEAD_MINION_TYPE),
            _ => false,
        };
        if asks || crate::catalog::site_modifiers::acts_on_entry(state, site, unit)
            || (registry.site_movement(site.card).is_some()
                && crate::hooks::movement::applies(state, site, unit, self.from, self.to))
        {
            PrintedSiteMovement::Immediate
        } else {
            PrintedSiteMovement::None
        }
    }

}

pub(crate) fn fire_printed_site_movement<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    site: crate::state::Site,
    visit: SiteVisit,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> PrintedSiteMovement {
    let SiteVisit { id, from, to, final_step, lone, acting } = visit;
    let Some(index) = state.unit_index(id) else { return PrintedSiteMovement::None };
    if state.phase == Phase::Over {
        return PrintedSiteMovement::None;
    }
    // Protection from sites still allows the entrant's own abilities
    // (e.g. Peace Offering) and independent auras to see the entry.
    let site_acts = acting != Acting::Watchers && !state.unit_ignores_site_abilities(&state.units[index]);
    let watchers_act = acting != Acting::Site;
    // Leaving a site is not entering it.
    let departing = from.is_some_and(|from| from.sq == site.sq) && to.sq != site.sq;
    let modifiers_changed = !departing
        && crate::catalog::site_modifiers::on_minion_entered_site(state, id, site.sq, acting);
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
struct Step {
    id: u16,
    from: Loc,
    to: Loc,
    shape: Option<geometry::Footprint>,
}

impl Step {
    fn new(before: &Unit, to: Loc) -> Self {
        Self { id: before.id, from: at(before), to, shape: before.footprint }
    }

    fn hooks(self, state: &mut GameState, final_step: bool) -> Option<RelocationHooks> {
        let entrant = state.units[state.unit_index(self.id)?];
        if at(&entrant) != self.to {
            return None;
        }
        let before = Unit { footprint: self.shape, ..geometry::at_anchor(&entrant, self.from) };
        Some(RelocationHooks::new(state, before, entrant, self.to, final_step, None))
    }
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
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    choosing_origin: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    origin_chooser: Option<crate::state::PlayerId>,
    /// A spell can care which parts actually moved (Whirling Blades).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    extension_from: Option<Loc>,
    remaining: MovePath,
    /// Further chunks in reverse order, so crossing a word boundary cannot
    /// terminate the walk or issue stop and arrival callbacks early.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    continuation: Vec<MovePath>,
    // A prompt can interrupt movement between any two paid steps.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "unspent"))]
    spent: u8,
    last_move: Option<(Loc, Loc)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pending_entry: Option<Step>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    relocation_hooks: Option<RelocationHooks>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "CrossingDamage::is_empty"))]
    crossings: CrossingDamage,
    /// Passengers and prisoners move in the same step. Finish each arrival before continuing.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    riders: Vec<Step>,
    next_rider: usize,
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

#[cfg(feature = "ecs-replay")]
fn unspent(spent: &u8) -> bool { *spent == 0 }

#[derive(Clone, Copy, PartialEq, Eq)]
enum WalkCaller {
    Direct,
    MoveAndAttack,
    Effect { leave_artifact: Option<CardId> },
}

impl Walk {
    pub(crate) fn new(id: u16, remaining: MovePath) -> Self {
        Self {
            id,
            choosing_origin: false,
            origin_chooser: None,
            extension_from: None,
            remaining,
            continuation: Vec::new(),
            spent: 0,
            last_move: None,
            defending: false, shot_used: false, shot_passed: false, awaiting_shot: false,
            pending_entry: None,
            relocation_hooks: None,
            crossings: CrossingDamage::default(),
            riders: Vec::new(),
            next_rider: 0,
            pending_submerge: None,
            halted: false,
            forced: false,
            edge_hop: false,
            trail: Vec::new(),
        }
    }

    pub(crate) fn extended(id: u16, prefix: MovePath, extra: &[Loc]) -> Self {
        let mut walk = Self::new(id, prefix);
        walk.continuation = extra.chunks(MovePath::CAPACITY).rev()
            .map(|chunk| MovePath::from_steps(chunk).expect("validated continuation"))
            .collect();
        walk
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
        self.run_with_callbacks::<TRACE, R>(state, WalkCaller::Direct, registry, trace)
    }

    pub(crate) fn run_move_and_attack<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        self.run_with_callbacks::<TRACE, R>(state, WalkCaller::MoveAndAttack, registry, trace)
    }

    /// Run the walk. Once it has stopped, a unit under Blaze burns the trail it left,
    /// even when the unit died on the way.
    fn run_with_callbacks<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        caller: WalkCaller,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        let finished = self.walk_steps::<TRACE, R>(state, caller, registry, trace)?;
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
        caller: WalkCaller,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<bool> {
        let ordinary_callbacks = caller == WalkCaller::MoveAndAttack;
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
                // A nested walk cannot start its own state-based scan.
                // Yield to the enclosing settlement before the next step.
                if crate::resolution::death::executing_wave(state)
                    || crate::resolution::death::wait_for_arrival(state)
                {
                    return None;
                }
                check_state_based_with::<TRACE, R>(state, registry, trace);
                if state.death_flow.is_some() {
                    return None;
                }
            }
            if let Some(step @ Step { from, to, .. }) = self.pending_entry.take() {
                if state.phase == Phase::Over {
                    return Some(false);
                }
                if state.unit_index(id).is_some_and(|i| at(&state.units[i]) == to) {
                    if (ordinary_callbacks || self.defending)
                        && from.region == Region::Surface
                        && to.region == Region::Underwater
                    {
                        self.pending_submerge = Some((from, to));
                    }
                    self.relocation_hooks = step.hooks(state, self.remaining.is_empty());
                    self.last_move = Some((from, to));
                    continue;
                } else {
                    self.halted = true;
                    self.remaining = MovePath::default();
                    if self.riders.is_empty() {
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
            if let Some(ride) = self.riders.get(self.next_rider).copied()
                && state.phase != Phase::Over
            {
                self.next_rider += 1;
                self.relocation_hooks = ride.hooks(state, self.remaining.is_empty());
                continue;
            }
            self.awaiting_shot = false;
            if ((ordinary_callbacks || self.defending) && pursuit::waiting(state))
                || (matches!(caller, WalkCaller::Effect { .. }) && pursuit::ordering_arrivals(state))
            {
                return None;
            }
            if (ordinary_callbacks || self.defending) && !self.shot_used && !self.shot_passed
                && let Some(slot) = state.unit_index(id)
            {
                let mover = &state.units[slot];
                if mover.is_alive()
                    && crate::abilities_layer::has_active_rule(state, mover, |card| {
                        matches!(card.interaction(), Some(
                            crate::generated_rule_permissions::Interaction::RangedDuringBasicMove { include_origin }
                        ) if include_origin || self.last_move.is_some())
                    })
                    && crate::combat::projectile::ranged_range(state, mover) > 0
                    && (self.last_move.is_some() || valid_path(state, mover, self.remaining))
                {
                    self.awaiting_shot = true;
                    return None;
                }
            }
            let Some(step) = self.remaining.steps().next() else { break };
            let Some(slot) = state.unit_index(id) else {
                return Some(false);
            };
            let unit = state.units[slot];
            let terrain = state.terrain_masks();
            let paid = (ordinary_callbacks || self.defending) && !self.forced
                && step_cost(state, &unit, step) != 0;
            if state.phase == Phase::Over
                || (paid && self.spent >= state.movement_range(&unit))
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
            if geometry::expands(&unit) && !self.choosing_origin && !(self.forced && self.last_move.is_some()) {
                let mut origins = step_origins(state, &unit, step, self.forced);
                let from = origins.next();
                let several = origins.next().is_some();
                drop(origins);
                if several {
                    let player = self.origin_chooser.unwrap_or(unit.controller);
                    let choice = crate::ecs::forms::Choice::StepOrigin { player, id, dest: step, forced: self.forced };
                    state.form_choice = Some(crate::ecs::access::AccessPrompt::new(state, choice));
                    self.choosing_origin = true;
                    crate::resolution::death::wait_for_arrival(state);
                    return None;
                }
                if let Some(from) = from {
                    geometry::anchor_on(&mut state.units[slot], from);
                }
            }
            self.choosing_origin = false;
            self.shot_passed = false;
            self.spent += u8::from(paid);
            self.remaining.advance();
            if self.remaining.is_empty() && let Some(next) = self.continuation.pop() {
                self.remaining = next;
            }
            let unit = state.units[slot];
            if let Some((mover, origin)) = &mut state.site_triggers.one_step_origin
                && *mover == id && self.last_move.is_none()
            {
                *origin = unit.sq;
            }
            self.extension_from = geometry::expands(&unit).then(|| at(&unit));
            detach_riders_at_border(state, &unit, step, terrain);
            let walls = CrossingWalls::capture(state, terrain.wrap);
            use crate::ecs::relocate::{Relocation, plan_unit_relocation};
            let kind = if self.forced { Relocation::Forced } else { Relocation::OwnStep };
            let dest = step.try_into().expect("valid step location");
            let moved = plan_unit_relocation(state, slot, dest, kind)
                .expect("legal step must preserve world invariants")
                .commit_with_moves();
            self.riders.clear();
            self.next_rider = 0;
            self.riders.extend(moved.iter().filter(|(before, _)| before.id != id)
                .map(|(before, to)| Step::new(before, *to)));
            // Only a committed departure leaves a token. A suspended
            // arrival resumes past this point, so it cannot leave two.
            if let WalkCaller::Effect { leave_artifact: Some(card) } = caller
                && !geometry::occupies(state, &state.units[slot], at(&unit))
            {
                crate::effects::conjure_artifact(state, card, unit.controller, unit.sq, unit.region, None);
            }
            if crate::catalog::forced_travel::burning(state, id) {
                // A Megamoeba still occupies the location it steps from, so it hasn't departed.
                let moved = state.units[slot];
                self.trail.extend(crate::ecs::geometry::locations(state, &unit)
                    .filter(|&left| !crate::ecs::geometry::occupies(state, &moved, left)));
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
            self.pending_entry = Some(Step::new(&unit, step));
            self.crossings = walls.single(state, slot);
        }
        if state.phase != Phase::Over
            && let Some((from, to)) = self.last_move.take()
        {
            crate::catalog::vaults::stopped::<TRACE>(state, id, from, to, trace);
            if (ordinary_callbacks || self.defending)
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
        for ride in self.riders.drain(..) {
            if state.phase != Phase::Over {
                crate::catalog::vaults::stopped::<TRACE>(state, ride.id, ride.from, ride.to, trace);
            }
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
            // Inside a settlement, even an immediate hit needs the parent
            // to resolve deaths before the next wall or the landing.
            if crate::resolution::death::executing_wave(state)
                || crate::resolution::death::wait_for_arrival(state)
            {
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

pub(crate) fn has_movement_rule(state: &GameState, unit: &Unit, rule: MovementRule) -> bool {
    crate::abilities_layer::has_active_rule(state, unit, |card| card.movement_rules().contains(&rule))
}

pub(crate) fn nearby_protection(state: &GameState, unit: &Unit, action: Displacement) -> bool {
    state.units.iter().any(|source| {
        source.controller == unit.controller
            && has_movement_rule(state, source, MovementRule::ProtectNearby(action))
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
            if rider.bearer() != Some(carrier.id) {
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
                    state.units[index].put_down();
                }
            } else {
                moving.push((rider, to));
            }
        }
    }
}

/// A push affects every selected unit and eligible passenger. Check its
/// source before asking for a portion and again when committing the group.
#[derive(Clone, Copy)]
pub(crate) enum PushSource {
    Site(PlayerId),
    Magic(PlayerId),
}

impl PushSource {
    fn can_move(self, state: &GameState, unit: &Unit) -> bool {
        let (actor, protected) = match self {
            Self::Site(actor) => (actor, state.unit_ignores_site_abilities(unit)),
            // Untargeted movement ignores restrictions on damage and targeting.
            Self::Magic(actor) => (actor, state.unit_protected_from_non_unit(unit)),
        };
        !protected && !protected_from_forced_move(state, actor, unit)
            && !crate::catalog::minion_flights::in_belly(state, unit)
    }
}

pub(crate) fn push_units(
    state: &mut GameState, source: PushSource, destinations: &PushDestinations,
    selected: u64,
) -> ForcedMoves {
    if selected == 0 {
        return ForcedMoves::new();
    }
    let terrain = state.terrain_masks();
    let mut eligible = 0u64;
    for (index, unit) in state.units.iter().enumerate() {
        let Some(to) = destinations[unit.sq as usize] else { continue };
        if !forced::step_from_anchor(state, unit, Loc { sq: to, region: unit.region }, terrain)
            || !source.can_move(state, unit)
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
    Departure(u8),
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
        use RelocationHook::{Ambush, Departure, Site};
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
        if crate::catalog::site_modifiers::gate_voidwalk_at(state, &before, to, false) {
            crate::catalog::special_actions::grant_voidwalk_until_exit(state, before.id);
        }
        if geometry::banish_void_entry(state, entrant.id, entered) {
            return hooks;
        }
        let lone_at = |sq| match grouped {
            Some(mask) => (mask & crate::grid::bit(sq) == 0).then_some(entrant.id),
            None => crate::catalog::site_triggers::lone_step_enemy(state, &entrant, sq),
        };
        if entrant.footprint.is_none() {
            if from.sq != to.sq {
                hooks.remaining.push(Departure(from.sq));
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
            if !current.iter().any(|at| at.sq == departed.sq) {
                hooks.remaining.push(Departure(departed.sq));
            }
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
                RelocationHook::Departure(sq) => {
                    crate::catalog::minion_restrictions::on_unit_departed_site::<TRACE, R>(
                        state, self.id, sq, registry, trace,
                    );
                    if state.death_flow.is_some() || crate::damage::scripted::wait_for_choice(state) {
                        return true;
                    }
                }
                RelocationHook::Site { sq, from, to, lone } => {
                    let Some(site) = state.sites[sq as usize].filter(|site| !site.is_rubble) else {
                        continue;
                    };
                    // Both a granted and a printed ability belong to the site.
                    // Capture either before a different source can act.
                    let visit = SiteVisit { id, from, to, final_step, lone, acting: Acting::Everyone };
                    if site.sq == to.sq && from.is_some_and(|at| at.sq != to.sq)
                        && pursuit::enter(state, site, visit, registry)
                    {
                        fire_printed_site_movement::<TRACE, R>(
                            state, site, visit.only(Acting::Watchers), registry, trace,
                        );
                        continue;
                    }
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
