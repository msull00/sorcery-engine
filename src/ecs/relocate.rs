//! Single-step relocation planning with a private overlay of the moving rows.

use crate::ecs::query::{InvariantError, View, validate_world};
use crate::ecs::world::{Location, OutOfBounds, Square, UnitId};
use crate::engine::FootprintRotation;
use crate::effects::{HookKind, TraceHit};
use crate::grid::{Border, CardinalDirection, Loc, Region, TerrainMasks, bit};
use crate::movement::{ForcedMoves, PushDestinations};
use crate::stackvec::StackVec;
use crate::state::{ARTIFACT_CAPACITY, AURA_CAPACITY, Artifact, Aura, GameState, UNIT_CAPACITY, Unit};
use super::attachment::SwapCarrier;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relocation {
    OwnStep,
    Forced,
}

#[derive(Debug, Eq, PartialEq)]
pub enum MoveFault {
    MissingUnit(UnitId),
    InvalidWorld(InvariantError),
    InvalidSelection(u64),
    MissingDestination(UnitId),
    InvalidDestination(OutOfBounds),
    IllegalFootprint(UnitId),
}

/// Move every portion of an unanimated aura by the same translation.
/// The destination used in a reply is the image of the original anchor.
pub(crate) struct AuraShift {
    pub(crate) dest: Loc,
    mask: u32,
    border: Option<Border>,
}

impl AuraShift {
    pub(crate) fn plan(
        aura: &Aura, terrain: TerrainMasks, translate: impl Fn(u8) -> Option<u8>,
    ) -> Option<Self> {
        if aura.animation.is_some() || aura.sq_mask == 0 {
            return None;
        }
        let mask = super::geometry::squares(aura.sq_mask)
            .try_fold(0, |mask, sq| Some(mask | bit(translate(sq)?)))?;
        let sq = translate(aura.border.map_or(aura.sq_mask.trailing_zeros() as u8, |b| b.square))?;
        let border = aura.border.map(|b| Border { square: sq, ..b });
        if border.is_some_and(|b| b.squares(terrain.wrap) != Some(mask)) {
            return None;
        }
        let region = if terrain.void & bit(sq) == 0 { Region::Surface } else { Region::Void };
        Some(Self { dest: Loc { sq, region }, mask, border })
    }

    pub(crate) fn steps(aura: &Aura, terrain: TerrainMasks) -> impl Iterator<Item = Self> + '_ {
        CardinalDirection::ALL.into_iter().filter_map(move |dir| {
            Self::plan(aura, terrain, |sq| dir.adjacent(sq, terrain.wrap))
        })
    }

    /// The caller refreshes ongoing effects once the whole event is committed.
    pub(crate) fn commit<const TRACE: bool>(
        self, state: &mut GameState, index: usize, trace: &mut Vec<TraceHit>,
    ) {
        let controller = state.unanimated_aura_controller(&state.auras[index]);
        let aura = &mut state.realm.auras[index];
        state.site_modifiers.record_aura_shift(aura, self.mask);
        if TRACE {
            trace.push(TraceHit {
                card: aura.card,
                controller,
                hook_kind: HookKind::AuraShift { from: aura.sq_mask, to: self.mask },
            });
        }
        aura.sq_mask = self.mask;
        aura.border = self.border;
    }
}

struct Rows {
    units: StackVec<Unit, UNIT_CAPACITY>,
    artifacts: StackVec<Artifact, ARTIFACT_CAPACITY>,
    auras: StackVec<crate::state::Aura, AURA_CAPACITY>,
}

impl Rows {
    fn replace(self, world: &mut GameState) -> Self {
        Self {
            units: std::mem::replace(&mut world.units, self.units),
            artifacts: std::mem::replace(&mut world.artifacts, self.artifacts),
            auras: std::mem::replace(&mut world.auras, self.auras),
        }
    }
}

/// Modifier queries read other world fields and the current positions of
/// movers. Keep using those queries during planning and restore the original
/// rows before returning, including when validation fails or unwinds.
struct Overlay<'a> {
    world: &'a mut GameState,
    original: Option<Rows>,
}

impl<'a> Overlay<'a> {
    fn new(world: &'a mut GameState) -> Self {
        #[cfg(feature = "copy-profile")]
        crate::state::COPY_DETAIL.with_borrow_mut(|p| {
            p.overlays += 1;
            p.overlay_rows += (world.units.len() + world.artifacts.len() + world.auras.len()) as u64;
        });
        let copy = Rows {
            units: world.units.clone(),
            artifacts: world.artifacts.clone(),
            auras: world.auras.clone(),
        };
        Self {
            original: Some(copy),
            world,
        }
    }

    // An immediate commit can leave the live rows in place. Deferred
    // MovePlans still need to take the staged rows and restore the parent.
    fn commit(mut self) {
        self.original.take();
    }

    // Site rows are outside this overlay. Publish their changes only once
    // all movers and attachment edges have passed validation.
    fn commit_moves(mut self, moved: &ForcedMoves) {
        self.original.take();
        settle_departures(self.world, moved);
        self.world.refresh_ongoing_effects();
    }

    fn staged(mut self) -> Rows {
        self.original
            .take()
            .expect("overlay still owns the original rows")
            .replace(self.world)
    }
}

impl Drop for Overlay<'_> {
    fn drop(&mut self) {
        if let Some(original) = self.original.take() {
            original.replace(self.world);
        }
    }
}

/// Shrink and place an Avatar atomically. Retained cargo keeps its physical
/// portion; cargo on removed portions is put down at its old location.
pub(crate) fn shrink_avatar(
    world: &mut GameState,
    index: usize,
    plan: super::geometry::AvatarShrink,
) {
    let overlay = Overlay::new(world);
    let state = &mut *overlay.world;
    let avatar = state.units[index];
    for artifact in &mut state.artifacts {
        if artifact.carried_by == Some(avatar.id) && plan.keep & crate::grid::bit(artifact.sq) == 0
        {
            artifact.carried_by = None;
        }
    }
    state.units[index] = super::geometry::at_anchor(&avatar, plan.from);
    state.units[index].footprint = plan.shape;
    detach_separated_units(state);
    let dest = Location::try_from(plan.dest).expect("offered shrink location");
    plan_unit_relocation(state, index, dest, Relocation::Forced)
        .expect("validated shrink relocation")
        .commit();
    debug_assert_eq!(validate_world(View::new(state)), Ok(()));
    overlay.commit();
    world.refresh_ongoing_effects();
}

/// Borrows the source world exclusively from planning through commit so the
/// plan cannot cross a branch or be applied after an intervening write.
pub struct MovePlan<'a> {
    world: &'a mut GameState,
    change: Change,
}

enum Change {
    Stationary,
    Unladen {
        index: usize,
        row: Unit,
    },
    Attached {
        destination: Location,
        moving: u64,
        detached: u64,
        artifacts: u16,
    },
    Overlay(Box<Rows>),
}

fn departure_mask(unit: &Unit) -> u32 {
    if unit.is_avatar || unit.region == Region::Void { 0 } else { super::geometry::occupied_squares(unit) }
}

fn settle_departures(state: &mut GameState, moved: &ForcedMoves) {
    // Minions that leave together leave in a fixed order, whatever their storage.
    let mut departures: smallvec::SmallVec<[_; 4]> = moved.iter().map(|(unit, _)| (unit.id, departure_mask(unit))).collect();
    departures.sort_unstable();
    for (id, old) in departures {
        crate::catalog::site_triggers::settle_departure(state, id, old);
    }
}

impl MovePlan<'_> {
    pub(crate) fn commit_with_moves(self) -> ForcedMoves {
        let mut moves = ForcedMoves::new();
        let prisoners = self.commit_recording(|before, to| moves.push((*before, to)));
        moves.extend_from_slice(&prisoners);
        moves
    }

    pub fn commit(self) {
        self.commit_recording(|_, _| {});
    }

    // Enumerate the changed slots once in board order. Only callers running
    // arrival hooks retain full snapshots beyond this commit. Returns the
    // prisoners that a moving Cage minion took along.
    fn commit_recording(self, mut record: impl FnMut(&Unit, Loc)) -> ForcedMoves {
        let mut departures = smallvec::SmallVec::<[(u16, Loc, u32); 3]>::new();
        let mut visit = |index: usize, to: Loc| {
            let before = &self.world.units[index];
            let from = Loc { sq: before.sq, region: before.region };
            if from != to {
                departures.push((before.id, from, departure_mask(before)));
                record(before, to);
            }
        };
        match &self.change {
            Change::Stationary => {}
            Change::Unladen { index, row } => {
                visit(*index, Loc { sq: row.sq, region: row.region });
            }
            Change::Attached { moving, destination, .. } => {
                let to = Loc { sq: destination.square.into(), region: destination.region };
                let mut slots = *moving;
                while slots != 0 {
                    visit(slots.trailing_zeros() as usize, to);
                    slots &= slots - 1;
                }
            }
            Change::Overlay(rows) => {
                for (index, after) in rows.units.iter().take(self.world.units.len()).enumerate() {
                    visit(index, Loc { sq: after.sq, region: after.region });
                }
            }
        }
        let world = self.world;
        let changed = !matches!(self.change, Change::Stationary);
        let staged = matches!(self.change, Change::Overlay(_));
        for &(id,_,_) in &departures { crate::resting::mark(world,id); }
        match self.change {
            Change::Stationary => {}
            Change::Unladen { index, row } => {
                world.units[index] = row;
            }
            Change::Attached {
                destination,
                moving,
                detached,
                artifacts,
            } => {
                let to = Loc { sq: destination.square.into(), region: destination.region };
                let bearer = |world: &GameState, slot: usize| {
                    let id = world.artifacts[slot].carried_by.expect("moving artifact has a carrier");
                    world.unit_index(id).expect("validated carrier")
                };
                let starts: smallvec::SmallVec<[(usize, Loc); 4]> = (0..world.artifacts.len())
                    .filter(|slot| artifacts & (1 << slot) != 0)
                    .map(|slot| (slot, super::geometry::pseudopod_start(world, &world.units[bearer(world, slot)], to)))
                    .collect();
                let mut changed = moving | detached;
                while changed != 0 {
                    let index = changed.trailing_zeros() as usize;
                    let bit = 1 << index;
                    changed &= !bit;
                    let row = &mut world.units[index];
                    if detached & bit != 0 {
                        row.put_down();
                    }
                    if moving & bit != 0 {
                        super::geometry::retain_location(row, Loc { sq: destination.square.into(), region: destination.region });
                        row.sq = destination.square.into();
                        row.region = destination.region;
                        row.burrowed_safely = false;
                    }
                }
                for (slot, start) in starts {
                    let carrier = world.units[bearer(world, slot)];
                    relocate_artifact(world, slot, start, &carrier);
                }
            }
            Change::Overlay(rows) => {
                world.units = rows.units;
                world.artifacts = rows.artifacts;
                world.auras = rows.auras;
            }
        }
        // An overlay has already moved the prisoners.
        let prisoners = if staged {
            ForcedMoves::new()
        } else {
            carry_prisoners(world, departures.iter().map(|&(id, from, _)| (id, from)))
        };
        for &(unit, _) in &prisoners {
            crate::resting::mark(world, unit.id);
            departures.push((unit.id, Loc { sq: unit.sq, region: unit.region }, departure_mask(&unit)));
        }
        departures.sort_by_key(|&(id, ..)| id);
        for &(id, _, old) in &departures {
            crate::catalog::site_triggers::settle_departure(world, id, old);
        }
        if changed {
            world.refresh_ongoing_effects();
            debug_assert_eq!(validate_world(View::new(world)), Ok(()));
        }
        for (uid, from, _) in departures {
            crate::catalog::minion_conditions::on_unit_moved(world, uid, from);
            crate::movement::following::avatar_arrived(world, uid);
        }
        prisoners
    }
}

/// Bring along the minions locked in each Cage that moved while an effect makes it a minion. `moved` holds IDs and
/// the locations they left. The caller settles the departures.
fn carry_prisoners(world: &mut GameState, moved: impl IntoIterator<Item = (u16, Loc)>) -> ForcedMoves {
    let mut carried = ForcedMoves::new();
    if world.animated_artifacts.is_empty() {
        return carried;
    }
    for (cage, from) in moved {
        let slots: smallvec::SmallVec<[usize; 4]> = crate::catalog::cage::prisoners_of_minion(world, cage).collect();
        let Some(at) = world.unit_index(cage).map(|slot| &world.units[slot]).filter(|_| !slots.is_empty()) else { continue };
        let to = Loc { sq: at.sq, region: at.region };
        let terrain = world.terrain_masks();
        let mut unit_dests = [None; UNIT_CAPACITY];
        let mut unit_rotations = [None; UNIT_CAPACITY];
        for slot in slots {
            unit_dests[slot] = prisoner_destination(world, &world.units[slot], from, to, terrain);
        }
        let artifact_dests = [None; 16];
        follow_teleports(world, &mut unit_dests, &mut unit_rotations, &artifact_dests, terrain, None);
        let before = world.units.clone();
        carried.extend_from_slice(&apply_teleport_rows(world, &before, &unit_dests, &unit_rotations, &artifact_dests));
        detach_separated_units(world);
        crate::catalog::cage::release_separated(world, Some(cage));
    }
    carried
}

/// Where a prisoner goes with its Cage. An oversized one stays behind if it doesn't fit.
fn prisoner_destination(world: &GameState, unit: &Unit, from: Loc, to: Loc, terrain: crate::grid::TerrainMasks) -> Option<Loc> {
    use super::geometry;
    if unit.footprint.is_none() {
        return Some(to);
    }
    let anchor = geometry::portion_location(geometry::translated_square(from.sq, to.sq, unit.sq), to, terrain);
    geometry::legal_placement(world, unit, anchor, terrain).then_some(anchor)
}

/// The caller supplies a live slot from the current world and checks
/// eligibility. An unattached mover publishes a single prepared row.
pub(crate) fn plan_unit_relocation(
    world: &mut GameState,
    index: usize,
    destination: Location,
    kind: Relocation,
) -> Result<MovePlan<'_>, MoveFault> {
    let mut row = world.units[index];
    let square = u8::from(destination.square);
    let region = destination.region;
    if !row.allows_region(region) || (row.sq, row.region) == (square, region) || row.cage_prison.is_some() {
        return Ok(MovePlan {
            world,
            change: Change::Stationary,
        });
    }
    let id = row.id;
    if row.carried_by.is_some() || world.has_cargo(id) {
        debug_assert_eq!(validate_world(View::new(world)), Ok(()));
        return plan_validated_move(world, index, destination, kind);
    }
    super::geometry::retain_location(&mut row, Loc { sq: square, region });
    row.sq = square;
    row.region = region;
    row.burrowed_safely = false;
    Ok(MovePlan {
        world,
        change: Change::Unladen { index, row },
    })
}

pub fn plan_move(
    world: &mut GameState,
    unit: UnitId,
    destination: Location,
    kind: Relocation,
) -> Result<MovePlan<'_>, MoveFault> {
    validate_world(View::new(world)).map_err(MoveFault::InvalidWorld)?;
    let index = world
        .unit_index(unit.into())
        .ok_or(MoveFault::MissingUnit(unit))?;
    let row = &world.units[index];
    if !row.allows_region(destination.region)
        || (row.footprint.is_some() && !super::geometry::legal_placement(
            world, row, Loc { sq: destination.square.into(), region: destination.region }, world.terrain_masks(),
        ))
    {
        return Err(MoveFault::IllegalFootprint(unit));
    }
    plan_validated_move(world, index, destination, kind)
}

/// Being carried is forced movement for the rider, even when the carrier
/// chose its own step. Check protection before changing anyone's location.
fn protected_riders(world: &GameState) -> u64 {
    let mut protected = 0;
    for (slot, rider) in world.units.iter().enumerate() {
        if let Some(parent) = rider.bearer().and_then(|id| world.unit_index(id))
            && crate::movement::protected_from_forced_move(world, world.units[parent].controller, rider)
        {
            protected |= 1 << slot;
        }
    }
    protected
}

fn plan_validated_move(
    world: &mut GameState,
    index: usize,
    destination: Location,
    kind: Relocation,
) -> Result<MovePlan<'_>, MoveFault> {
    let mover = world.units[index];
    let square = u8::from(destination.square);
    let region = destination.region;
    if (mover.sq, mover.region) == (square, region) || mover.cage_prison.is_some() {
        return Ok(MovePlan {
            world,
            change: Change::Stationary,
        });
    }

    // Even an ordinary one-square rider may be barred by a site, unit
    // or artifact that permits its carrier. Only equipment can follow
    // unconditionally.
    if world.riders_of(mover.id).next().is_none() {
        let moving = 1 << index;
        let artifacts = world
            .artifacts
            .iter()
            .enumerate()
            .fold(0, |slots, (slot, item)| {
                let moves = item
                    .carried_by
                    .and_then(|carrier| world.unit_index(carrier))
                    .is_some_and(|carrier| moving & (1 << carrier) != 0);
                slots | (u16::from(moves) << slot)
            });
        return Ok(MovePlan {
            world,
            change: Change::Attached {
                destination,
                moving,
                detached: moving,
                artifacts,
            },
        });
    }

    let protected = protected_riders(world);
    let overlay = Overlay::new(world);
    relocate_with_entry_checks(overlay.world, index, destination, kind, protected);
    validate_world(View::new(overlay.world)).map_err(MoveFault::InvalidWorld)?;
    let rows = overlay.staged();
    Ok(MovePlan {
        world,
        change: Change::Overlay(Box::new(rows)),
    })
}

// Rider power can depend on movers whose rows have already changed.
fn relocate_with_entry_checks(
    world: &mut GameState,
    index: usize,
    destination: Location,
    kind: Relocation,
    protected: u64,
) {
    use super::geometry;
    let target = Loc { sq: destination.square.into(), region: destination.region };
    let own_step = kind == Relocation::OwnStep;
    let unit = world.units[index];
    if (unit.sq, unit.region) == (target.sq, target.region) {
        return;
    }
    world.units[index].carried_by = None;
    let terrain = world.terrain_masks();
    let mut movers = StackVec::<(usize, Loc), UNIT_CAPACITY>::new();
    movers.push((index, target));
    let mut left = smallvec::SmallVec::<[(u16, Loc); 4]>::new();
    while let Some((index, to)) = movers.pop() {
        let original = world.units[index];
        left.push((original.id, Loc { sq: original.sq, region: original.region }));
        let start = geometry::pseudopod_start(world, &original, to);
        let mut grown = original;
        geometry::retain_location(&mut grown, to);
        world.units[index] = geometry::at_anchor(&grown, to);
        world.units[index].burrowed_safely = false;
        let carrier = world.units[index];
        // Collect direct slots before mutating each table. Only positions and
        // links change during this pass, so increasing slot order is stable.
        let mut equipment = world.equipment_slots(carrier.id)
            .fold(0u16, |mask, (slot, _)| mask | (1 << slot));
        while equipment != 0 {
            let slot = equipment.trailing_zeros() as usize;
            equipment &= equipment - 1;
            relocate_artifact(world, slot, start, &carrier);
        }
        let mut riders = world.rider_slots(carrier.id)
            .fold(0u64, |mask, (slot, _)| mask | (1 << slot));
        while riders != 0 {
            let rider_index = riders.trailing_zeros() as usize;
            riders &= riders - 1;
            let rider = world.units[rider_index];
            let dest = geometry::rider_destination(&rider, &original, to, terrain);
            let wide = rider.footprint.is_some() || carrier.footprint.is_some();
            let may_enter = if protected & (1 << rider_index) != 0 || !rider.allows_region(dest.region) {
                false
            } else if !own_step && original.region != to.region {
                dest.region == to.region
                    && geometry::legal_placement(world, &rider, dest, terrain)
                    && (!matches!(dest.region, crate::grid::Region::Underground | crate::grid::Region::Underwater)
                        || geometry::square_mask(rider.footprint, dest.sq) & !terrain.locations(dest.region) == 0)
            } else if !own_step && rider.region != dest.region {
                false
            } else if own_step && wide {
                geometry::may_force_to(world, &rider, dest, terrain)
            } else {
                geometry::legal_placement(world, &rider, dest, terrain)
            };
            if may_enter {
                movers.push((rider_index, dest));
            } else if !geometry::units_share_location(world, &rider, &carrier) {
                world.units[rider_index].put_down();
            }
        }
    }
    carry_prisoners(world, left);
    super::forms::sync_auras(world);
    world.refresh_ongoing_effects();
}

pub(crate) struct DisplacementPlan<'a> {
    world: &'a mut GameState,
    moving: u64,
    detached: u64,
    moved: ForcedMoves,
}

impl DisplacementPlan<'_> {
    pub(crate) fn commit(mut self) -> ForcedMoves {
        if self.moving != 0 {
            let mut detached = self.detached;
            while detached != 0 {
                let index = detached.trailing_zeros() as usize;
                detached &= detached - 1;
                self.world.units[index].put_down();
            }

            let mut moving = self.moving;
            for (_, to) in &self.moved {
                let index = moving.trailing_zeros() as usize;
                moving &= moving - 1;
                let row = &mut self.world.units[index];
                super::geometry::retain_location(row, *to);
                row.sq = to.sq;
                row.region = to.region;
                row.burrowed_safely = false;
            }

            for index in 0..self.world.artifacts.len() {
                if let Some((original, to)) = self
                    .moved
                    .iter()
                    .find(|(original, _)| self.world.artifacts[index].carried_by == Some(original.id))
                {
                    let carrier = super::geometry::at_anchor(original, *to);
                    relocate_artifact(self.world, index, Loc { sq: original.sq, region: original.region }, &carrier);
                }
            }
            let prisoners = carry_prisoners(self.world, self.moved.iter()
                .map(|(unit, _)| (unit.id, Loc { sq: unit.sq, region: unit.region })));
            self.moved.extend_from_slice(&prisoners);
            super::forms::sync_auras(self.world);
            settle_departures(self.world, &self.moved);
            debug_assert_eq!(validate_world(View::new(self.world)), Ok(()));
        }
        for (unit, _) in &self.moved {
            if unit.is_avatar {
                crate::movement::following::avatar_arrived(self.world, unit.id);
            }
        }
        // The first arrival can spend a site's ability or remove the site, so
        // the order must not depend on how units are stored.
        self.moved.sort_by_key(|(unit, _)| unit.id);
        self.moved
    }
}

fn relocate_artifact(world: &mut GameState, index: usize, start: Loc, carrier: &Unit) {
    let artifact = world.artifacts[index];
    let growing = matches!(carrier.footprint, Some(super::geometry::Footprint::Expanding { .. }));
    let (square, region) = if growing && (artifact.sq, artifact.region) == (start.sq, start.region) {
        (carrier.sq, carrier.region)
    } else if super::geometry::expands(carrier) {
        // A pseudopod carries what is where it starts. The rest of the body stays, with what it carries.
        return;
    } else {
        let square = super::geometry::translated_square(start.sq, carrier.sq, artifact.sq);
        let region = if growing {
            super::geometry::part_region(world, artifact.region, square)
        } else {
            super::geometry::cargo_region(world, carrier, square)
        };
        (square, region)
    };
    world.artifacts[index].sq = square;
    world.artifacts[index].region = region;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SwapMember {
    Unit(usize),
    Artifact(usize),
}

#[derive(Clone, Copy)]
pub(crate) struct SwapEnd {
    pub member: SwapMember,
    pub to: Loc,
    pub rotation: Option<FootprintRotation>,
}

/// Freeze both target locations and carrier slots before moving any rows.
pub(crate) fn swap_members(world: &mut GameState, ends: [SwapEnd; 2], facings: [Option<u8>; 2]) -> Option<ForcedMoves> {
    let terrain = world.terrain_masks();
    let mut unit_dests = [None; UNIT_CAPACITY];
    let mut unit_rotations = [None; UNIT_CAPACITY];
    let mut artifact_dests = [None; 16];
    let mut carriers = [SwapCarrier::None; 2];
    for (index, end) in ends.into_iter().enumerate() {
        match end.member {
            SwapMember::Unit(slot) => {
                unit_dests[slot] = Some(end.to);
                unit_rotations[slot] = end.rotation;
                carriers[1 - index] = SwapCarrier::for_unit(&world.units[slot]);
            }
            SwapMember::Artifact(slot) => {
                artifact_dests[slot] = Some(end.to);
                carriers[1 - index] = SwapCarrier::for_bearer(world.artifacts[slot].carried_by);
            }
        }
    }
    follow_teleports(world, &mut unit_dests, &mut unit_rotations, &artifact_dests, terrain, None);

    let overlay = Overlay::new(world);
    let state = &mut *overlay.world;
    let mut moved = apply_teleport_rows(
        state,
        &overlay.original.as_ref().expect("original swap rows").units,
        &unit_dests,
        &unit_rotations,
        &artifact_dests,
    );
    // Release the original slots together before installing either incoming
    // member so single-passenger carriers can transfer their slot atomically.
    for end in ends {
        if let SwapMember::Unit(index) = end.member {
            state.units[index].carried_by = None;
        }
    }
    for ((end, carrier), facing) in ends.into_iter().zip(carriers).zip(facings) {
        match end.member {
            SwapMember::Unit(index) => carrier.attach_unit(state, index),
            SwapMember::Artifact(index) => {
                if let Some(facing) = facing {
                    state.artifacts[index].facing = facing;
                }
                carrier.attach_artifact(state, index);
            }
        }
    }
    let prisoners = carry_prisoners(state, moved.iter()
        .map(|(unit, _)| (unit.id, Loc { sq: unit.sq, region: unit.region })).collect::<Vec<_>>());
    moved.extend_from_slice(&prisoners);
    detach_separated_units(state);
    crate::catalog::cage::release_separated(state, None);
    validate_world(View::new(state)).ok()?;
    overlay.commit_moves(&moved);
    Some(moved)
}

fn follow_teleports(
    world: &GameState,
    unit_dests: &mut [Option<Loc>; UNIT_CAPACITY],
    unit_rotations: &mut [Option<FootprintRotation>; UNIT_CAPACITY],
    artifact_dests: &[Option<Loc>; 16],
    terrain: crate::grid::TerrainMasks,
    previous_cage: Option<Artifact>,
) {
    use super::geometry;
    for _ in 0..world.units.len() {
        let mut changed = false;
        for (slot, unit) in world.units.iter().enumerate() {
            if unit_dests[slot].is_some() {
                continue;
            }
            let placement = if let Some(cage) = unit.cage().filter(|&id| world.unit_index(id).is_none()) {
                world
                    .artifacts
                    .iter()
                    .enumerate()
                    .find(|(_, artifact)| artifact.id == cage)
                    .and_then(|(carrier, artifact)| {
                        let to = artifact_dests[carrier]?;
                        let origin = previous_cage.as_ref().filter(|before| before.id == cage)
                            .unwrap_or(artifact);
                        prisoner_destination(world, unit, Loc { sq: origin.sq, region: origin.region }, to, terrain)
                    })
                    .map(|to| (to, None))
            } else {
                unit.bearer()
                    .and_then(|id| world.unit_index(id))
                    .and_then(|carrier| {
                        let original = &world.units[carrier];
                        let destination = unit_dests[carrier]?;
                        let rotation = unit_rotations[carrier];
                        let to = if let Some(turn) = rotation {
                            let to = geometry::rotated_rider_destination(
                                unit, original, destination, turn, terrain,
                            )?;
                            if !geometry::rotation_retains_regions(unit, to, turn, terrain) {
                                return None;
                            }
                            to
                        } else {
                            geometry::rider_destination(unit, original, destination, terrain)
                        };
                        geometry::legal_footprint_placement(world, unit, rotation, to, terrain)
                            .then_some((to, rotation))
                    })
            };
            if let Some((to, rotation)) = placement {
                unit_dests[slot] = Some(to);
                unit_rotations[slot] = rotation;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

pub(crate) fn detach_separated_units(state: &mut GameState) {
    for index in 0..state.units.len() {
        let unit = state.units[index];
        if let Some(parent) = unit.bearer().and_then(|id| state.unit_index(id))
            && !super::geometry::units_share_location(state, &unit, &state.units[parent])
        {
            state.units[index].put_down();
        }
    }
}

pub(crate) fn teleport_captives(
    world: &mut GameState,
    cage: u16,
    placements: &[crate::catalog::cage::CapturePlacement],
) -> Option<ForcedMoves> {
    if placements.is_empty() {
        return Some(ForcedMoves::new());
    }
    let mut unit_dests = [None; UNIT_CAPACITY];
    let mut unit_rotations = [None; UNIT_CAPACITY];
    let mut captives = 0u64;
    for placement in placements {
        let slot = world.unit_index(placement.unit_id)?;
        unit_dests[slot] = Some(placement.to);
        unit_rotations[slot] = placement.rotation;
        captives |= 1 << slot;
    }
    let artifact_dests = [None; 16];
    let terrain = world.terrain_masks();
    follow_teleports(world, &mut unit_dests, &mut unit_rotations, &artifact_dests, terrain, None);
    let overlay = Overlay::new(world);
    let state = &mut *overlay.world;
    let moved = apply_teleport_rows(
        state,
        &overlay.original.as_ref().expect("original capture rows").units,
        &unit_dests,
        &unit_rotations,
        &artifact_dests,
    );
    while captives != 0 {
        let slot = captives.trailing_zeros() as usize;
        captives &= captives - 1;
        SwapCarrier::Cage(cage).attach_unit(state, slot);
    }
    detach_separated_units(state);
    validate_world(View::new(state)).ok()?;
    overlay.commit_moves(&moved);
    Some(moved)
}

/// Apply an already checked oriented unit teleport in a private relocation overlay.
pub(crate) fn teleport_rotated_unit(
    world: &mut GameState,
    index: usize,
    dest: Loc,
    rotation: FootprintRotation,
) -> Option<ForcedMoves> {
    let mut unit_dests = [None; UNIT_CAPACITY];
    let mut unit_rotations = [None; UNIT_CAPACITY];
    unit_dests[index] = Some(dest);
    unit_rotations[index] = Some(rotation);
    let artifact_dests = [None; 16];
    follow_teleports(world, &mut unit_dests, &mut unit_rotations, &artifact_dests, world.terrain_masks(), None);

    let overlay = Overlay::new(world);
    let state = &mut *overlay.world;
    let mut moved = apply_teleport_rows(
        state,
        &overlay.original.as_ref().expect("original teleport rows").units,
        &unit_dests,
        &unit_rotations,
        &artifact_dests,
    );
    SwapCarrier::None.attach_unit(state, index);
    let prisoners = carry_prisoners(state, moved.iter()
        .map(|(unit, _)| (unit.id, Loc { sq: unit.sq, region: unit.region })).collect::<Vec<_>>());
    moved.extend_from_slice(&prisoners);
    detach_separated_units(state);
    validate_world(View::new(state)).ok()?;
    overlay.commit_moves(&moved);
    Some(moved)
}

fn apply_teleport_rows(
    state: &mut GameState,
    before: &[Unit],
    unit_dests: &[Option<Loc>; UNIT_CAPACITY],
    unit_rotations: &[Option<FootprintRotation>; UNIT_CAPACITY],
    artifact_dests: &[Option<Loc>; 16],
) -> ForcedMoves {
    let mut moved = ForcedMoves::new();
    for (index, row) in state.units.iter_mut().enumerate() {
        let rotation = unit_rotations[index];
        if let Some(to) = unit_dests[index]
            && ((row.sq, row.region) != (to.sq, to.region)
                || (rotation.is_some() && row.footprint.is_some()))
        {
            moved.push((*row, to));
            super::geometry::retain_location(row, to);
            row.sq = to.sq;
            row.region = to.region;
            row.burrowed_safely = false;
            if let Some(rotation) = rotation {
                row.footprint = row.footprint.map(|shape| shape.rotated(rotation));
            }
        }
    }
    for (index, destination) in artifact_dests[..state.artifacts.len()].iter().enumerate() {
        if let Some(to) = destination {
            state.artifacts[index].sq = to.sq;
            state.artifacts[index].region = to.region;
        } else if let Some(carrier) = state.artifacts[index]
            .carried_by
            .and_then(|id| state.unit_index(id))
            && unit_dests[carrier].is_some()
        {
            let before = before[carrier];
            let after = state.units[carrier];
            if let Some(rotation) = unit_rotations[carrier] {
                let square = super::geometry::rotated_part(&before, after.sq, state.artifacts[index].sq, rotation);
                let region = if matches!(after.footprint, Some(super::geometry::Footprint::Expanding { .. })) && square != after.sq {
                    super::geometry::part_region(state, state.artifacts[index].region, square)
                } else {
                    super::geometry::cargo_region(state, &after, square)
                };
                state.artifacts[index].sq = square;
                state.artifacts[index].region = region;
            } else {
                relocate_artifact(state, index, Loc { sq: before.sq, region: before.region }, &after);
            }
        }
    }
    for aura in &mut state.realm.auras {
        if aura.animation.is_some()
            && let Some(border) = &mut aura.border
            && let Some(slot) = state.realm.units.iter().position(|unit| unit.id == aura.id)
            && let Some(rotation) = unit_rotations[slot]
        {
            border.direction = rotation.direction(border.direction);
        }
    }
    super::forms::sync_auras(state);
    for (unit, _) in &moved {
        if unit.is_avatar {
            crate::movement::following::avatar_arrived(state, unit.id);
        }
    }
    moved
}

/// A teleport targeting the artifact itself leaves its bearer at the origin.
pub(crate) fn teleport_artifact(
    world: &mut GameState,
    id: u16,
    dest: Loc,
    facing: Option<u8>,
) -> Option<(Artifact, ForcedMoves)> {
    let row = world.artifacts.iter_mut().find(|row| row.id == id)?;
    let before = *row;
    row.carried_by = None;
    row.sq = dest.sq;
    row.region = dest.region;
    if let Some(facing) = facing {
        row.facing = facing;
    }
    let mut prisoners = ForcedMoves::new();
    relocate_cage_prisoners(world, &before, dest, &mut prisoners);
    world.refresh_ongoing_effects();
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    Some((before, prisoners))
}

/// Put an artifact at `to` with a new bearer, or none. A Cage of Sidrak takes its prisoners along.
pub(crate) fn place_artifact(world: &mut GameState, slot: usize, to: Loc, bearer: Option<u16>) {
    let before = world.artifacts[slot];
    let artifact = &mut world.artifacts[slot];
    artifact.carried_by = bearer;
    (artifact.sq, artifact.region) = (to.sq, to.region);
    relocate_cage_prisoners(world, &before, to, &mut ForcedMoves::new());
}

/// Transport the prisoners together when the Cage itself has moved.
pub(crate) fn relocate_cage_prisoners(
    world: &mut GameState,
    cage: &Artifact,
    to: Loc,
    moved: &mut ForcedMoves,
) {
    if !matches!(cage.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::CageMinions{..})) || (cage.sq, cage.region) == (to.sq, to.region) {
        return;
    }
    let Some(slot) = world.artifacts.iter().position(|artifact| artifact.id == cage.id) else {
        return;
    };
    let mut artifact_dests = [None; 16];
    artifact_dests[slot] = Some(to);
    let mut unit_dests = [None; UNIT_CAPACITY];
    let mut unit_rotations = [None; UNIT_CAPACITY];
    follow_teleports(world, &mut unit_dests, &mut unit_rotations, &artifact_dests, world.terrain_masks(), Some(*cage));
    if unit_dests.iter().any(Option::is_some) {
        let before = world.units.clone();
        let moved_units = apply_teleport_rows(world, &before, &unit_dests, &unit_rotations, &artifact_dests);
        detach_separated_units(world);
        settle_departures(world, &moved_units);
        for &shift in &moved_units {
            moved.push(shift);
        }
    }
    crate::catalog::cage::release_separated(world, Some(cage.id));
}
/// Stage one simultaneous displacement. Selection and terrain eligibility
/// belong to the rule. Freeze movement membership and destinations before
/// writing any rows. The caller settles location effects after the commit.
pub(crate) fn plan_displacement<'a>(
    world: &'a mut GameState,
    destinations: &PushDestinations,
    selected: u64,
    eligible: u64,
) -> Result<DisplacementPlan<'a>, MoveFault> {
    plan_displacement_with(world, selected, eligible, |_, unit| {
        let id = UnitId::try_from(unit.id).expect("validated unit ID");
        let sq: Square = destinations[usize::from(unit.sq)]
            .ok_or(MoveFault::MissingDestination(id))?
            .try_into()
            .map_err(MoveFault::InvalidDestination)?;
        Ok(Loc { sq: sq.into(), region: unit.region })
    })
}

/// Plan displacements declared per occurrence, where co-located units can
/// have different destinations and unselected riders follow their own bearer.
pub(crate) fn plan_unit_displacements<'a>(
    world: &'a mut GameState,
    destinations: &[Option<Loc>; UNIT_CAPACITY],
    eligible: u64,
) -> Result<DisplacementPlan<'a>, MoveFault> {
    let selected = destinations.iter().enumerate().fold(0, |mask, (index, dest)| {
        mask | (u64::from(dest.is_some()) << index)
    });
    plan_displacement_with(world, selected, eligible, |index, unit| {
        let to = destinations[index].ok_or_else(|| {
            MoveFault::MissingDestination(UnitId::try_from(unit.id).expect("validated unit ID"))
        })?;
        Location::try_from(to).map_err(MoveFault::InvalidDestination)?;
        Ok(to)
    })
}

fn plan_displacement_with(
    world: &mut GameState,
    selected: u64,
    eligible: u64,
    destination: impl Fn(usize, &Unit) -> Result<Loc, MoveFault>,
) -> Result<DisplacementPlan<'_>, MoveFault> {
    let live = (1u64 << world.units.len()) - 1;
    let unknown = (selected | eligible) & !live;
    if unknown != 0 {
        return Err(MoveFault::InvalidSelection(unknown));
    }
    // Prisoners leave with their Cage, never on their own.
    let selected = world.units.iter().enumerate().fold(selected & eligible, |mask, (index, unit)| {
        if unit.cage_prison.is_some() { mask & !(1 << index) } else { mask }
    });
    let mut moved = ForcedMoves::new();
    if selected == 0 {
        return Ok(DisplacementPlan {
            world,
            moving: 0,
            detached: 0,
            moved,
        });
    }

    validate_world(View::new(world)).map_err(MoveFault::InvalidWorld)?;
    // Selected units move under the original effect's own permissions.
    // Only unselected riders follow as a consequence of being carried.
    let followers = eligible & !protected_riders(world);
    let mut moving = world.realm.with_riders(selected, selected | followers);
    let terrain = world.terrain_masks();
    let mut actual = [None; UNIT_CAPACITY];
    for (index, unit) in world.units.iter().enumerate() {
        if selected & (1 << index) != 0 {
            let to = destination(index, unit)?;
            if !unit.allows_region(to.region) {
                return Err(MoveFault::IllegalFootprint(UnitId::try_from(unit.id).expect("validated unit ID")));
            }
            actual[index] = Some(to);
        }
    }
    if moving != selected {
        let mut transported = selected;
        loop {
            let before = transported;
            for (index, unit) in world.units.iter().enumerate() {
                if moving & !transported & (1 << index) == 0 {
                    continue;
                }
                if let Some(parent) = unit.bearer().and_then(|id| world.unit_index(id))
                    && let Some(to) = actual[parent]
                {
                    let dest = super::geometry::rider_destination(unit, &world.units[parent], to, terrain);
                    if super::geometry::may_force_to(world, unit, dest, terrain) {
                        actual[index] = Some(dest);
                        transported |= 1 << index;
                    }
                }
            }
            if before == transported {
                break;
            }
        }
        moving = transported;
    }
    let mut detached = 0;
    for (index, &original) in world.units.iter().enumerate() {
        let parent = original.bearer().and_then(|id| world.unit_index(id));
        if let Some(parent) = parent {
            let place = |slot: usize| actual[slot].map_or(world.units[slot], |to| {
                super::geometry::at_anchor(&world.units[slot], to)
            });
            if !super::geometry::units_share_location(world, &place(index), &place(parent)) {
                detached |= 1 << index;
            }
        }
        if let Some(to) = actual[index] {
            moved.push((original, to));
        }
    }
    Ok(DisplacementPlan {
        world,
        moving,
        detached,
        moved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{CardId, card_by_name};
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, create_game_with_first};
    use crate::grid::Region;
    use crate::state::Site;

    fn card(name: &str) -> CardId {
        card_by_name(name).unwrap()
    }

    fn fixture() -> (GameState, UnitId, UnitId, UnitId) {
        let deck = || DeckSpec {
            avatar: card("Sorcerer"),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game_with_first([deck(), deck()], 42, 0);
        state.sites[3] = Some(Site::played(card("Valley"), 0, 3));
        state.sites[4] = Some(Site::played(card("Valley"), 0, 4));
        let carrier =
            summon_token_at(&mut state, "Beast of Burden", 0, 3, Region::Surface).unwrap();
        let child = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
        let grandchild =
            summon_token_at(&mut state, "Field Laborers", 0, 3, Region::Surface).unwrap();
        for (rider, carrier) in [(child, carrier), (grandchild, child)] {
            let index = state.unit_index(rider).unwrap();
            state.units[index].carried_by = Some(carrier);
        }
        let id = state.alloc_id();
        state.artifacts.push(Artifact {
            id,
            card: card("Bull Whip"),
            owner: 0,
            controller: 0,
            sq: 3,
            region: Region::Surface,
            carried_by: Some(carrier),
            tapped: false,
            facing: 0,
        });
        (
            state,
            UnitId::try_from(carrier).unwrap(),
            UnitId::try_from(child).unwrap(),
            UnitId::try_from(grandchild).unwrap(),
        )
    }

    fn at(square: u8, region: Region) -> Location {
        Location {
            square: square.try_into().unwrap(),
            region,
        }
    }

    #[test]
    #[ignore = "release measurement, run with --ignored --nocapture"]
    fn movement_profile() {
        use std::{hint::black_box, mem::size_of, time::Instant};
        eprintln!("unit={} batch={} continuation={}", size_of::<Unit>(), size_of::<ForcedMoves>(),
            size_of::<crate::movement::spell::AfterFire>());
        for count in [5, 16, 40] {
            let (mut state, carrier, _, _) = fixture();
            while state.units.len() < count {
                summon_token_at(&mut state, "Field Laborers", 0, 3, Region::Surface).unwrap();
            }
            for cargo in [false, true] {
                let mut board = state.clone();
                if !cargo {
                    board.artifacts.clear();
                    for row in &mut board.units { row.carried_by = None; }
                }
                let mut samples = Vec::new();
                for _ in 0..101 {
                    let start = Instant::now();
                    for i in 0..100 {
                        let dest = at(4 - i % 2, Region::Surface);
                        let moves = plan_move(&mut board, carrier, dest, Relocation::Forced)
                            .unwrap().commit_with_moves();
                        assert_eq!(black_box(&moves).len(), if cargo { 3 } else { 1 });
                    }
                    samples.push(start.elapsed().as_nanos() / 100);
                }
                samples.sort_unstable();
                eprintln!("units={count} cargo={cargo} ns/move p50={} p95={}", samples[50], samples[95]);
            }
        }
    }

    #[test]
    fn stationary_ordinary_and_forced_moves_match_ordered_traversal() {
        let (state, carrier, child, grandchild) = fixture();
        for (destination, kind) in [
            (at(3, Region::Surface), Relocation::OwnStep),
            (at(4, Region::Surface), Relocation::OwnStep),
            (at(4, Region::Underground), Relocation::Forced),
        ] {
            let mut legacy = state.clone();
            let index = legacy.unit_index(carrier.into()).unwrap();
            let protected = protected_riders(&legacy);
            relocate_with_entry_checks(&mut legacy, index, destination, kind, protected);
            let mut ecs = state.clone();
            plan_move(&mut ecs, carrier, destination, kind)
                .unwrap()
                .commit();
            assert_eq!(format!("{ecs:?}"), format!("{legacy:?}"));
            if kind == Relocation::Forced {
                let view = View::new(&ecs);
                assert_eq!(view.unit(child).unwrap().carried_by, Some(carrier.into()));
                assert_eq!(view.unit(child).unwrap().region, Region::Underground);
                assert_eq!(
                    view.unit(grandchild).unwrap().carried_by,
                    Some(child.into())
                );
                assert_eq!(ecs.artifacts[0].region, Region::Underground);
            }
        }
    }

    #[test]
    fn entry_ban_detaches_the_blocked_subtree() {
        let (mut state, carrier, child, grandchild) = fixture();
        state.sites[4] = Some(Site::played(card("Gnome Hollows"), 0, 4));
        plan_move(
            &mut state,
            carrier,
            at(4, Region::Surface),
            Relocation::OwnStep,
        )
        .unwrap()
        .commit();
        let view = View::new(&state);
        assert_eq!(view.unit(carrier).unwrap().sq, 4);
        let child_row = view.unit(child).unwrap();
        assert_eq!((child_row.sq, child_row.carried_by), (3, None));
        let grandchild = view.unit(grandchild).unwrap();
        assert_eq!(
            (grandchild.sq, grandchild.carried_by),
            (3, Some(child.into()))
        );
    }

    #[test]
    fn dropped_or_invalid_plans_preserve_the_world() {
        let (mut state, carrier, child, _) = fixture();
        let before = format!("{state:?}");
        let _ = plan_move(
            &mut state,
            carrier,
            at(4, Region::Surface),
            Relocation::OwnStep,
        )
        .unwrap();
        assert_eq!(format!("{state:?}"), before);

        let index = state.unit_index(carrier.into()).unwrap();
        state.units[index].carried_by = Some(child.into());
        let before = format!("{state:?}");
        assert!(matches!(
            plan_move(
                &mut state,
                carrier,
                at(4, Region::Surface),
                Relocation::OwnStep
            ),
            Err(MoveFault::InvalidWorld(InvariantError::AttachmentCycle(_)))
        ));
        assert_eq!(format!("{state:?}"), before);
    }

    #[test]
    fn departure_expires_holds_only_on_commit_for_carriers_and_riders() {
        for kind in 0..3 {
            let (mut state, carrier, child, grandchild) = fixture();
            state.sites[3] = Some(Site::played(card("Permafrost"), 0, 3));
            let movers = [carrier, child, grandchild].map(|id| state.unit_index(id.into()).unwrap());
            for i in movers {
                state.units[i].fall_asleep();
                state.units[i].disabled = true;
            }
            let destination = at(4, Region::Surface);
            let _ = plan_move(&mut state, carrier, destination, Relocation::Forced).unwrap();
            assert!(movers.iter().all(|&i| state.units[i].is_asleep()));
            match kind {
                0 => plan_move(&mut state, carrier, destination, Relocation::Forced).unwrap().commit(),
                1 => {
                    let mut destinations = PushDestinations::default();
                    destinations[3] = Some(4);
                    let eligible = movers.into_iter().fold(0u64, |mask, slot| mask | (1 << slot));
                    plan_displacement(&mut state, &destinations, 1 << movers[0], eligible).unwrap().commit();
                }
                _ => {
                    let mut dests = [None; UNIT_CAPACITY];
                    for i in movers { dests[i] = Some(Loc { sq: 4, region: Region::Surface }); }
                    let before = state.units.clone();
                    let overlay = Overlay::new(&mut state);
                    let moved = apply_teleport_rows(overlay.world, &before, &dests, &[None; UNIT_CAPACITY], &[None; 16]);
                    assert!(overlay.world.units[movers[0]].is_asleep());
                    overlay.commit_moves(&moved);
                }
            }
            for i in movers {
                assert_eq!(state.units[i].sq, 4);
                assert!(!state.units[i].is_asleep() && !state.units[i].disabled, "path {kind} slot {i}");
            }
        }
    }

    #[test]
    fn cargo_move_refreshes_location_disables_only_on_commit() {
        let (mut state, carrier, child, grandchild) = fixture();
        summon_token_at(&mut state, "Root Spider", 1, 4, Region::Underground).unwrap();
        let movers = [carrier, child, grandchild].map(|id| state.unit_index(id.into()).unwrap());
        for index in movers {
            state.units[index].ward = true;
        }
        let destination = at(4, Region::Surface);
        let _ = plan_move(&mut state, carrier, destination, Relocation::OwnStep).unwrap();
        assert!(movers.iter().all(|&index| state.units[index].ward));

        let mut legacy = state.clone();
        let protected = protected_riders(&legacy);
        relocate_with_entry_checks(&mut legacy, movers[0], destination, Relocation::OwnStep, protected);
        plan_move(&mut state, carrier, destination, Relocation::OwnStep)
            .unwrap()
            .commit();
        assert_eq!(format!("{state:?}"), format!("{legacy:?}"));
        assert!(movers.iter().all(|&index| {
            let row = state.units[index];
            row.sq == 4 && row.location_disabled && !row.ward
        }));
    }

    #[test]
    fn displacement_preserves_ordered_moves_and_attachment_edges_for_every_cargo_selection() {
        let (state, carrier, child, grandchild) = fixture();
        let slots = [carrier, child, grandchild].map(|id| state.unit_index(id.into()).unwrap());
        let masks = slots.map(|slot| 1 << slot);
        let map_selection = |selection: u64| {
            masks.iter().enumerate().fold(0, |bits, (index, &mask)| {
                bits | (mask * ((selection >> index) & 1))
            })
        };
        let mut destinations = PushDestinations::default();
        destinations[3] = Some(4);
        for selected in (0..8).map(map_selection) {
            for eligible in (0..8).map(map_selection) {
                let mut expected = state.clone();
                let mut entries = ForcedMoves::new();
                let mut parent_moved = false;
                for (depth, slot) in slots.into_iter().enumerate() {
                    let mask = masks[depth];
                    let moves = eligible & mask != 0 && (selected & mask != 0 || parent_moved);
                    if moves {
                        let original = expected.units[slot];
                        entries.push((
                            original,
                            Loc {
                                sq: 4,
                                region: original.region,
                            },
                        ));
                        expected.units[slot].sq = 4;
                        if depth == 0 {
                            expected.artifacts[0].sq = 4;
                        }
                    }
                    if depth > 0 && moves != parent_moved {
                        expected.units[slot].carried_by = None;
                    }
                    parent_moved = moves;
                }

                let mut checked = state.clone();
                let actual = plan_displacement(&mut checked, &destinations, selected, eligible)
                    .unwrap()
                    .commit();
                assert_eq!(format!("{actual:?}"), format!("{entries:?}"));
                assert_eq!(format!("{checked:?}"), format!("{expected:?}"));
            }
        }
    }

    #[test]
    fn displacement_uses_original_squares_when_destinations_swap() {
        let (mut state, carrier, rider, grandchild) = fixture();
        let other = summon_token_at(&mut state, "Field Laborers", 0, 4, Region::Surface).unwrap();
        let [root, child, nested, other] = [carrier.into(), rider.into(), grandchild.into(), other]
            .map(|id| state.unit_index(id).unwrap());
        let selected = (1 << root) | (1 << other);
        let eligible = selected | (1 << child);
        let mut destinations = PushDestinations::default();
        destinations[3] = Some(4);
        destinations[4] = Some(3);

        let moved = plan_displacement(&mut state, &destinations, selected, eligible)
            .unwrap()
            .commit();

        let steps: Vec<_> = moved
            .iter()
            .map(|(unit, to)| (unit.id, unit.sq, to.sq))
            .collect();
        assert_eq!(
            steps,
            [
                (carrier.into(), 3, 4),
                (rider.into(), 3, 4),
                (state.units[other].id, 4, 3)
            ]
        );
        assert_eq!(state.units[child].carried_by, Some(carrier.into()));
        assert_eq!(
            (state.units[nested].sq, state.units[nested].carried_by),
            (3, None)
        );
        assert_eq!(state.artifacts[0].sq, 4);
    }

    #[test]
    fn invalid_displacement_leaves_earlier_rows_unchanged() {
        let (mut state, carrier, _, _) = fixture();
        let second = summon_token_at(&mut state, "Field Laborers", 0, 4, Region::Surface).unwrap();
        let id = UnitId::try_from(second).unwrap();
        let selected = (1 << state.unit_index(carrier.into()).unwrap())
            | (1 << state.unit_index(second).unwrap());
        let before = format!("{state:?}");
        let mut destinations = PushDestinations::default();
        destinations[3] = Some(4);
        assert!(matches!(
            plan_displacement(&mut state, &destinations, selected, selected),
            Err(MoveFault::MissingDestination(unit)) if unit == id
        ));
        assert_eq!(format!("{state:?}"), before);
        destinations[4] = Some(u8::MAX);
        assert!(matches!(
            plan_displacement(&mut state, &destinations, selected, selected),
            Err(MoveFault::InvalidDestination(_))
        ));
        assert_eq!(format!("{state:?}"), before);
    }
}
