//! Checked ECS lifecycle transactions. Rule systems admit spawn destinations
//! and choose the destination of extracted cards.

use crate::cards::{CardId, CardType};
use crate::ecs::query::{InvariantError, View, validate_world};
use crate::ecs::world::{ArtifactId, AuraId, CatalogId, Mask, Player, Square, UnitId};
use crate::grid::{Loc, bit};
use crate::stackvec::StackVec;
use crate::state::{Artifact, Aura, GameState, Phase, UNIT_CAPACITY, Unit};
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum NewEntity {
    Unit(Unit),
    Artifact(Artifact),
    Aura(Aura),
}

impl NewEntity {
    pub(crate) fn card(self) -> CardId {
        match self {
            Self::Unit(row) => row.card,
            Self::Artifact(row) => row.card,
            Self::Aura(row) => row.card,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Spawned {
    Unit(UnitId),
    Artifact(ArtifactId),
    Aura(AuraId),
}

#[derive(Debug, Eq, PartialEq)]
pub enum SpawnFault {
    InvalidWorld(InvariantError),
    IdExhausted,
    CounterBehindLiveId { next: u16, live: u16 },
    Capacity,
    InvalidKind(CardId),
}

fn reserve_ids(world: &GameState, count: usize) -> Result<(usize, usize), SpawnFault> {
    let next = world.next_id;
    let end = usize::from(next)
        .checked_add(count)
        .ok_or(SpawnFault::IdExhausted)?;
    let exhausted = usize::from(u16::MAX) + 1;
    if next == 0 || end > exhausted {
        return Err(SpawnFault::IdExhausted);
    }
    let live_ids = world
        .units
        .iter()
        .map(|row| row.id)
        .chain(world.artifacts.iter().map(|row| row.id))
        .chain(world.auras.iter().map(|row| row.id));
    if let Some(live) = live_ids.filter(|&live| live >= next).max() {
        return Err(SpawnFault::CounterBehindLiveId { next, live });
    }

    Ok((usize::from(next), end))
}

fn validate_kind(entry: NewEntity) -> Result<usize, SpawnFault> {
    let card = entry.card();
    CatalogId::try_from(card).map_err(|error| SpawnFault::InvalidWorld(error.into()))?;
    match entry {
        NewEntity::Unit(row) if !row.is_avatar && (card.def().cast_type() == CardType::Minion
            || card.animates_as_flying_automaton()
            || (row.is_animist_spirit() && card.def().card_type == CardType::Magic)
            || card.site_transform().is_some()) => Ok(0),
        NewEntity::Artifact(_) if card.def().card_type == CardType::Artifact => Ok(1),
        NewEntity::Aura(_) if card.def().card_type == CardType::Aura => Ok(2),
        _ => Err(SpawnFault::InvalidKind(card)),
    }
}

fn append(world: &mut GameState, entry: NewEntity, id: u16) -> Spawned {
    match entry {
        NewEntity::Unit(mut row) => {
            row.id = id;
            world.units.push(row);
            crate::resting::mark(world,id);
            crate::catalog::equipment_rules::on_unit_summoned(world, id);
            crate::catalog::site_entry::on_unit_appended(world, id);
            Spawned::Unit(id.try_into().expect("reserved unit ID"))
        }
        NewEntity::Artifact(mut row) => {
            row.id = id;
            world.artifacts.push(row);
            world.realm.artifact_entry_turns.push((id, world.turn));
            crate::catalog::doomsday::enter(world, row);
            Spawned::Artifact(id.try_into().expect("reserved artifact ID"))
        }
        NewEntity::Aura(mut row) => {
            row.id = id;
            world.auras.push(row);
            Spawned::Aura(id.try_into().expect("reserved aura ID"))
        }
    }
}

fn capacities(world: &GameState) -> [usize; 3] {
    [
        world.units.remaining_capacity(),
        world.remaining_artifact_slots(),
        world.auras.remaining_capacity(),
    ]
}

/// A complete row and its reserved occurrence ID. The caller must commit
/// before another effect inserts an entity.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SpawnPlan {
    entry: NewEntity,
    id: u16,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    copied_token: bool,
}

impl SpawnPlan {
    pub(crate) fn prepare(world: &GameState, entry: NewEntity) -> Result<Self, SpawnFault> {
        Self::prepare_kind(world, entry, validate_kind(entry)?)
    }

    fn prepare_kind(world: &GameState, entry: NewEntity, kind: usize) -> Result<Self, SpawnFault> {
        if capacities(world)[kind] == 0 {
            return Err(SpawnFault::Capacity);
        }
        let (id, _) = reserve_ids(world, 1)?;
        let id = id as u16;
        validate_components(View::new(world), entry, id, |parent| View::new(world).unit(parent).copied())?;
        Ok(Self { entry, id, copied_token: false })
    }

    pub(crate) fn entry(&self) -> NewEntity {
        self.entry
    }

    /// A blocked attachment leaves the artifact at its prepared location.
    pub(crate) fn without_bearer(mut self) -> Self {
        let NewEntity::Artifact(artifact) = &mut self.entry else {
            unreachable!("only artifacts have bearers");
        };
        artifact.carried_by = None;
        self
    }

    pub(crate) fn as_copied_token(mut self) -> Self {
        self.copied_token = true;
        self
    }

    pub(crate) fn is_copied_token(self) -> bool {
        self.copied_token
    }

    pub(crate) fn commit(self, world: &mut GameState) -> Spawned {
        assert_eq!(world.next_id, self.id, "stale entity creation plan");
        let spawned = append(world, self.entry, self.id);
        if self.copied_token {
            match spawned {
                Spawned::Artifact(_) => world.artifact_copies.push(self.id),
                Spawned::Unit(_) | Spawned::Aura(_) => world.copied_tokens.push(self.id),
            }
        }
        world.next_id = self.id.wrapping_add(1);
        spawned
    }
}

fn validate_components(
    view: View<'_>,
    entry: NewEntity,
    id: u16,
    unit: impl Fn(UnitId) -> Option<Unit>,
) -> Result<(), SpawnFault> {
    let validate_position = |sq, region, parent| -> Result<(), InvariantError> {
        Square::try_from(sq)?;
        if let Some(parent) = parent {
            let row = unit(UnitId::try_from(parent)?).ok_or(
                InvariantError::MissingCarrier {
                    entity: id,
                    carrier: parent,
                },
            )?;
            let shares_location = match entry {
                NewEntity::Artifact(_) => view.holds_artifact(&row, (sq, region)),
                NewEntity::Unit(child) => view.units_share_location(&child, &row),
                NewEntity::Aura(_) => unreachable!("auras have no carrier"),
            };
            if !shares_location {
                return Err(InvariantError::CarrierLocation {
                    entity: id,
                    carrier: parent,
                });
            }
        }
        Ok(())
    };
    let validate_player = |player: u8| {
        Player::try_from(player).map_err(|error| SpawnFault::InvalidWorld(error.into()))
    };
    match entry {
        NewEntity::Unit(row) => {
            validate_player(row.owner)?;
            validate_player(row.controller)?;
            CatalogId::try_from(row.physical_card())
                .map_err(|error| SpawnFault::InvalidWorld(error.into()))?;
            validate_position(row.sq, row.region, row.carried_by)
                .map_err(SpawnFault::InvalidWorld)?;
        }
        NewEntity::Artifact(row) => {
            validate_player(row.owner)?;
            validate_player(row.controller)?;
            validate_position(row.sq, row.region, row.carried_by)
                .map_err(SpawnFault::InvalidWorld)?;
        }
        NewEntity::Aura(row) => {
            validate_player(row.owner)?;
            validate_player(row.controller)?;
            Mask::try_from(row.sq_mask).map_err(|error| SpawnFault::InvalidWorld(error.into()))?;
        }
    }
    Ok(())
}

/// Reserve and publish one complete row without cloning the world or allocating
/// an output list. The caller owns entry effects and location refresh timing.
pub(crate) fn spawn_one(world: &mut GameState, entry: NewEntity) -> Result<Spawned, SpawnFault> {
    let plan = SpawnPlan::prepare(world, entry)?;
    Ok(plan.commit(world))
}

/// Setup has no complete avatar graph until both rows and seat bindings exist.
pub(crate) fn spawn_opening_avatar(world: &mut GameState, row: Unit) -> Result<(), SpawnFault> {
    CatalogId::try_from(row.card).map_err(|error| SpawnFault::InvalidWorld(error.into()))?;
    let owner = usize::from(u8::from(Player::try_from(row.owner)
        .map_err(|error| SpawnFault::InvalidWorld(error.into()))?));
    if row.card.def().card_type != CardType::Avatar || !row.is_avatar || row.owner != row.controller
        || row.carried_by.is_some() || world.phase != Phase::Mulligan
        || world.players[owner].avatar_unit_id != 0
    {
        return Err(SpawnFault::InvalidKind(row.card));
    }
    let plan = SpawnPlan::prepare_kind(world, NewEntity::Unit(row), 0)?;
    let Spawned::Unit(id) = plan.commit(world) else { unreachable!("avatar row is a unit") };
    world.players[owner].avatar_unit_id = id.into();
    Ok(())
}

/// Append the entire batch in input order, assigning IDs from one shared
/// counter. The caller receives the entry order for subsequent rule effects.
pub fn spawn_batch(world: &mut GameState, batch: &[NewEntity]) -> Result<Vec<Spawned>, SpawnFault> {
    validate_world(View::new(world)).map_err(SpawnFault::InvalidWorld)?;
    if batch.is_empty() {
        return Ok(Vec::new());
    }
    let (next, end) = reserve_ids(world, batch.len())?;
    let mut counts = [0; 3];
    for &entry in batch {
        counts[validate_kind(entry)?] += 1;
    }
    if counts
        .into_iter()
        .zip(capacities(world))
        .any(|(count, free)| count > free)
    {
        return Err(SpawnFault::Capacity);
    }

    let unit = |id: UnitId| -> Option<Unit> {
        let raw = usize::from(u16::from(id));
        if let Some(offset) = raw.checked_sub(next) {
            return match batch.get(offset)? {
                NewEntity::Unit(row) => Some(*row),
                _ => None,
            };
        }
        View::new(world).unit(id).copied()
    };
    for (id, &entry) in (next..end).zip(batch) {
        validate_components(View::new(world), entry, id as u16, unit)?;
        if let NewEntity::Unit(row) = entry {
            let mut parent = row.carried_by;
            for _ in 0..counts[0] {
                let Some(staged_parent) = parent.filter(|&value| usize::from(value) >= next) else {
                    break;
                };
                parent = UnitId::try_from(staged_parent).ok().and_then(unit)
                    .and_then(|row| row.carried_by);
            }
            if parent.is_some_and(|value| usize::from(value) >= next) {
                return Err(SpawnFault::InvalidWorld(InvariantError::AttachmentCycle(id as u16)));
            }
        }
    }
    let mut spawned = Vec::new();
    spawned.try_reserve_exact(batch.len()).map_err(|_| SpawnFault::Capacity)?;
    for (id, &entry) in (next..end).zip(batch) {
        spawned.push(append(world, entry, id as u16));
    }
    world.next_id = end as u16;
    world.refresh_ongoing_effects();
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    Ok(spawned)
}

#[derive(Debug, Eq, PartialEq)]
pub enum RemoveFault {
    InvalidWorld(InvariantError),
    MissingUnit(UnitId),
    Capacity,
}

#[derive(Clone, Copy)]
pub(crate) enum ArtifactDestination {
    Cemetery,
    Banished,
    Hand,
    Gone,
}

#[derive(Clone, Copy)]
pub(crate) enum ArtifactOrder {
    KeepOrder,
    Swap,
}

impl ArtifactDestination {
    fn for_artifact(self, world: &GameState, artifact: &Artifact) -> Self {
        if world.artifact_is_token(artifact) { Self::Gone } else { self }
    }
}

/// Change the realm type in place and banish the old physical card.
pub(crate) struct ArtifactTransform {
    index: usize,
    unit: Unit,
    copied_token: bool,
}

impl ArtifactTransform {
    pub(crate) fn prepare(
        world: &mut GameState,
        index: usize,
        mut unit: Unit,
        copied_token: bool,
    ) -> Result<Self, SpawnFault> {
        let artifact = world.artifacts[index];
        unit.id = artifact.id;
        unit.sq = artifact.sq;
        unit.region = artifact.region;
        unit.tapped = artifact.tapped;
        unit.entered_turn = world.artifact_entry_turns.iter()
            .find_map(|&(id, turn)| (id == artifact.id).then_some(turn))
            .unwrap_or(0);
        unit.carried_by = artifact.carried_by.filter(|&carrier| {
            let Some(index) = world.unit_index(carrier) else { return false };
            let bearer = &world.units[index];
            crate::ecs::attachment::UnitTransport::of(world, bearer).is_some_and(|transport| {
                transport.allows(world, bearer, &unit) && transport.has_room(world, bearer, 1)
                    && crate::ecs::geometry::units_share_location(world, bearer, &unit)
            })
        });
        let entry = NewEntity::Unit(unit);
        validate_kind(entry)?;
        let view = View::new(world);
        validate_components(view, entry, artifact.id, |id| view.unit(id).copied())?;
        if world.units.remaining_capacity() == 0 {
            return Err(SpawnFault::Capacity);
        }
        if !world.artifact_is_token(&artifact) {
            world.players[usize::from(artifact.owner)].banished.try_reserve(1)
                .map_err(|_| SpawnFault::Capacity)?;
        }
        if copied_token {
            world.copied_tokens.try_reserve(1).map_err(|_| SpawnFault::Capacity)?;
        }
        Ok(Self { index, unit, copied_token })
    }

    pub(crate) fn commit(self, world: &mut GameState) -> u16 {
        assert_eq!(world.artifacts[self.index].id, self.unit.id, "stale artifact transform plan");
        let cemetery = world.cemetery_destination();
        commit_artifact_removal(world, self.index, ArtifactDestination::Banished, ArtifactOrder::KeepOrder, cemetery);
        world.units.push(self.unit);
        if self.copied_token {
            world.copied_tokens.push(self.unit.id);
        }
        world.refresh_ongoing_effects();
        self.unit.id
    }
}

pub(crate) fn remove_artifact_at(
    world: &mut GameState,
    index: usize,
    destination: ArtifactDestination,
    order: ArtifactOrder,
) -> Result<Artifact, RemoveFault> {
    let artifact = world.artifacts[index];
    let destination = destination.for_artifact(world, &artifact);
    let owner = usize::from(artifact.owner);
    let reserved = match destination {
        ArtifactDestination::Cemetery => world.reserve_cemetery(artifact.owner, 1).is_ok(),
        ArtifactDestination::Banished => world.players[owner].banished.try_reserve(1).is_ok(),
        ArtifactDestination::Hand => world.players[owner].hand.try_reserve(1).is_ok(),
        ArtifactDestination::Gone => true,
    };
    if !reserved {
        return Err(RemoveFault::Capacity);
    }
    // A Core that gives Kor Crematory its fire is still here as it's destroyed.
    let cemetery = world.cemetery_destination();
    let removed = commit_artifact_removal(world, index, destination, order, cemetery);
    world.refresh_ongoing_effects();
    Ok(removed)
}

/// If this batch would disconnect a necessary void, spare the last active Globe.
/// Resolve its identity before reserving cemetery space or compacting any row.
fn necessary_globe(world: &GameState, removes: impl Fn(&Artifact) -> bool) -> Option<u16> {
    if world.magellan_wrap {
        return None;
    }
    let mut last = None;
    for artifact in world.artifacts.iter().filter(|a| world.connects_edges(a)) {
        if !removes(artifact) {
            return None;
        }
        last = Some(artifact.id);
    }
    let last = last?;
    if !world.edges_connected() {
        return None;
    }
    let terrain = world.terrain_masks();
    let voids = terrain.void | terrain.void_overlap;
    world.sites.iter().flatten().any(|site| {
        crate::sites::play::requires_void(world, site)
            && crate::grid::adjacent_mask(site.sq, false) & voids == 0
            && crate::grid::adjacent_mask(site.sq, true) & voids != 0
    }).then_some(last)
}

/// Commit an already selected set of removals before refreshing derived
/// abilities. Stable identities survive compaction of every preceding row.
pub(crate) fn destroy_artifacts(world: &mut GameState, ids: &[u16]) {
    let protected = necessary_globe(world, |a| ids.contains(&a.id));
    let ids: smallvec::SmallVec<[u16; 8]> = ids.iter().copied().filter(|&id| Some(id) != protected).collect();
    destroy_every_artifact(world, &ids);
}

/// Destroy these artifacts together, with no exception for a necessary Globe.
/// One of them can turn Kor Crematory on or off, so all go to the same place.
pub(crate) fn destroy_every_artifact(world: &mut GameState, ids: &[u16]) {
    world.begin_destruction();
    let cemetery = world.cemetery_destination();
    for &id in ids {
        if let Some(i) = world.artifacts.iter().position(|a| a.id == id) {
            commit_artifact_removal(world, i, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder, cemetery);
        }
    }
    if !ids.is_empty() {
        world.refresh_ongoing_effects();
    }
}

fn commit_artifact_removal(
    world: &mut GameState,
    index: usize,
    destination: ArtifactDestination,
    order: ArtifactOrder,
    cemetery: crate::cemetery::Destination,
) -> Artifact {
    let artifact = match order {
        ArtifactOrder::KeepOrder => world.artifacts.remove(index),
        ArtifactOrder::Swap => world.artifacts.swap_remove(index),
    };
    let destination = destination.for_artifact(world, &artifact);
    let card = world.artifact_physical_card(&artifact);
    world.artifact_originals.retain(|&(id, _)| id != artifact.id);
    world.artifact_counters.retain(|&(id, _)| id != artifact.id);
    world.artifact_copies.retain(|&id| id != artifact.id);
    world.artifact_conjurers.retain(|&(id, _)| id != artifact.id);
    world.artifact_entry_turns.retain(|&(id, _)| id != artifact.id);
    if matches!(artifact.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::CageMinions{..})) {
        crate::catalog::cage::release(world, artifact.id);
    }
    discard_private_spells(world, artifact.id);
    crate::catalog::permanent_actions::artifact_left(world, &artifact);
    let owner = usize::from(artifact.owner);
    match destination {
        ArtifactDestination::Cemetery => {
            cemetery.place(&mut world.players[owner], card);
        }
        ArtifactDestination::Banished => world.players[owner].banished.push(card),
        ArtifactDestination::Hand => world.players[owner].hand.push(card),
        ArtifactDestination::Gone => {}
    }
    artifact
}

pub(crate) struct DispelPlan {
    at: Loc,
    protected: Option<u16>,
    auras: bool,
    additions: [usize; 2],
}

impl DispelPlan {
    /// Include the casting spell when checking for space before payment.
    pub(crate) fn prepare(
        world: &GameState,
        at: Loc,
        spell_owner: Option<Player>,
    ) -> Result<Self, RemoveFault> {
        Square::try_from(at.sq).map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        let mut plan = Self {
            at,
            protected: necessary_globe(world, |a| a.sq == at.sq && a.region == at.region),
            auras: at == super::geometry::aura_location(world, at.sq),
            additions: [0; 2],
        };
        let mut additions = [0; 2];
        if let Some(owner) = spell_owner {
            additions[usize::from(u8::from(owner))] += 1;
        }
        for artifact in world
            .artifacts
            .iter()
            .filter(|row| plan.matches_artifact(row))
        {
            CatalogId::try_from(artifact.card)
                .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
            if !world.artifact_is_token(artifact) {
                let owner = Player::try_from(artifact.owner)
                    .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
                additions[usize::from(u8::from(owner))] += 1;
            }
        }
        for aura in world.auras.iter().filter(|row| plan.matches_aura(row)) {
            CatalogId::try_from(aura.card)
                .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
            let owner = Player::try_from(aura.owner)
                .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
            if !world.aura_is_token(aura) {
                additions[usize::from(u8::from(owner))] += 1;
            }
        }
        plan.additions = additions;
        Ok(plan)
    }

    pub(crate) fn reserve(&self, world: &mut GameState) -> Result<(), RemoveFault> {
        reserve_cemeteries(world, self.additions)
    }

    fn matches_artifact(&self, artifact: &Artifact) -> bool {
        artifact.sq == self.at.sq && artifact.region == self.at.region && Some(artifact.id) != self.protected
    }

    fn matches_aura(&self, aura: &Aura) -> bool {
        self.auras && aura.sq_mask & bit(self.at.sq) != 0
    }

    /// Commit against the same rows used by the check, without callbacks.
    fn commit(self, world: &mut GameState) {
        world.begin_destruction();
        let cemetery = world.cemetery_destination();
        let mut index = 0;
        while index < world.artifacts.len() {
            if self.matches_artifact(&world.artifacts[index]) {
                commit_artifact_removal(world, index, ArtifactDestination::Cemetery, ArtifactOrder::Swap, cemetery);
            } else {
                index += 1;
            }
        }
        if self.auras {
            let mut index = 0;
            while index < world.auras.len() {
                if self.matches_aura(&world.auras[index]) {
                    // Keep the remaining auras in timestamp order.
                    commit_aura_dispel(world, index);
                } else {
                    index += 1;
                }
            }
        }
        world.refresh_ongoing_effects();
    }
}

pub(crate) fn take_aura(world: &mut GameState, index: usize) -> Aura {
    let aura = world.auras.remove(index);
    world.take_aura_tap(aura.id);
    world.aura_turn_counters.retain(|&(id, _)| id != aura.id);
    world.site_modifiers.aura_visited.retain(|&(id, _)| id != aura.id);
    aura
}

fn extract_aura_card(world: &mut GameState, index: usize) -> Option<(crate::state::PlayerId, CardId)> {
    let aura = take_aura(world, index);
    let is_token = world.aura_is_token(&aura);
    if aura.animation.is_some() && let Some(slot) = world.unit_index(aura.id) {
        commit_unit_removal(world, slot);
    } else {
        world.forget_copied_token(aura.id);
    }
    (!is_token).then_some((aura.owner, aura.copied_from.unwrap_or(aura.card)))
}

fn commit_aura_dispel(world: &mut GameState, index: usize) {
    if let Some((owner, card)) = extract_aura_card(world, index) {
        world.put_in_cemetery(owner, card);
    }
}

pub(crate) fn return_aura_to_hand(world: &mut GameState, index: usize) {
    if let Some((owner, card)) = extract_aura_card(world, index) {
        world.players[usize::from(owner)].hand.push(card);
    }
    world.refresh_ongoing_effects();
}

pub(crate) fn dispel_aura(world: &mut GameState, index: usize) -> Result<(), RemoveFault> {
    let aura = &world.auras[index];
    let mut additions = [0; 2];
    if !world.aura_is_token(aura) {
        additions[usize::from(aura.owner)] = 1;
    }
    reserve_cemeteries(world, additions)?;
    commit_aura_dispel(world, index);
    world.refresh_ongoing_effects();
    Ok(())
}

pub(crate) fn banish_aura(world: &mut GameState, index: usize) {
    if let Some((owner, card)) = extract_aura_card(world, index) {
        world.players[usize::from(owner)].banished.push(card);
    }
    world.refresh_ongoing_effects();
}

/// Destroy every Aura and artifact at a location, including Automatons.
pub(crate) fn dispel_at(world: &mut GameState, at: Loc) -> Result<(), RemoveFault> {
    let plan = DispelPlan::prepare(world, at, None)?;
    plan.reserve(world)?;
    let regions = super::geometry::regions_at(world, at);
    let automatons = crate::catalog::zone_choices::automatons_where(world, |other| {
        other.sq == at.sq && super::geometry::regions_at(world, other) & regions != 0
    });
    plan.commit(world);
    for id in automatons {
        crate::effects::kill_unit_id(world, id);
    }
    Ok(())
}

fn reserve_cemeteries(world: &mut GameState, additions: [usize; 2]) -> Result<(), RemoveFault> {
    if additions == [0, 0] {
        return Ok(());
    }
    let destination = world.cemetery_destination();
    for (seat, count) in world.players.iter_mut().zip(additions) {
        destination.reserve(seat, count).map_err(|_| RemoveFault::Capacity)?;
    }
    Ok(())
}

/// Extract a unit using the legacy row compaction and cargo cleanup rules.
/// The calling rule owns the extracted card's destination.
pub fn remove_unit(world: &mut GameState, id: UnitId) -> Result<Unit, RemoveFault> {
    validate_world(View::new(world)).map_err(RemoveFault::InvalidWorld)?;
    let index = world
        .unit_index(id.into())
        .ok_or(RemoveFault::MissingUnit(id))?;
    remove_unit_at(world, index)
}

pub(crate) fn remove_unit_at(world: &mut GameState, index: usize) -> Result<Unit, RemoveFault> {
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    let row = extract_unit_at(world, index, UnitDestination::Escrow)?;
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    Ok(row)
}

#[derive(Clone, Copy)]
pub(crate) enum UnitDestination {
    Escrow,
    Hand,
    Banished,
}

/// A transformed minion may be a physical atlas card. Check the owner's
/// spellbook before removing it, so an impossible shuffle leaves it in play.
pub(crate) fn shuffle_unit_into_spellbook(world: &mut GameState, index: usize) -> bool {
    let unit = world.units[index];
    let token = world.unit_is_token(&unit);
    let card = unit.physical_card();
    if !token && card.def().card_type == CardType::Site && !world.has_no_atlas(unit.owner) {
        return false;
    }
    if extract_unit_at(world, index, UnitDestination::Escrow).is_err() {
        return false;
    }
    if !token {
        world.players[usize::from(unit.owner)].spellbook.push(card);
        crate::search::shuffle(world, unit.owner);
    }
    true
}

/// Preflight a rule's removal of a live row. The rule has already checked
/// eligibility. Escrow leaves the physical card with the caller.
pub(crate) fn extract_unit_at(
    world: &mut GameState,
    index: usize,
    destination: UnitDestination,
) -> Result<Unit, RemoveFault> {
    let unit = world.units[index];
    validate_removable(world.phase, unit)?;
    let owner = Player::try_from(unit.owner)
        .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
    let owner = usize::from(u8::from(owner));
    let card = unit.physical_card();
    CatalogId::try_from(card).map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
    let mut hand_additions = [0; 2];
    let destination = if world.unit_is_token(&unit) {
        UnitDestination::Escrow
    } else {
        destination
    };
    match destination {
        UnitDestination::Escrow => {}
        UnitDestination::Hand => hand_additions[owner] = 1,
        UnitDestination::Banished => {
            world.players[owner].banished.try_reserve(1).map_err(|_| RemoveFault::Capacity)?;
        }
    }
    reserve_stolen_returns(world, &[unit.id], hand_additions)?;
    let row = commit_unit_removal(world, index);
    match destination {
        UnitDestination::Escrow => {}
        UnitDestination::Hand => world.players[owner].hand.push(card),
        UnitDestination::Banished => world.players[owner].banished.push(card),
    }
    Ok(row)
}

pub(crate) fn replace_avatar(world: &mut GameState, player: crate::state::PlayerId, id: u16) {
    let seat = usize::from(player);
    let old = world.avatar_of(player).copied().expect("current Avatar");
    let index = world.unit_index(id).expect("replacement Avatar");
    world.units[index].is_avatar = true;
    world.units[index].retain_player_life(&old);
    world.players[seat].avatar_unit_id = id;
    let index = world.unit_index(old.id).expect("previous Avatar");
    let is_token = world.unit_is_token(&old);
    commit_unit_removal(world, index);
    if !is_token {
        world.players[usize::from(old.owner)].banished.push(old.physical_card());
    }
}

pub(crate) fn discard_private_spells(world: &mut GameState, caster: u16) {
    let mut index = 0;
    while index < world.private_spells.len() {
        if world.private_spells[index].caster == caster {
            let spell = world.private_spells.remove(index);
            world.put_in_cemetery(spell.owner, spell.card);
        } else {
            index += 1;
        }
    }
}

/// Remove units that leave at the same moment. Ongoing effects see all of them
/// go at once. Nothing changes if any of them cannot leave.
pub(crate) fn extract_units_together(
    world: &mut GameState,
    ids: &[u16],
    destination: UnitDestination,
) -> Result<(), RemoveFault> {
    let mut hand_additions = [0; 2];
    let mut leaving = SmallVec::<[(u16, UnitDestination); 4]>::new();
    for &id in ids {
        let Some(index) = world.unit_index(id) else { continue };
        let unit = world.units[index];
        validate_removable(world.phase, unit)?;
        CatalogId::try_from(unit.physical_card()).map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        let owner = usize::from(unit.owner);
        let destination = if world.unit_is_token(&unit) { UnitDestination::Escrow } else { destination };
        match destination {
            UnitDestination::Escrow => {}
            UnitDestination::Hand => hand_additions[owner] += 1,
            UnitDestination::Banished => {
                world.players[owner].banished.try_reserve(ids.len()).map_err(|_| RemoveFault::Capacity)?;
            }
        }
        leaving.push((id, destination));
    }
    reserve_stolen_returns(world, ids, hand_additions)?;
    for &(id, destination) in &leaving {
        let index = world.unit_index(id).expect("unit still leaving");
        let unit = detach_unit(world, index);
        let seat = &mut world.players[usize::from(unit.owner)];
        match destination {
            UnitDestination::Escrow => {}
            UnitDestination::Hand => seat.hand.push(unit.physical_card()),
            UnitDestination::Banished => seat.banished.push(unit.physical_card()),
        }
    }
    if !leaving.is_empty() {
        world.refresh_ongoing_effects();
    }
    Ok(())
}

pub(crate) fn commit_unit_removal(world: &mut GameState, index: usize) -> Unit {
    let unit = detach_unit(world, index);
    world.refresh_ongoing_effects();
    unit
}

/// Remove a row and everything that belongs to it. The caller must refresh
/// ongoing effects once every unit leaving at the same moment is gone.
fn detach_unit(world: &mut GameState, index: usize) -> Unit {
    crate::catalog::permanent_actions::note_tap_before_leaving(world, index);
    let unit = world.units.swap_remove(index);
    if crate::ecs::animation::form(world, unit.id).is_some() {
        crate::catalog::cage::release(world, unit.id);
    }
    world.remove_unit_components(unit.id);
    crate::catalog::stitch::cancel_for(world, unit.id);
    crate::catalog::equipment_rules::on_equipped_unit_departure(world, unit.id);
    crate::ecs::forms::remove_aura_form(world, unit.id);
    discard_private_spells(world, unit.id);
    if !world.auras.iter().any(|aura| aura.id == unit.id) {
        world.forget_copied_token(unit.id);
    }
    while let Some(index) = world.pith_spells.iter().position(|spell| spell.imp == unit.id) {
        let spell = world.pith_spells.swap_remove(index);
        world.players[usize::from(spell.owner)].hand.push(spell.card);
    }
    world.realm.release_cargo(unit.id, |_, _| false);
    crate::catalog::cage::release(world, unit.id);
    unit
}

fn validate_removable(phase: Phase, unit: Unit) -> Result<(), RemoveFault> {
    if unit.is_avatar && phase != Phase::Over {
        return Err(RemoveFault::InvalidWorld(InvariantError::Avatar(
            unit.owner,
        )));
    }
    Ok(())
}

fn reserve_stolen_returns(
    world: &mut GameState,
    removed: &[u16],
    mut returns: [usize; 2],
) -> Result<(), RemoveFault> {
    for spell in world
        .pith_spells
        .iter()
        .filter(|spell| removed.contains(&spell.imp))
    {
        let owner = Player::try_from(spell.owner)
            .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        CatalogId::try_from(spell.card).map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        returns[usize::from(u8::from(owner))] += 1;
    }
    for (player, count) in world.players.iter_mut().zip(returns) {
        if count != 0 {
            player
                .hand
                .try_reserve(count)
                .map_err(|_| RemoveFault::Capacity)?;
        }
    }
    Ok(())
}

/// Commit a settled wave of marked deaths without partially removing its rows
/// or clearing retry markers when either destination cannot accept the batch.
pub fn cleanup_deaths(world: &mut GameState) -> Result<(), RemoveFault> {
    validate_world(View::new(world)).map_err(RemoveFault::InvalidWorld)?;
    settle_marked_deaths(world)
}

/// The engine already owns the world. Check the affected rows and reserve
/// the entire wave before committing any removal or return.
pub(crate) fn settle_marked_deaths(world: &mut GameState) -> Result<(), RemoveFault> {
    settle_marked_deaths_except(world, &[])
}

pub(crate) fn settle_marked_deaths_except(
    world: &mut GameState,
    retained: &[u16],
) -> Result<(), RemoveFault> {
    let mut removed = StackVec::<u16, UNIT_CAPACITY>::new();
    let mut additions = [0; 2];
    for &unit in world.units.iter().filter(|unit| unit.marked_for_death && !retained.contains(&unit.id)) {
        validate_removable(world.phase, unit)?;
        let owner = Player::try_from(unit.owner)
            .map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        let card = unit.physical_card();
        CatalogId::try_from(card).map_err(|error| RemoveFault::InvalidWorld(error.into()))?;
        removed.push(unit.id);
        if !world.unit_is_token(&unit) {
            additions[usize::from(u8::from(owner))] += 1;
        }
    }
    if !removed.is_empty() {
        reserve_cemeteries(world, additions)?;
        for (seat, count) in world.players.iter_mut().zip(additions) {
            seat.died_this_turn.try_reserve(count).map_err(|_| RemoveFault::Capacity)?;
        }
        reserve_stolen_returns(world, &removed, [0; 2])?;
    }

    for unit in world.units.iter_mut().filter(|unit| !unit.marked_for_death && !retained.contains(&unit.id)) {
        unit.defer_death_retry = false;
    }
    // Every marked card leaves at once, so a site or minion in this wave still
    // counts for all of them. Entry order keeps the result independent of storage.
    removed.sort_unstable();
    let dest = world.cemetery_destination();
    for &id in &removed {
        let index = world.unit_index(id).expect("marked unit");
        let is_token = world.unit_is_token(&world.units[index]);
        let unit = detach_unit(world, index);
        let card = unit.physical_card();
        if is_token {
            continue;
        }
        if unit.cast_effect == Some(crate::summon::CastEffect::Undead) {
            world.players[usize::from(unit.owner)].banished.push(card);
        } else if let Some(pos) = world.minion_conditions.blunderbore_banish.iter().position(|&id| id == unit.id) {
            world.minion_conditions.blunderbore_banish.swap_remove(pos);
            world.players[usize::from(unit.owner)].banished.push(card);
        } else if !crate::catalog::permanent_actions::escapes_to_spellbook(world, &unit, card) {
            let seat = &mut world.players[usize::from(unit.owner)];
            if let Some(slot) = dest.place(seat, card)
                && card.def().cast_type() == crate::cards::CardType::Minion
            {
                seat.died_this_turn.push(slot);
            }
        }
    }
    if !removed.is_empty() {
        world.refresh_ongoing_effects();
    }
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    Ok(())
}

/// Banish a minion and, when requested, its direct unit and artifact cargo.
/// Cargo belonging to those riders stays behind under the ordinary removal rules.
pub fn banish_unit(world: &mut GameState, id: UnitId, with_cargo: bool) -> Result<(), RemoveFault> {
    use crate::catalog::minion_restrictions::cannot_be_banished;
    validate_world(View::new(world)).map_err(RemoveFault::InvalidWorld)?;
    let index = world
        .unit_index(id.into())
        .ok_or(RemoveFault::MissingUnit(id))?;
    let root = world.units[index];
    if root.is_avatar {
        return Err(RemoveFault::InvalidWorld(InvariantError::Avatar(root.owner)));
    }
    if cannot_be_banished(world, &root) {
        return Ok(());
    }

    let mut additions = [0; 2];
    let mut removed = StackVec::<u16, UNIT_CAPACITY>::new();
    let riders = world.riders_of(root.id).filter(|unit| {
        with_cargo && !unit.is_avatar && !cannot_be_banished(world, unit)
    });
    for unit in std::iter::once(&root).chain(riders) {
        removed.push(unit.id);
        if !world.unit_is_token(unit) {
            additions[usize::from(unit.owner)] += 1;
        }
    }
    let mut artifacts = StackVec::<usize, 16>::new();
    if with_cargo {
        // Swap removal cannot invalidate a lower pending slot.
        for (slot, artifact) in world.equipment_slots(root.id).rev() {
            artifacts.push(slot);
            if !world.artifact_is_token(artifact) {
                additions[usize::from(artifact.owner)] += 1;
            }
        }
    }
    for (seat, count) in world.players.iter_mut().zip(additions) {
        seat.banished
            .try_reserve(count)
            .map_err(|_| RemoveFault::Capacity)?;
    }
    reserve_stolen_returns(world, &removed, [0; 2])?;

    let cemetery = world.cemetery_destination();
    for &slot in &artifacts {
        commit_artifact_removal(world, slot, ArtifactDestination::Banished, ArtifactOrder::Swap, cemetery);
    }
    for &id in &removed {
        let slot = world.unit_index(id).expect("validated banishment target");
        let is_token = world.unit_is_token(&world.units[slot]);
        let unit = commit_unit_removal(world, slot);
        let card = unit.physical_card();
        if !is_token {
            world.players[usize::from(unit.owner)]
                .banished
                .push(card);
        }
    }
    debug_assert_eq!(validate_world(View::new(world)), Ok(()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, create_game_in_format};
    use crate::grid::Region;
    use crate::state::GameFormat;

    #[test]
    fn simultaneous_sacrifices_bypass_ward_without_affecting_a_destroyed_neighbor() {
        let (mut state, _, _) = fixture();
        let sq = 6;
        state.sites[sq] = Some(crate::state::Site::played(card_by_name("Valley").unwrap(), 0, sq as u8));
        let ids = [0, 1, 0].map(|player| {
            let id = summon_token_at(&mut state, "Bosk Troll", player, sq as u8, Region::Surface).unwrap();
            let index = state.unit_index(id).unwrap();
            state.units[index].ward = true;
            id
        });
        crate::effects::sacrifice_minion(&mut state, ids[0]);
        for id in ids {
            crate::effects::kill_minion(&mut state, id);
        }
        crate::effects::sacrifice_minion(&mut state, ids[2]);
        crate::engine::check_state_based(&mut state);
        assert!(state.unit_index(ids[0]).is_none());
        assert!(state.unit_index(ids[2]).is_none());
        let survivor = &state.units[state.unit_index(ids[1]).unwrap()];
        assert!(survivor.is_alive());
        assert!(!survivor.ward);
    }

    fn fixture() -> (GameState, Unit, Artifact) {
        let deck = || DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            spellbook: vec![],
            atlas: vec![],
            collection: vec![],
        };
        let mut state = create_game_in_format(
            [deck(), deck()], 1, 0, GameFormat::Constructed,
        );
        let minion = summon_token_at(&mut state, "Skeleton", 0, 3, Region::Surface).unwrap();
        let unit = state.units[state.unit_index(minion).unwrap()];
        let artifact = Artifact {
            id: 0,
            card: card_by_name("Bull Whip").unwrap(),
            owner: 0,
            controller: 0,
            sq: 3,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
            facing: 0,
        };
        (state, unit, artifact)
    }

    #[test]
    fn copied_minions_keep_their_printed_form_and_never_become_physical_cards() {
        use crate::ecs::observation::observe_for_policy;
        use crate::effects::{EffectCtx, HookFn, NoopRegistry, ScriptRegistry};

        struct TestDeathrite;
        impl ScriptRegistry for TestDeathrite {
            fn deathrite(&self, card: CardId) -> Option<HookFn> {
                fn fire(state: &mut GameState, ctx: &EffectCtx) {
                    let id = ctx.source_unit.unwrap();
                    assert!(state.unit_is_copied_token(id));
                    state.gain_mana(ctx.controller, 1);
                }
                (card.def().name == "Bosk Troll").then_some(fire)
            }
        }

        let (mut world, _, _) = fixture();
        world.phase = Phase::Main;
        world.sites[3] = Some(crate::state::Site::played(
            card_by_name("Valley").unwrap(),
            0,
            3,
        ));
        let card = card_by_name("Bosk Troll").unwrap();
        let at = Loc {
            sq: 3,
            region: Region::Surface,
        };
        let id = crate::summon::MinionEntry::prepare(&world, card, 0, 0, at)
            .unwrap()
            .as_copied_token()
            .enter(&mut world)
            .unwrap();
        let observed = observe_for_policy(&world, 1u8.try_into().unwrap(), &NoopRegistry);
        let row = observed.units.iter().find(|unit| unit.id == id).unwrap();
        assert_eq!(row.card, card);
        assert!(row.copied_token);
        #[cfg(feature = "serde")]
        assert_eq!(
            crate::ecs::snapshot::capture(&world)["copied_tokens"],
            serde_json::json!([id])
        );

        let mut returned = world.clone();
        let index = returned.unit_index(id).unwrap();
        extract_unit_at(&mut returned, index, UnitDestination::Hand).unwrap();
        assert!(returned.players[0].hand.is_empty());
        assert!(returned.copied_tokens.is_empty());

        let mut banished = world.clone();
        banish_unit(&mut banished, id.try_into().unwrap(), true).unwrap();
        assert!(banished.copied_tokens.is_empty());
        assert!(banished.players[0].banished.is_empty());

        let mut transformed = world.clone();
        let form = card_by_name("Frog").unwrap();
        crate::ecs::identity::transform_minion(&mut transformed, 1, id, form);
        let unit = &transformed.units[transformed.unit_index(id).unwrap()];
        assert_eq!(unit.card, form);
        assert!(transformed.copied_tokens.is_empty());
        assert!(transformed.players[0].banished.is_empty());

        let before = world.available_mana(0);
        let index = world.unit_index(id).unwrap();
        world.units[index].request_destruction();
        crate::engine::check_state_based_with::<true, _>(
            &mut world,
            &TestDeathrite,
            &mut vec![],
        );
        assert!(world.unit_index(id).is_none());
        assert_eq!(world.available_mana(0), before + 1);
        assert!(world.players[0].cemetery.is_empty());
        assert!(world.copied_tokens.is_empty());
    }

    #[test]
    fn self_returning_auras_restore_only_the_physical_card_to_its_owner() {
        for (name, minion) in [("Mariner's Curse", "Skeleton"), ("Evil Presence", "Cloud Spirit")] {
            for (copied, token) in [(false, false), (true, false), (false, true), (true, true)] {
                let (mut world, _, _) = fixture();
                world.phase = Phase::Main;
                world.sites[3] = Some(crate::state::Site::played(card_by_name("Pond").unwrap(), 0, 3));
                let unit = summon_token_at(&mut world, minion, 0, 3, Region::Surface).unwrap();
                let card = card_by_name(name).unwrap();
                let original = copied.then(|| card_by_name("Selfsame Simulacrum").unwrap());
                let entry = SpawnPlan::prepare(&world, NewEntity::Aura(Aura {
                    id: 0, card, owner: 1, controller: 0, animation: None,
                    copied_from: original, mesmerism: None, sq_mask: bit(3),
                    entered_turn: world.turn, entered_at: 1, border: None,
                })).unwrap();
                let entry = if token { entry.as_copied_token() } else { entry };
                let Spawned::Aura(id) = entry.commit(&mut world) else { unreachable!() };
                world.aura_turn_counters.push((id.into(), 1));
                let (orders, _) = crate::resolution::arrival_order::capture(&world, &[unit], &*crate::RULES);
                let orders = orders.expect("the aura watches this summon");
                let [trigger] = orders[0].remaining() else { panic!("one aura trigger for the controller") };
                trigger.run::<false, _>(&mut world, &*crate::RULES, &mut vec![]);
                assert!(world.auras.is_empty(), "{name}");
                assert!(world.players[0].hand.is_empty());
                let expected = (!token).then_some(original.unwrap_or(card));
                assert_eq!(world.players[1].hand.as_slice(), expected.as_slice(), "{name}");
                assert!(world.copied_tokens.is_empty());
                assert!(world.aura_turn_counters.is_empty());
            }
        }
    }

    #[test]
    fn copied_aura_survives_animation_expiry_and_vanishes_on_each_zone_exit() {
        use crate::ecs::observation::observe_for_policy;
        use crate::effects::NoopRegistry;

        let (mut world, _, _) = fixture();
        world.phase = Phase::Main;
        world.sites[3] = Some(crate::state::Site::played(
            card_by_name("Valley").unwrap(),
            0,
            3,
        ));
        let enchantress = card_by_name("Enchantress").unwrap();
        world.units[0].card = enchantress;
        let caster = world.units[0].id;
        let silence = card_by_name("Silence").unwrap();
        let entry = SpawnPlan::prepare(
            &world,
            NewEntity::Aura(Aura {
                id: 0,
                card: silence,
                owner: 0,
                controller: 0,
                animation: None,
                copied_from: None,
                mesmerism: None,
                sq_mask: bit(3),
                entered_turn: world.turn,
                entered_at: 1,
                border: None,
            }),
        )
        .unwrap()
        .as_copied_token();
        let Spawned::Aura(id) = entry.commit(&mut world) else {
            unreachable!()
        };
        let id = u16::from(id);
        let loc = Loc {
            sq: 3,
            region: Region::Surface,
        };
        let mut unanimated = world.clone();
        unanimated.site_modifiers.aura_visited.extend([(id, bit(3)), (id + 1, bit(4))]);
        dispel_at(&mut unanimated, loc).unwrap();
        assert_eq!(unanimated.site_modifiers.aura_visited, [(id + 1, bit(4))]);
        assert!(unanimated.auras.is_empty());
        assert!(unanimated.copied_tokens.is_empty());
        assert!(unanimated.players[0].cemetery.is_empty());

        crate::ecs::forms::resolve_animation::<false>(
            &mut world,
            0,
            (caster, enchantress),
            id,
            &mut vec![],
        );
        let observed = observe_for_policy(&world, 1u8.try_into().unwrap(), &NoopRegistry);
        assert!(observed.auras[0].copied_token);
        assert!(
            observed
                .units
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .copied_token
        );
        let mut dispelled = world.clone();
        dispel_at(&mut dispelled, loc).unwrap();
        assert!(dispelled.auras.is_empty());
        assert!(dispelled.unit_index(id).is_none());
        assert!(dispelled.players[0].cemetery.is_empty());
        assert!(dispelled.copied_tokens.is_empty());

        let mut killed = world.clone();
        let index = killed.unit_index(id).unwrap();
        killed.units[index].marked_for_death = true;
        settle_marked_deaths(&mut killed).unwrap();
        assert!(killed.auras.is_empty());
        assert!(killed.players[0].cemetery.is_empty());
        assert!(killed.copied_tokens.is_empty());

        let slot = world.unit_index(id).unwrap();
        world.units[slot].tapped = true;
        crate::ecs::forms::expire(&mut world, 0);
        assert!(world.unit_index(id).is_none());
        assert_eq!(world.auras[0].animation, None);
        assert!(world.aura_is_tapped(&world.auras[0]));
        assert_eq!(world.copied_tokens, [id]);
        validate_world(View::new(&world)).unwrap();
        let mut stolen = world.clone();
        stolen.auras[0].controller = 1;
        stolen.untap_auras(0);
        assert!(stolen.aura_is_tapped(&stolen.auras[0]));
        stolen.untap_auras(1);
        assert!(!stolen.aura_is_tapped(&stolen.auras[0]));
        dispel_at(&mut world, loc).unwrap();
        assert!(world.tapped_auras.is_empty());
        assert!(world.auras.is_empty());
        assert!(world.copied_tokens.is_empty());
        assert!(world.players[0].cemetery.is_empty());
    }

    #[test]
    fn copied_simulacrum_retains_token_identity_when_it_enters_as_an_aura() {
        use crate::effects::NoopRegistry;
        use crate::engine::Action;

        let (mut world, _, _) = fixture();
        world.phase = Phase::Main;
        let at = Loc {
            sq: 3,
            region: Region::Surface,
        };
        world.sites[3] = Some(crate::state::Site::played(
            card_by_name("Valley").unwrap(),
            0,
            3,
        ));
        let enchantress = card_by_name("Enchantress").unwrap();
        let caster = world.units[0].id;
        world.units[0].card = enchantress;
        let silence = card_by_name("Silence").unwrap();
        let simulacrum = card_by_name("Selfsame Simulacrum").unwrap();
        let Spawned::Aura(aura) = spawn_one(
            &mut world,
            NewEntity::Aura(Aura {
                id: 0,
                card: silence,
                owner: 0,
                controller: 0,
                animation: None,
                copied_from: None,
                mesmerism: None,
                sq_mask: bit(at.sq),
                entered_turn: 0,
                entered_at: 1,
                border: None,
            }),
        )
        .unwrap() else {
            unreachable!()
        };
        let aura = u16::from(aura);
        let mut trace = Vec::new();
        crate::ecs::forms::resolve_animation::<false>(
            &mut world,
            0,
            (caster, enchantress),
            aura,
            &mut trace,
        );
        assert!(crate::ecs::identity::offer_entry_copy(
            &mut world, simulacrum, 0, 0, at, false, true, false
        ));
        assert!(
            world
                .entry_copy
                .as_ref()
                .unwrap()
                .payload()
                .physical_card()
                .is_none()
        );
        crate::engine::apply_action_with::<true, _>(
            &mut world,
            0,
            Action::ChooseEntity { entity_id: Some(aura) },
            &NoopRegistry,
            &mut trace,
        )
        .unwrap();
        let copied = world.auras.iter().find(|row| row.id != aura).unwrap();
        assert_eq!(
            (copied.card, copied.copied_from),
            (silence, Some(simulacrum))
        );
        assert!(world.copied_tokens.contains(&copied.id));
        dispel_at(&mut world, at).unwrap();
        assert!(world.copied_tokens.is_empty());
        assert_eq!(world.players[0].cemetery.as_slice(), [silence]);
    }

    #[test]
    fn artifact_extraction_preserves_compaction_and_ownership() {
        let (mut world, _, artifact) = fixture();
        let stolen = Artifact { owner: 1, ..artifact };
        let token = Artifact {
            card: card_by_name("Lance").unwrap(),
            ..stolen
        };
        let rows = [artifact, stolen, token, artifact]
            .map(|row| match spawn_one(&mut world, NewEntity::Artifact(row)).unwrap() {
                Spawned::Artifact(id) => u16::from(id),
                _ => unreachable!(),
            });
        let remaining = |world: &GameState| {
            world.artifacts.iter().map(|row| row.id).collect::<Vec<_>>()
        };

        let mut swapped = world.clone();
        remove_artifact_at(&mut swapped, 1, ArtifactDestination::Banished, ArtifactOrder::Swap)
            .unwrap();
        assert_eq!(remaining(&swapped), [rows[0], rows[3], rows[2]]);
        assert_eq!(swapped.players[1].banished, [stolen.card]);
        assert!(swapped.players[0].banished.is_empty());

        remove_artifact_at(&mut world, 1, ArtifactDestination::Hand, ArtifactOrder::KeepOrder)
            .unwrap();
        assert_eq!(remaining(&world), [rows[0], rows[2], rows[3]]);
        assert_eq!(world.players[1].hand, [stolen.card]);
        remove_artifact_at(
            &mut world, 1, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder,
        )
        .unwrap();
        assert_eq!(remaining(&world), [rows[0], rows[3]]);
        assert!(world.players[1].cemetery.is_empty());
        validate_world(View::new(&world)).unwrap();
        validate_world(View::new(&swapped)).unwrap();
    }

    #[test]
    fn creates_in_input_order_and_never_reuses_exhausted_ids() {
        let (mut world, unit, artifact) = fixture();
        world.next_id = u16::MAX - 1;
        let result = spawn_batch(
            &mut world,
            &[NewEntity::Artifact(artifact), NewEntity::Unit(unit)],
        )
        .unwrap();
        assert_eq!(
            result,
            [
                Spawned::Artifact((u16::MAX - 1).try_into().unwrap()),
                Spawned::Unit(u16::MAX.try_into().unwrap()),
            ]
        );
        assert_eq!(world.artifacts.last().unwrap().id, u16::MAX - 1);
        assert_eq!(world.units.last().unwrap().id, u16::MAX);
        assert_eq!(world.next_id, 0);
        world.remove_unit(world.units.len() - 1);
        assert_eq!(
            spawn_batch(&mut world, &[NewEntity::Unit(unit)]),
            Err(SpawnFault::IdExhausted)
        );
    }

    #[test]
    fn spawn_batch_checks_forward_carriers_before_publishing_any_rows() {
        let (mut world, unit, artifact) = fixture();
        let next = world.next_id;
        let mut carried = artifact;
        carried.carried_by = Some(next + 1);
        let spawned = spawn_batch(&mut world, &[NewEntity::Artifact(carried), NewEntity::Unit(unit)])
            .unwrap();
        let [Spawned::Artifact(artifact), Spawned::Unit(carrier)] = spawned[..] else {
            panic!("spawned a carried artifact and its carrier in input order");
        };
        assert_eq!(u16::from(artifact), next);
        assert_eq!(u16::from(carrier), next + 1);
        assert_eq!(View::new(&world).artifact(artifact).unwrap().carried_by, Some(next + 1));

        let next = world.next_id;
        let first = Unit { carried_by: Some(next + 1), ..unit };
        let second = Unit { carried_by: Some(next), ..unit };
        let before = format!("{world:?}");
        assert_eq!(
            spawn_batch(&mut world, &[NewEntity::Unit(first), NewEntity::Unit(second)]),
            Err(SpawnFault::InvalidWorld(InvariantError::AttachmentCycle(next))),
        );
        assert_eq!(format!("{world:?}"), before);
    }

    #[test]
    fn invalid_creation_cursor_refuses_paid_casts_before_payment() {
        use crate::effects::NoopRegistry;
        use crate::engine::{Action, apply_action_with};
        use crate::state::Site;

        let (mut world, _, _) = fixture();
        world.phase = Phase::Main;
        for (sq, name) in [(1, "Spire"), (2, "Spire"), (3, "Steppe"), (7, "Steppe"), (8, "Pond")] {
            world.sites[sq] = Some(Site::played(card_by_name(name).unwrap(), 0, sq as u8));
        }
        for (name, action, error) in [
            ("Field Laborers", Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface }, "invalid minion entry"),
            ("Bull Whip", Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface }, "invalid artifact entry"),
            ("Acid Rain", Action::CastAura { hand_idx: 0, anchor_sq: 2 }, "invalid aura entry"),
        ] {
            let mut branch = world.clone();
            branch.players[0].hand.push(card_by_name(name).unwrap());
            let mut valid = branch.clone();
            apply_action_with::<false, _>(&mut valid, 0, action, &NoopRegistry, &mut Vec::new()).unwrap();

            branch.next_id = branch.units.last().unwrap().id;
            let before = format!("{branch:?}");
            assert_eq!(
                apply_action_with::<false, _>(&mut branch, 0, action, &NoopRegistry, &mut Vec::new()),
                Err(error),
            );
            assert_eq!(format!("{branch:?}"), before);
        }
    }

    #[test]
    fn typed_removal_swaps_the_last_row_and_drops_cargo() {
        use crate::ecs::attachment::{Cargo, set_carrier};

        let (mut world, unit, artifact) = fixture();
        let carrier = UnitId::try_from(unit.id).unwrap();
        let handles = spawn_batch(
            &mut world,
            &[NewEntity::Unit(unit), NewEntity::Artifact(artifact)],
        )
        .unwrap();
        let [Spawned::Unit(rider), Spawned::Artifact(artifact)] = handles[..] else {
            panic!("unexpected fixture handles {handles:?}");
        };
        set_carrier(&mut world, Cargo::Unit(rider), Some(carrier)).unwrap();
        set_carrier(&mut world, Cargo::Artifact(artifact), Some(carrier)).unwrap();
        let slot = world.unit_index(carrier.into()).unwrap();
        let mut legacy = world.clone();
        legacy.remove_unit(slot);
        let row = remove_unit(&mut world, carrier).unwrap();
        assert_eq!(row.id, unit.id);
        assert_eq!(world.unit_index(rider.into()), Some(slot));
        assert_eq!(format!("{world:?}"), format!("{legacy:?}"));
        assert!(
            matches!(remove_unit(&mut world, carrier), Err(RemoveFault::MissingUnit(id)) if id == carrier)
        );
    }

    #[test]
    fn overflowing_or_invalid_batch_never_publishes_partial_rows_or_ids() {
        let (mut world, unit, artifact) = fixture();
        let before = format!("{world:?}");
        let batch = vec![NewEntity::Artifact(artifact); world.artifacts.remaining_capacity() + 1];
        assert_eq!(spawn_batch(&mut world, &batch), Err(SpawnFault::Capacity));
        assert_eq!(format!("{world:?}"), before);

        let mut invalid = unit;
        invalid.carried_by = Some(u16::MAX);
        assert!(matches!(
            spawn_batch(
                &mut world,
                &[NewEntity::Artifact(artifact), NewEntity::Unit(invalid)]
            ),
            Err(SpawnFault::InvalidWorld(
                InvariantError::MissingCarrier { .. }
            ))
        ));
        assert_eq!(format!("{world:?}"), before);

        world.next_id = u16::MAX;
        let before = format!("{world:?}");
        assert_eq!(
            spawn_batch(
                &mut world,
                &[NewEntity::Unit(unit), NewEntity::Artifact(artifact)]
            ),
            Err(SpawnFault::IdExhausted)
        );
        assert_eq!(format!("{world:?}"), before);
    }

    #[test]
    fn single_insert_refuses_invalid_rows_and_exhausted_ids_without_writes() {
        let (mut world, unit, mut artifact) = fixture();
        artifact.carried_by = Some(u16::MAX);
        let before = format!("{world:?}");
        assert!(matches!(
            spawn_one(&mut world, NewEntity::Artifact(artifact)),
            Err(SpawnFault::InvalidWorld(
                InvariantError::MissingCarrier { .. }
            ))
        ));
        assert_eq!(format!("{world:?}"), before);

        world.next_id = u16::MAX;
        assert_eq!(
            spawn_one(&mut world, NewEntity::Unit(unit)),
            Ok(Spawned::Unit(UnitId::try_from(u16::MAX).unwrap()))
        );
        let before = format!("{world:?}");
        assert_eq!(
            spawn_one(&mut world, NewEntity::Unit(unit)),
            Err(SpawnFault::IdExhausted)
        );
        assert_eq!(format!("{world:?}"), before);
    }

    #[test]
    fn optional_treasure_at_capacity_does_not_consume_an_id() {
        let (mut state, _, artifact) = fixture();
        while !state.artifacts.is_full() {
            spawn_one(&mut state, NewEntity::Artifact(artifact)).unwrap();
        }
        let before = format!("{state:?}");
        crate::effects::conjure_treasure_at(&mut state, 0, 3, Region::Surface);
        assert_eq!(format!("{state:?}"), before);
    }

    #[test]
    fn removal_preflights_spell_owners_and_preserves_pith_swap_order() {
        use crate::catalog::pith_imp::StolenSpell;

        let (mut world, unit, _) = fixture();
        let other = summon_token_at(&mut world, "Pith Imp", 0, 3, Region::Surface).unwrap();
        let cards = ["Arc Lightning", "Common Sense", "Blink", "Zap!"]
            .map(card_by_name)
            .map(Option::unwrap);
        world.pith_spells = [
            (unit.id, cards[0]),
            (other, cards[1]),
            (unit.id, cards[2]),
            (unit.id, cards[3]),
        ]
        .map(|(imp, card)| StolenSpell {
            imp,
            owner: 1,
            card,
        })
        .to_vec();
        let id = UnitId::try_from(unit.id).unwrap();
        let mut invalid = world.clone();
        invalid.pith_spells[3].owner = 2;
        let before = format!("{invalid:?}");
        assert!(matches!(
            remove_unit(&mut invalid, id),
            Err(RemoveFault::InvalidWorld(InvariantError::Bounds(_)))
        ));
        assert_eq!(format!("{invalid:?}"), before);

        remove_unit(&mut world, id).unwrap();
        assert_eq!(world.players[1].hand, [cards[0], cards[3], cards[2]]);
        assert_eq!(
            world.pith_imp_spells(other, 0).collect::<Vec<_>>(),
            [cards[1]]
        );
        assert_eq!(world.unit_index(other), Some(2));
    }

    #[test]
    fn bouncing_a_pith_imp_returns_stolen_spells_before_its_card() {
        use crate::catalog::pith_imp::StolenSpell;

        let (mut world, token, _) = fixture();
        let imp = summon_token_at(&mut world, "Pith Imp", 1, 3, Region::Surface).unwrap();
        let index = world.unit_index(imp).unwrap();
        world.units[index].owner = 0;
        let stolen = ["Arc Lightning", "Zap!", "Blink"].map(|name| card_by_name(name).unwrap());
        world.pith_spells = stolen.map(|card| StolenSpell { imp, owner: 0, card }).to_vec();

        let mut invalid = world.clone();
        invalid.pith_spells[1].owner = 2;
        let before = format!("{invalid:?}");
        assert!(matches!(
            extract_unit_at(&mut invalid, index, UnitDestination::Hand),
            Err(RemoveFault::InvalidWorld(_))
        ));
        assert_eq!(format!("{invalid:?}"), before);

        let imp = extract_unit_at(&mut world, index, UnitDestination::Hand).unwrap();
        assert_eq!(world.players[0].hand, [stolen[0], stolen[2], stolen[1], imp.card]);
        assert!(world.players[1].hand.is_empty());
        assert!(world.pith_spells.is_empty());

        let index = world.unit_index(token.id).unwrap();
        extract_unit_at(&mut world, index, UnitDestination::Hand).unwrap();
        assert_eq!(world.players[0].hand, [stolen[0], stolen[2], stolen[1], imp.card]);
        validate_world(View::new(&world)).unwrap();
    }

    #[test]
    fn death_cleanup_grows_cemeteries_and_preflights_stolen_returns() {
        use crate::catalog::pith_imp::StolenSpell;

        let (mut world, rider, mut artifact) = fixture();
        let imp = summon_token_at(&mut world, "Pith Imp", 0, 3, Region::Surface).unwrap();
        let laborers = summon_token_at(&mut world, "Field Laborers", 1, 3, Region::Surface).unwrap();
        let troll = summon_token_at(&mut world, "Bosk Troll", 0, 3, Region::Surface).unwrap();
        let survivor = summon_token_at(&mut world, "Skeleton", 0, 3, Region::Surface).unwrap();
        for id in [imp, laborers, troll] {
            let slot = world.unit_index(id).unwrap();
            world.units[slot].marked_for_death = true;
        }
        let rider_slot = world.unit_index(rider.id).unwrap();
        world.units[rider_slot].carried_by = Some(imp);
        world.units[rider_slot].defer_death_retry = true;
        artifact.carried_by = Some(imp);
        spawn_one(&mut world, NewEntity::Artifact(artifact)).unwrap();
        let cards = ["Arc Lightning", "Common Sense", "Zap!"].map(|name| card_by_name(name).unwrap());
        world.pith_spells = cards.map(|card| StolenSpell { imp, owner: 1, card }).to_vec();
        let filler = card_by_name("Valley").unwrap();
        for seat in &mut world.players {
            seat.cemetery.extend(std::iter::repeat_n(filler, 64));
        }

        let mut refused = world.clone();
        refused.pith_spells[0].owner = 2;
        let before = format!("{refused:?}");
        assert!(matches!(cleanup_deaths(&mut refused), Err(RemoveFault::InvalidWorld(_))));
        assert_eq!(format!("{refused:?}"), before);

        cleanup_deaths(&mut world).unwrap();
        assert_eq!(world.units[2].id, rider.id);
        assert_eq!(world.units[3].id, survivor);
        assert_eq!(world.units[2].carried_by, None);
        assert!(!world.units[2].defer_death_retry);
        assert_eq!(world.artifacts[0].carried_by, None);
        assert_eq!(world.artifacts[0].sq, 3);
        assert_eq!(world.players[1].hand, [cards[0], cards[2], cards[1]]);
        assert!(world.pith_spells.is_empty());
        assert_eq!(
            &world.players[0].cemetery[64..],
            &[card_by_name("Pith Imp").unwrap(), card_by_name("Bosk Troll").unwrap()]
        );
        assert_eq!(&world.players[1].cemetery[64..], &[card_by_name("Field Laborers").unwrap()]);
        assert_eq!(validate_world(View::new(&world)), Ok(()));
    }

    #[test]
    fn banish_removes_direct_cargo_in_reverse_artifact_order_and_releases_nested_cargo() {
        let (mut world, root, mut item) = fixture();
        let rider = summon_token_at(&mut world, "Foot Soldier", 0, 3, Region::Surface).unwrap();
        let nested = summon_token_at(&mut world, "Bosk Troll", 0, 3, Region::Surface).unwrap();
        for (id, parent) in [(rider, root.id), (nested, rider)] {
            let slot = world.unit_index(id).unwrap();
            world.units[slot].carried_by = Some(parent);
        }
        let cards = ["Bull Whip", "Sword and Shield", "Plate of the Whale"].map(|n| card_by_name(n).unwrap());
        for (card, carrier) in cards.into_iter().zip([root.id, rider, root.id]) {
            item.card = card;
            item.carried_by = Some(carrier);
            spawn_one(&mut world, NewEntity::Artifact(item)).unwrap();
        }
        banish_unit(&mut world, root.id.try_into().unwrap(), true).unwrap();
        assert!(world.unit_index(root.id).is_none() && world.unit_index(rider).is_none());
        assert_eq!(world.units[world.unit_index(nested).unwrap()].carried_by, None);
        assert_eq!(world.artifacts.len(), 1);
        assert_eq!((world.artifacts[0].card, world.artifacts[0].carried_by), (cards[1], None));
        assert_eq!(&world.players[0].banished.as_slice()[..2], &[cards[2], cards[0]]);
    }

    #[test]
    fn banishment_checks_riders_stolen_spells_before_removing_cargo() {
        use crate::catalog::pith_imp::StolenSpell;

        let (mut world, root, mut artifact) = fixture();
        let imp = summon_token_at(&mut world, "Pith Imp", 0, 3, Region::Surface).unwrap();
        let imp_slot = world.unit_index(imp).unwrap();
        world.units[imp_slot].carried_by = Some(root.id);
        artifact.carried_by = Some(root.id);
        spawn_one(&mut world, NewEntity::Artifact(artifact)).unwrap();
        world.pith_spells.push(StolenSpell {
            imp,
            owner: 2,
            card: card_by_name("Zap!").unwrap(),
        });
        let before = format!("{world:?}");
        assert!(matches!(
            banish_unit(&mut world, root.id.try_into().unwrap(), true),
            Err(RemoveFault::InvalidWorld(InvariantError::Bounds(_)))
        ));
        assert_eq!(format!("{world:?}"), before);
    }
}
