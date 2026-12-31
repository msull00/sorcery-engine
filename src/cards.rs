//! Static card definitions, typed CardId(u16), Elements, Thresholds, and Keyword bitflags.

pub use crate::catalog::marked_document::{CardMark, MarkError};
#[cfg(feature = "catalogue")]
pub use crate::catalogue::{Card, Catalogue, Printing, Ruling, RulingExample, catalogue};
use crate::generated_cards::CARDS;
/// Catalogue-resolved identities for explicit targets of other cards.
pub use crate::generated_rule_permissions::named;

#[path = "generated/unit_casting.rs"]
mod printed_casting;

/// Catalog equality remains independent of physical state. Only archive
/// recovery and deck construction inspect the corresponding copy metadata.
#[derive(Clone, Copy)]
pub struct CardRef(pub u16, pub(crate) u16, pub(crate) u8);
pub type CardId = CardRef;

/// Construct an unchecked identity for trusted catalogue data.
/// Use `CardId::try_from` for external indices.
#[allow(non_snake_case)]
pub const fn CardId(id: u16) -> CardRef {
    CardRef(id, 0, 0)
}

/// An index outside this build's catalogue. The original input is retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownCardId(pub usize);

impl std::fmt::Display for UnknownCardId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Unknown card ID {}", self.0)
    }
}

impl std::error::Error for UnknownCardId {}

impl TryFrom<usize> for CardId {
    type Error = UnknownCardId;

    fn try_from(index: usize) -> Result<Self, Self::Error> {
        CARDS.get(index).map(|def| CardId(def.id)).ok_or(UnknownCardId(index))
    }
}

impl TryFrom<u16> for CardId {
    type Error = UnknownCardId;

    fn try_from(id: u16) -> Result<Self, Self::Error> {
        Self::try_from(usize::from(id))
    }
}

/// A name this build's catalogue cannot resolve, including one with an invalid
/// pre-game mark. The original input is retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownCardName(pub String);

impl std::fmt::Display for UnknownCardName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "No card matches {:?}", self.0)
    }
}

impl std::error::Error for UnknownCardName {}

/// Shows the registered name, such as `Treasure Map [X=A1]`. For a valid card
/// [CardId::from_name] reads it back.
impl std::fmt::Display for CardRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.registered().fmt(f)
    }
}

/// Shows the index and name, then any runtime serial and raw mark.
impl std::fmt::Debug for CardRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CardId({}, {:?}", self.0, self.name())?;
        if self.1 != 0 {
            write!(f, ", serial: {}", self.1)?;
        }
        if self.2 != 0 {
            write!(f, ", mark: {}", self.2)?;
        }
        f.write_str(")")
    }
}

impl PartialEq for CardRef {
    fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
}
impl Eq for CardRef {}
impl std::hash::Hash for CardRef {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) { self.0.hash(state); }
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for CardRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.1 == 0 && self.2 == 0 {
            serializer.serialize_u16(self.0)
        } else {
            serde::Serialize::serialize(&(self.0, self.1, self.2), serializer)
        }
    }
}

#[cfg(feature = "ecs-replay")]
impl<'de> serde::Deserialize<'de> for CardRef {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Wire { Plain(u16), Copy(u16, u16, u8) }
        match <Wire as serde::Deserialize>::deserialize(d)? {
            Wire::Plain(id) => Ok(CardId(id)),
            Wire::Copy(id, serial, mark) if usize::from(mark) <= crate::grid::NUM_SQUARES => Ok(CardRef(id, serial, mark)),
            _ => Err(serde::de::Error::custom("invalid card mark")),
        }
    }
}

impl CardId {
    /// As [card_by_name], with an error that names the unknown card.
    pub fn from_name(name: &str) -> Result<Self, UnknownCardName> {
        card_by_name(name).ok_or_else(|| UnknownCardName(name.to_owned()))
    }

    /// Printed name without any pre-game mark, or `Unknown card` for an
    /// out-of-range index. Display includes the mark.
    pub fn name(self) -> &'static str {
        self.try_def().map_or("Unknown card", |def| def.name)
    }

    /// Printed capability only. Use an observation for current visibility,
    /// which also depends on control, movement and ability suppression.
    pub fn reveals_hand_in_movement_range(self) -> bool {
        matches!(self.encounter_rule(), Some(crate::generated_rule_permissions::EncounterRule::RevealHandInMovementRange))
    }

    /// Resolve an unchecked identity without panicking on an unknown index.
    pub fn try_def(self) -> Option<&'static CardDef> {
        CARDS.get(usize::from(self.0))
    }

    /// Resolve a known catalogue identity. Panics for an out-of-range index.
    #[inline(always)]
    pub fn def(self) -> &'static CardDef {
        &CARDS[self.0 as usize]
    }

    pub(crate) fn permits_spell(self, spell: CardId) -> bool {
        printed_casting::allows_spell(self, spell.def())
            && crate::catalog::artifacts_avatars::permits_spell(self, spell.def())
    }

    pub(crate) fn elemental_bearer_spellcaster(self) -> Option<Element> {
        crate::generated_cards::elemental_bearer_spellcaster(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "catalogue", derive(serde::Serialize))]
pub enum CardType {
    Avatar,
    Site,
    Minion,
    Magic,
    Artifact,
    Aura,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "catalogue", derive(serde::Serialize))]
pub enum Rarity {
    Ordinary,
    Exceptional,
    Elite,
    Unique,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Elements(pub u8);

impl Elements {
    pub const AIR: u8 = 1 << 0;
    pub const EARTH: u8 = 1 << 1;
    pub const FIRE: u8 = 1 << 2;
    pub const WATER: u8 = 1 << 3;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize, serde::Deserialize))]
pub enum Element {
    Air,
    Earth,
    Fire,
    Water,
}

impl Element {
    pub const ALL: [Self; 4] = [Self::Air, Self::Earth, Self::Fire, Self::Water];

    pub fn name(self) -> &'static str {
        match self {
            Self::Air => "Air",
            Self::Earth => "Earth",
            Self::Fire => "Fire",
            Self::Water => "Water",
        }
    }

    pub(crate) fn add_affinity(self, affinity: &mut Thresholds) {
        let amount = match self {
            Self::Air => &mut affinity.air,
            Self::Earth => &mut affinity.earth,
            Self::Fire => &mut affinity.fire,
            Self::Water => &mut affinity.water,
        };
        *amount = amount.saturating_add(1);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    any(feature = "ecs-replay", feature = "catalogue"),
    derive(serde::Serialize)
)]
pub struct Thresholds {
    pub air: u8,
    pub earth: u8,
    pub fire: u8,
    pub water: u8,
}

impl Thresholds {
    pub(crate) fn requires(self, element: Element) -> bool {
        match element {
            Element::Air => self.air > 0,
            Element::Earth => self.earth > 0,
            Element::Fire => self.fire > 0,
            Element::Water => self.water > 0,
        }
    }

    #[inline(always)]
    pub fn add(&mut self, other: Thresholds) {
        self.air = self.air.saturating_add(other.air);
        self.earth = self.earth.saturating_add(other.earth);
        self.fire = self.fire.saturating_add(other.fire);
        self.water = self.water.saturating_add(other.water);
    }

    #[inline(always)]
    pub fn meets(self, req: Thresholds) -> bool {
        self.air >= req.air
            && self.earth >= req.earth
            && self.fire >= req.fire
            && self.water >= req.water
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub struct Keywords(pub u32);

/// Initial assignments for a newly constructed minion, before entry modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryMarks {
    pub stealth: bool,
    pub ward: bool,
}

impl Keywords {
    /// The compiler and unit constructor use the same printed mark mapping.
    pub const fn entry_marks(self) -> EntryMarks {
        EntryMarks {
            stealth: self.has(Self::STEALTH),
            ward: self.has(Self::WARD),
        }
    }


    pub const AIRBORNE: u32 = 1 << 0;
    pub const BURROWING: u32 = 1 << 1;
    pub const SUBMERGE: u32 = 1 << 2;
    pub const VOIDWALK: u32 = 1 << 3;
    pub const CHARGE: u32 = 1 << 4;
    pub const IMMOBILE: u32 = 1 << 5;
    pub const LETHAL: u32 = 1 << 6;
    pub const STEALTH: u32 = 1 << 7;
    pub const WARD: u32 = 1 << 8;
    pub const STRIKE_FIRST: u32 = 1 << 9;
    pub const LANCE: u32 = 1 << 10;
    pub const SPELLCASTER: u32 = 1 << 11;
    pub const WATERBOUND: u32 = 1 << 12;
    pub const LANDBOUND: u32 = 1 << 13;
    pub const EVIL: u32 = 1 << 14;
    pub const MAGIC_PROTECTED: u32 = 1 << 15;
    pub const AUTOMATON: u32 = 1 << 16;
    pub const CANT_DROP: u32 = 1 << 17;
    pub const UNIT_CANT_DROP: u32 = 1 << 18;
    pub const BLOCKS_CARRYING_HERE: u32 = 1 << 19;
    pub const AURA_PREVENTS_DROP: u32 = 1 << 20;
    pub const STEALS_CARRIED: u32 = 1 << 21;
    pub const CARRIES_ALLIED_MINIONS: u32 = 1 << 22;
    pub const IMMUNE_TO_FORCED_MOVEMENT: u32 = 1 << 23;
    pub const BEARER_TRUESIGHT: u32 = 1 << 24;
    pub const CANNOT_ATTACK_SITES: u32 = 1 << 25;
    pub const CANNOT_DEFEND: u32 = 1 << 26;
    pub const CANNOT_MOVE_TO_DEFEND: u32 = 1 << 27;
    pub const CANNOT_BE_DEFENDED: u32 = 1 << 28;
    pub const CANNOT_INTERCEPT: u32 = 1 << 29;
    pub const CARRIES_ONE_ALLY: u32 = 1 << 30;
    pub const CANNOT_BE_DISABLED: u32 = 1 << 31;

    #[inline(always)]
    pub const fn has(self, flag: u32) -> bool {
        (self.0 & flag) != 0
    }

    #[inline(always)]
    pub const fn union(self, other: Keywords) -> Keywords {
        Keywords(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CardDef {
    pub id: u16,
    pub name: &'static str,
    pub card_type: CardType,
    pub rarity: Rarity,
    pub cost: Option<u8>,
    pub attack: Option<i8>,
    pub defence: Option<i8>,
    pub life: Option<i8>,
    pub elements: Elements,
    pub thresholds: Thresholds,
    pub keywords: Keywords,
    pub movement: u8,
    pub ranged: u8,
    pub is_water_site: bool,
    pub is_token: bool,
    pub is_monument: bool,
    pub sets: &'static [&'static str],
}

impl CardDef {
    /// Automatons are artifacts that are minions. They are cast and enter as minions.
    pub fn cast_type(&self) -> CardType {
        if self.card_type == CardType::Artifact && self.keywords.has(Keywords::AUTOMATON) {
            CardType::Minion
        } else {
            self.card_type
        }
    }
}

/// Find a card by its printed name, ignoring ASCII case. Accepts a pre-game mark,
/// for example `Treasure Map [X=A1]`. Use [CardId::from_name] to report a failure.
pub fn card_by_name(name: &str) -> Option<CardId> {
    if let Some((base, label)) = name.strip_suffix(']').and_then(|s| s.rsplit_once(" [X=")) {
        let def = CARDS.iter().find(|c| c.name.eq_ignore_ascii_case(base))?;
        let bytes: [u8; 2] = label.as_bytes().try_into().ok()?;
        return CardId(def.id).with_mark(CardMark::try_from(bytes).ok()?).ok();
    }
    CARDS
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(name))
        .map(|c| CardId(c.id))
}
