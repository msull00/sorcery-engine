//! Checked identities and coordinates for the ECS-facing world interface.

use crate::cards::CardId;
use crate::damage::prevention::PreventionKind;
use crate::generated_cards::CARDS;
use crate::grid::{ALL_SQUARES_MASK, NUM_SQUARES, Region};
use crate::stackvec::StackVec;
use crate::state::{
    ARTIFACT_CAPACITY, AURA_CAPACITY, Artifact, Aura, PlayerId, Site, UNIT_CAPACITY, Unit,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Failed conversion from a raw integer into a checked engine value.
pub struct OutOfBounds {
    /// Name of the requested type.
    pub kind: &'static str,
    /// Original integer supplied by the caller.
    pub value: u32,
}

impl std::fmt::Display for OutOfBounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is outside the range for {}", self.value, self.kind)
    }
}

impl std::error::Error for OutOfBounds {}

macro_rules! checked {
    ($name:ident, $raw:ty, $valid:expr) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        #[doc = concat!("Checked ", stringify!($name), " value. Construct with TryFrom and recover the raw value with From.")]
        pub struct $name($raw);

        impl TryFrom<$raw> for $name {
            type Error = OutOfBounds;

            fn try_from(value: $raw) -> Result<Self, Self::Error> {
                if ($valid)(value) {
                    Ok(Self(value))
                } else {
                    Err(OutOfBounds {
                        kind: stringify!($name),
                        value: u32::from(value),
                    })
                }
            }
        }

        impl From<$name> for $raw {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

checked!(Player, u8, |value| value < 2);

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Player {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let index = <u8 as serde::Deserialize>::deserialize(deserializer)?;
        Self::try_from(index).map_err(serde::de::Error::custom)
    }
}

/// Shows the seat index, `0` or `1`.
impl std::fmt::Display for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Position in every per-seat array, such as [crate::state::GameState]'s `players`.
impl From<Player> for usize {
    fn from(player: Player) -> Self {
        player.0.into()
    }
}

impl Player {
    /// The player in seat zero, index 0 in every per-seat array.
    pub const P0: Self = Self(0);
    /// The player in seat one, index 1 in every per-seat array.
    pub const P1: Self = Self(1);

    /// Name a seat that the engine already checked.
    pub(crate) fn seated(index: PlayerId) -> Self {
        Self::try_from(index).expect("checked seat")
    }

    /// The other player.
    pub const fn opponent(self) -> Self {
        Self(1 - self.0)
    }
}

checked!(Square, u8, |value| usize::from(value) < NUM_SQUARES);
checked!(Mask, u32, |value| value & !ALL_SQUARES_MASK == 0);
checked!(EntityId, u16, |value| value != 0);
checked!(CatalogId, u16, |value| usize::from(value) < CARDS.len());

impl From<CatalogId> for CardId {
    fn from(value: CatalogId) -> Self {
        CardId(value.0)
    }
}

impl TryFrom<CardId> for CatalogId {
    type Error = OutOfBounds;

    fn try_from(value: CardId) -> Result<Self, Self::Error> {
        Self::try_from(value.0)
    }
}

macro_rules! entity_kind {
    ($name:ident) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize))]
        pub struct $name(EntityId);

        impl TryFrom<u16> for $name {
            type Error = OutOfBounds;

            fn try_from(value: u16) -> Result<Self, Self::Error> {
                EntityId::try_from(value).map(Self)
            }
        }

        impl From<$name> for EntityId {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl From<$name> for u16 {
            fn from(value: $name) -> Self {
                value.0.into()
            }
        }
    };
}

entity_kind!(UnitId);
entity_kind!(ArtifactId);
entity_kind!(AuraId);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Location {
    pub square: Square,
    pub region: Region,
}

impl TryFrom<crate::grid::Loc> for Location {
    type Error = OutOfBounds;

    fn try_from(value: crate::grid::Loc) -> Result<Self, Self::Error> {
        Ok(Self {
            square: Square::try_from(value.sq)?,
            region: value.region,
        })
    }
}

impl From<Location> for crate::grid::Loc {
    fn from(value: Location) -> Self {
        Self {
            sq: value.square.into(),
            region: value.region,
        }
    }
}

/// Ordered, bounded component pools for one branch. Slots are valid only
/// until structural mutation. Identity survives compaction and changes of form.
/// Sites use the grid and their entry stamp instead of the mobile ID allocator.
#[derive(Debug)]
pub struct Realm {
    pub next_id: u16,
    /// Override an existing controller without changing who bears a relic
    /// or erasing the control to restore when the effect ends.
    pub(crate) owner_control: bool,
    pub sites: [Option<Site>; NUM_SQUARES],
    pub units: StackVec<Unit, UNIT_CAPACITY>,
    redirects: Vec<(u16, [u16; 2])>,
    prevention: Vec<(u16, PreventionUsage)>,
    pub(crate) stitches: crate::catalog::stitch::Stitches,
    pub artifacts: StackVec<Artifact, ARTIFACT_CAPACITY>,
    pub(crate) artifact_counters: Vec<(u16, u8)>,
    pub(crate) artifact_copies: Vec<u16>,
    /// The printed cards of artifacts that entered as copies.
    pub(crate) artifact_originals: Vec<(u16, CardId)>,
    pub(crate) animated_artifacts: Vec<crate::ecs::animation::Form>,
    /// Saved when a bearer first replaces the conjurer in Artifact::controller.
    pub(crate) artifact_conjurers: Vec<(u16, PlayerId)>,
    pub(crate) artifact_entry_turns: Vec<(u16, u16)>,
    pub(crate) copied_tokens: Vec<u16>,
    pub auras: StackVec<Aura, AURA_CAPACITY>,
    pub(crate) aura_turn_counters: Vec<(u16, u8)>,
    /// Only deanimated auras. An animated aura keeps its tap on the unit row.
    pub(crate) tapped_auras: Vec<u16>,
}

// Replay and archives expose the same logical units regardless of storage.
#[cfg(feature = "serde")]
impl serde::Serialize for Realm {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let Self {
            next_id, owner_control, sites, units: _, stitches: _, redirects: _, prevention: _, artifacts, artifact_counters, artifact_copies, artifact_originals,
            animated_artifacts, artifact_conjurers, artifact_entry_turns, copied_tokens,
            auras, aura_turn_counters, tapped_auras,
        } = self;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("next_id", next_id)?;
        if *owner_control {
            map.serialize_entry("owner_control", owner_control)?;
        }
        map.serialize_entry("sites", sites)?;
        map.serialize_entry("units", &ReplayUnits(self))?;
        map.serialize_entry("artifacts", artifacts)?;
        if !artifact_counters.is_empty() {
            map.serialize_entry("artifact_counters", artifact_counters)?;
        }
        if !artifact_copies.is_empty() {
            map.serialize_entry("artifact_copies", artifact_copies)?;
        }
        if !artifact_originals.is_empty() {
            map.serialize_entry("artifact_originals", artifact_originals)?;
        }
        if !animated_artifacts.is_empty() {
            map.serialize_entry("animated_artifacts", animated_artifacts)?;
        }
        if !artifact_conjurers.is_empty() {
            map.serialize_entry("artifact_conjurers", artifact_conjurers)?;
        }
        if !artifact_entry_turns.is_empty() {
            map.serialize_entry("artifact_entry_turns", artifact_entry_turns)?;
        }
        if !copied_tokens.is_empty() {
            map.serialize_entry("copied_tokens", copied_tokens)?;
        }
        map.serialize_entry("auras", auras)?;
        if !aura_turn_counters.is_empty() {
            map.serialize_entry("aura_turn_counters", aura_turn_counters)?;
        }
        if !tapped_auras.is_empty() {
            map.serialize_entry("tapped_auras", tapped_auras)?;
        }
        map.end()
    }
}

impl Default for Realm {
    fn default() -> Self {
        Self {
            next_id: 1,
            owner_control: false,
            sites: [None; NUM_SQUARES],
            units: StackVec::new(),
            redirects: Vec::new(),
            prevention: Vec::new(),
            stitches: Default::default(),
            artifacts: StackVec::new(),
            auras: StackVec::new(),
            artifact_counters: Vec::new(),
            artifact_copies: Vec::new(),
            artifact_originals: Vec::new(),
            animated_artifacts: Vec::new(),
            artifact_conjurers: Vec::new(),
            artifact_entry_turns: Vec::new(),
            copied_tokens: Vec::new(),
            aura_turn_counters: Vec::new(),
            tapped_auras: Vec::new(),
        }
    }
}

impl Clone for Realm {
    fn clone(&self) -> Self {
        let mut copy = Self::default();
        copy.clone_from(self);
        copy
    }

    #[inline]
    fn clone_from(&mut self, source: &Self) {
        self.next_id = source.next_id;
        self.owner_control = source.owner_control;
        self.sites = source.sites;
        self.units.clone_from(&source.units);
        self.redirects.clone_from(&source.redirects);
        self.prevention.clone_from(&source.prevention);
        self.stitches.clone_from(&source.stitches);
        self.artifacts.clone_from(&source.artifacts);
        self.artifact_counters.clone_from(&source.artifact_counters);
        self.artifact_copies.clone_from(&source.artifact_copies);
        self.artifact_originals.clone_from(&source.artifact_originals);
        self.animated_artifacts
            .clone_from(&source.animated_artifacts);
        self.artifact_conjurers.clone_from(&source.artifact_conjurers);
        self.artifact_entry_turns
            .clone_from(&source.artifact_entry_turns);
        self.copied_tokens.clone_from(&source.copied_tokens);
        self.auras.clone_from(&source.auras);
        self.aura_turn_counters
            .clone_from(&source.aura_turn_counters);
        self.tapped_auras.clone_from(&source.tapped_auras);
    }
}

impl Realm {
    pub(crate) fn artifact_original(&self, id: u16) -> Option<CardId> {
        self.artifact_originals.iter().find_map(|&(copy, card)| (copy == id).then_some(card))
    }

    /// The card that changes zones when this artifact leaves the realm.
    pub(crate) fn artifact_physical_card(&self, artifact: &Artifact) -> CardId {
        self.artifact_original(artifact.id).unwrap_or(artifact.card)
    }
}

/// Each entity has one primary row. While animated, a unit owns location
/// and control. The retained aura or artifact form supplies extra abilities.
#[derive(Clone, Copy, Debug)]
pub enum Entity<'a> {
    Unit(&'a Unit),
    Artifact(&'a Artifact),
    Aura(&'a Aura),
}

impl Entity<'_> {
    pub fn id(self) -> u16 {
        match self {
            Self::Unit(u) => u.id,
            Self::Artifact(a) => a.id,
            Self::Aura(a) => a.id,
        }
    }

    pub fn owner(self) -> PlayerId {
        match self {
            Self::Unit(u) => u.owner,
            Self::Artifact(a) => a.owner,
            Self::Aura(a) => a.owner,
        }
    }

    pub fn card(self) -> CardId {
        match self {
            Self::Unit(u) => u.card,
            Self::Artifact(a) => a.card,
            Self::Aura(a) => a.card,
        }
    }

    pub fn squares(self) -> u32 {
        match self {
            Self::Unit(u) => super::geometry::occupied_squares(u),
            Self::Artifact(a) => crate::grid::bit(a.sq),
            Self::Aura(a) => a.sq_mask,
        }
    }

    pub fn carrier(self) -> Option<u16> {
        match self {
            Self::Unit(u) => u.carried_by,
            Self::Artifact(a) => a.carried_by,
            Self::Aura(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct PreventionUsage {
    #[cfg_attr(feature = "serde", serde(rename = "turtle_prevented_turn"))]
    printed: Option<u16>,
    #[cfg_attr(feature = "serde", serde(rename = "plate_prevented_turn", skip_serializing_if = "Option::is_none"))]
    bearer: Option<u16>,
}

// Stream borrowed rows so replay retains the old field names and null policy.
#[cfg(feature = "serde")]
struct ReplayUnits<'a>(&'a Realm);

#[cfg(feature = "serde")]
impl serde::Serialize for ReplayUnits<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let realm = self.0;
        if realm.stitches.is_empty() && realm.redirects.is_empty() && realm.prevention.is_empty() {
            return serializer.collect_seq(realm.units.iter().map(|unit| ArchivedUnit {
                unit, parts: None, faith_grants: None, prevention: PreventionUsage::default(),
            }));
        }
        serializer.collect_seq(realm.units.iter().map(|unit| realm.unit_row(unit.id, unit)))
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct ArchivedUnit<T = Unit> {
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub unit: T,
    #[cfg_attr(feature = "serde", serde(flatten))]
    prevention: PreventionUsage,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub parts: Option<crate::catalog::stitch::Parts>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub faith_grants: Option<[u16; 2]>,
}

impl Realm {
    // Counts are per caster. Each copy can redirect once per hit, and all
    // copies from the same caster expire together at that player's next turn.
    pub(crate) fn redirect_counts(&self, id: u16) -> Option<[u16; 2]> {
        self.redirects.iter().find(|(host, _)| *host == id).map(|(_, counts)| *counts)
    }

    pub(crate) fn grant_redirect(&mut self, id: u16, caster: PlayerId) {
        let seat = usize::from(caster);
        if let Some((_, counts)) = self.redirects.iter_mut().find(|(host, _)| *host == id) {
            counts[seat] = counts[seat].saturating_add(1);
        } else {
            let mut counts = [0; 2];
            counts[seat] = 1;
            self.redirects.push((id, counts));
        }
    }

    pub(crate) fn expire_redirects(&mut self, caster: PlayerId) {
        self.redirects.retain_mut(|(_, counts)| {
            counts[usize::from(caster)] = 0;
            *counts != [0; 2]
        });
    }

    fn usage(&self, id: u16) -> PreventionUsage {
        self.prevention.iter().find(|(host, _)| *host == id).map(|(_, used)| *used).unwrap_or_default()
    }

    pub(crate) fn prevention_used(&self, id: u16, kind: PreventionKind, turn: u16) -> bool {
        let used = self.usage(id);
        Some(turn) == match kind {
            PreventionKind::Printed => used.printed,
            PreventionKind::Bearer => used.bearer,
        }
    }

    pub(crate) fn spend_prevention(&mut self, id: u16, kind: PreventionKind, turn: u16) {
        let used = if let Some((_, used)) = self.prevention.iter_mut().find(|(host, _)| *host == id) {
            used
        } else {
            self.prevention.push((id, PreventionUsage::default()));
            &mut self.prevention.last_mut().unwrap().1
        };
        match kind {
            PreventionKind::Printed => used.printed = Some(turn),
            PreventionKind::Bearer => used.bearer = Some(turn),
        }
    }

    fn unit_row<T>(&self, id: u16, unit: T) -> ArchivedUnit<T> {
        ArchivedUnit {
            unit,
            prevention: self.usage(id),
            parts: self.stitches.get(id).cloned(),
            faith_grants: self.redirect_counts(id),
        }
    }

    pub(crate) fn archive_units(&self) -> Vec<ArchivedUnit> {
        self.units.iter().map(|&unit| self.unit_row(unit.id, unit)).collect()
    }

    pub(crate) fn remove_unit_components(&mut self, id: u16) {
        self.stitches.remove(id);
        self.prevention.retain(|(host, _)| *host != id);
        self.redirects.retain(|(host, _)| *host != id);
    }

    pub(crate) fn restore_unit_components(&mut self, row: ArchivedUnit) {
        let id = row.unit.id;
        self.stitches.restore(id, row.parts);
        self.prevention.retain(|(host, _)| *host != id);
        if row.prevention != PreventionUsage::default() {
            self.prevention.push((id, row.prevention));
        }
        self.redirects.retain(|(host, _)| *host != id);
        if let Some(counts) = row.faith_grants {
            self.redirects.push((id, counts));
        }
    }

    #[inline]
    pub fn unit_index(&self, id: u16) -> Option<usize> {
        self.units.iter().position(|u| u.id == id)
    }

    #[inline]
    pub(crate) fn live_unit(&self, id: u16) -> Option<Unit> {
        self.units.iter().find(|unit| unit.id == id && unit.is_alive()).copied()
    }

    #[inline]
    pub fn alloc_id(&mut self) -> u16 {
        let id = self.next_id;
        assert_ne!(id, 0, "entity IDs exhausted");
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// Each animated artifact needs its row back when the effect ends.
    /// Restoring an existing identity does not allocate a new entity ID.
    pub(crate) fn remaining_artifact_slots(&self) -> usize {
        self.artifacts.remaining_capacity().saturating_sub(self.animated_artifacts.len())
    }

    pub(crate) fn remaining_unit_slots(&self) -> usize {
        if self.next_id == 0 {
            return 0;
        }
        self.units
            .remaining_capacity()
            .min(usize::from(u16::MAX - self.next_id) + 1)
    }

    pub(crate) fn set_bearer_controller(&mut self, slot: usize, player: PlayerId) {
        let item = &mut self.artifacts[slot];
        if item.controller != player
            && !self.artifact_conjurers.iter().any(|&(id, _)| id == item.id)
        {
            self.artifact_conjurers.push((item.id, item.controller));
        }
        item.controller = player;
    }

    pub(crate) fn artifact_controller(&self, artifact: &Artifact) -> Option<PlayerId> {
        self.artifact_controller_with(artifact, |unit| unit.controller)
    }

    /// Power modifiers read the bearer before power-dependent control
    /// changes. The owner override and dropped-item rule hold at either point.
    pub(crate) fn artifact_controller_with(
        &self, artifact: &Artifact, bearer_controller: impl FnOnce(&Unit) -> PlayerId,
    ) -> Option<PlayerId> {
        let controller = match artifact.carried_by {
            Some(bearer) => bearer_controller(&self.units[self.unit_index(bearer)?]),
            None if artifact.card.def().is_monument => artifact.controller,
            None => return None,
        };
        Some(if self.owner_control { artifact.owner } else { controller })
    }

    pub(crate) fn unanimated_aura_controller(&self, aura: &Aura) -> PlayerId {
        if self.owner_control { aura.owner } else { aura.unanimated_controller() }
    }

    pub fn aura_is_tapped(&self, aura: &Aura) -> bool {
        aura.animation.and_then(|_| self.unit_index(aura.id))
            .map_or_else(|| self.tapped_auras.contains(&aura.id), |i| self.units[i].tapped)
    }

    pub(crate) fn take_aura_tap(&mut self, id: u16) -> bool {
        let Some(index) = self.tapped_auras.iter().position(|&a| a == id) else { return false };
        self.tapped_auras.remove(index);
        true
    }

    pub(crate) fn untap_auras(&mut self, player: PlayerId) {
        if self.tapped_auras.is_empty() { return; }
        for aura in &self.auras {
            if self.unanimated_aura_controller(aura) == player {
                self.tapped_auras.retain(|&id| id != aura.id);
            }
        }
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity<'_>> {
        self.units
            .iter()
            .map(Entity::Unit)
            .chain(self.artifacts.iter().map(Entity::Artifact))
            .chain(
                self.auras
                    .iter()
                    .filter(|a| a.animation.is_none())
                    .map(Entity::Aura),
            )
    }

    pub fn entity(&self, id: EntityId) -> Option<Entity<'_>> {
        self.entities().find(|entity| entity.id() == id.0)
    }

    pub fn controller(&self, id: EntityId) -> Option<PlayerId> {
        match self.entity(id)? {
            Entity::Unit(u) => Some(u.controller),
            Entity::Artifact(a) => self.artifact_controller(a),
            Entity::Aura(a) => Some(self.unanimated_aura_controller(a)),
        }
    }

    /// Include eligible passengers transitively. Both masks use current unit slots.
    pub(crate) fn with_riders(&self, selected: u64, eligible: u64) -> u64 {
        let mut moving = selected & eligible;
        if moving == 0 {
            return 0;
        }
        loop {
            let mut carried = 0;
            for (index, unit) in self.units.iter().enumerate() {
                if let Some(carrier) = unit.bearer().and_then(|id| self.unit_index(id))
                    && moving & (1u64 << carrier) != 0
                {
                    carried |= 1u64 << index;
                }
            }
            let next = moving | (carried & eligible);
            if next == moving {
                return moving;
            }
            moving = next;
        }
    }

    pub(crate) fn rider_slots(&self, id: u16) -> impl Iterator<Item = (usize, &Unit)> {
        self.units.iter().enumerate().filter(move |(_, u)| u.bearer() == Some(id))
    }

    pub(crate) fn riders_of(&self, id: u16) -> impl Iterator<Item = &Unit> {
        self.rider_slots(id).map(|(_, unit)| unit)
    }

    pub(crate) fn has_cargo(&self, id: u16) -> bool {
        self.riders_of(id).next().is_some() || self.equipment_of(id).next().is_some()
    }

    pub(crate) fn equipment_slots(&self, id: u16) -> impl DoubleEndedIterator<Item = (usize, &Artifact)> {
        self.artifacts.iter().enumerate().filter(move |(_, a)| a.carried_by == Some(id))
    }

    pub(crate) fn equipment_of(&self, id: u16) -> impl Iterator<Item = &Artifact> {
        self.equipment_slots(id).map(|(_, artifact)| artifact)
    }

    /// Drop direct children only. Their own cargo stays attached.
    pub(crate) fn release_cargo(&mut self, id: u16, keep: impl Fn(u8, Region) -> bool) {
        for u in &mut self.units {
            if u.carried_by == Some(id) && !keep(u.sq, u.region) {
                u.carried_by = None;
            }
        }
        for a in &mut self.artifacts {
            if a.carried_by == Some(id) && !keep(a.sq, a.region) {
                a.carried_by = None;
            }
        }
    }
}
