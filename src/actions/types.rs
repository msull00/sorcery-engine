//! Player decisions exchanged by the action enumerator and rules executor.
//! Card declarations select effects and costs. An action records the inputs
//! the acting seat supplies for the current offer.
use crate::cards::{CardId, Element};
use crate::grid::{Border, Loc, Region};
use crate::movement::MovePath;
use crate::state::PlayerId;

pub use super::order::SlotOrder;
pub use super::picks::Picks;
pub use crate::catalog::rift::RiftDirection;
pub use crate::combat::AttackTarget;
pub use crate::damage::prevention::{DamagePrevention, PreventionKind};
pub use crate::damage::modify::DamageModifier;
pub use crate::damage::redirect::DamageRedirect;
pub use crate::grid::CardinalDirection;
pub use crate::traps::flight::FlightPath;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum DeckChoice {
    Spellbook,
    Atlas,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum OptionalEffect {
    /// Move the eligible group toward a site, then choose individual paths as needed.
    PullTowardSite { sq: u8 },
    /// Take over the current effect and cast a fresh copy.
    CopySpell,
    /// Resolve or decline a triggered ability of a unit in the realm.
    Trigger { source_id: u16 },
}

/// The pending effect offering optional damage. A projectile already has
/// an impact in flight. A unit ability identifies the unit that triggered it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum DamageOrigin {
    Projectile,
    Unit(u16),
}

/// One payment decision in a cast declaration. The active effect also offers
/// eligible unit, artifact and cemetery selections through their shared actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum CostChoice {
    /// Pay the stated life cost instead of choosing another required offering.
    PayLife { amount: u16 },
    /// Select a card from the acting seat's hand as an offering.
    OfferHand { hand_idx: usize },
    /// Replace the printed mana cost with a random discard.
    DiscardRandom,
    /// Complete the current declaration with its chosen targets and costs.
    Finish,
}

/// A choice over the public realm. Masks identify board squares, never storage slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SiteSelection {
    /// Select exactly the set of squares whose bits are set.
    Subset(u32),
    /// Destination indices for each source in the two-by-two area ordered
    /// by anchor, east, north and northeast.
    Permutation { anchor: u8, order: SlotOrder },
}

/// A placement offered by the active effect. Hand and cemetery indices refer
/// to the acting seat's cards and distinguish equal copies in the same pile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "OfferedPlacement"))]
pub enum Placement {
    /// The rule determines the region. The player chooses the anchor square.
    Hand { hand_idx: usize, sq: u8 },
    /// The rule fixes the square. The player chooses a legal entry region.
    Cemetery { index: usize, region: Region },
    /// Place a copy of the selected artifact in the realm.
    ArtifactCopy { artifact_id: u16, dest: Loc, facing: Option<CardinalDirection> },
    /// Orient a footprint selected earlier in the resolution.
    Footprint { dest: Loc, rotation: FootprintRotation },
    /// Choose the occupied location to move and its destination.
    Unit { unit_id: u16, from: Loc, to: UnitPlacementTarget },
}

/// An oversized unit can enter a carrier at a chosen angle or step toward a
/// site. Each case retains the identity of the effect's anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum UnitPlacementTarget {
    Carrier { artifact_id: u16, rotation: Option<FootprintRotation> },
    TowardSite { sq: u8, dest: Loc },
}

/// A physical occurrence in a public cemetery. The index is relative to this
/// owner's pile in the decision's current revision, including duplicate cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct CemeteryCard {
    pub owner: PlayerId,
    pub index: usize,
}

/// An eligible search result. A spellbook pick never contains a deck position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SearchPick {
    Hand(usize),
    Cemetery(CemeteryCard),
    /// Equivalent copies collapse to one result when the deck will be shuffled.
    Spellbook(CardId),
    /// An ordered segment keeps the other cards in sequence. Distinguish
    /// copies by their zero-based occurrence among matching cards only.
    SpellbookOccurrence { card: CardId, occurrence: u8 },
    /// A collection look exposes the current occurrence and its catalogue identity.
    Collection { owner: PlayerId, index: usize, card: CardId },
}

/// Permission used to cast the top spell. An artifact grants a location
/// and a private look, so that route needs no card identity in the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum TopCast {
    Card(CardId),
    AtArtifact { artifact_id: u16 },
}

/// Zone supplying the physical card for an explicit cast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum CastSource {
    Document { artifact_id: u16, owner: PlayerId, index: usize },
    Hand(usize),
    Cemetery(usize),
    /// A card selected during a pending collection cast.
    Collection(CardId),
    /// Banish this physical occurrence to cast a temporary copy.
    BanishForCopy { owner: PlayerId, index: usize },
    Stolen(usize),
    Private(usize),
    Plundered(usize),
    SpellbookTop(TopCast),
}

/// The active spell prompt determines the legal declarations. Keeping a
/// previous declaration is distinct from making a new, untargeted cast.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum CastDeclaration {
    KeepTargets,
    New { origin: Option<Loc>, target: CastTarget },
}

/// A caster bound before a spell is revealed. Unit and artifact casters use
/// their realm entity ID. A site caster uses its square.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Spellcaster {
    Entity(u16),
    #[cfg_attr(feature = "serde", serde(alias = "River"))]
    Site(u8),
}

/// Independent choices made when declaring a minion. The rules supply the
/// available replacements, their prices and the squares marked at setup.
/// Both choices may be used together. Neither alters the physical source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct MinionCost {
    /// Apply the caster's alternate base cost and threshold permission.
    pub alternate: bool,
    /// Spend this turn's marked-square permission and discount.
    pub use_mark: bool,
}

impl MinionCost {
    pub const NORMAL: Self = Self { alternate: false, use_mark: false };
    pub const MARKED: Self = Self { alternate: false, use_mark: true };
}

/// The placement or Magic choices declared when casting a spell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum CastTarget {
    AtMortal { victim: u16, at: Loc },
    Minion { dest: Loc, cost: MinionCost },
    Spirit { dest: Loc, x: Option<u16> },
    Artifact(Loc),
    FacingArtifact { sq: u8, direction: CardinalDirection },
    CarriedArtifact { unit_id: u16 },
    Equip { unit_id: u16, at: Loc },
    Aura { anchor_sq: u8 },
    BorderAura(Border),
    Magic { target_sq: Option<u8>, target_unit: Option<u16> },
    MagicWithX { x: u16 },
    Movement(MovementTarget),
    Displace(DisplaceTarget),
    Swap { first: SwapTarget, second: SwapTarget },
}

impl CastTarget {
    /// Place a minion with no optional price or placement permission.
    pub const fn minion(dest: Loc) -> Self {
        Self::Minion { dest, cost: MinionCost::NORMAL }
    }

    pub(crate) const fn minion_cost(self) -> MinionCost {
        match self {
            Self::Minion { cost, .. } => cost,
            _ => MinionCost::NORMAL,
        }
    }
}

impl Action {
    /// Pick a physical hand occurrence for a pending discard.
    pub const fn discard(hand_idx: usize) -> Self {
        Self::ChooseHandCard { choice: HandChoice::Discard { hand_idx } }
    }

    /// Bind a typed activation to the entity offering it.
    pub const fn activate(source_id: u16, ability: Activation) -> Self {
        Self::ActivateAbility { source_id, ability }
    }

    /// Declare a spell, supplying a portion when the caster needs an explicit origin.
    pub const fn cast(source: CastSource, caster_id: u16, origin: Option<Loc>, target: CastTarget) -> Self {
        match origin {
            Some(origin) => Self::CastSpellFrom { source, caster_id, origin, target },
            None => Self::CastSpell { source, caster_id, target },
        }
    }
}

/// Geometry chosen for a spell that moves objects in the realm.
/// The card's relocation rule supplies the affected objects and movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum MovementTarget {
    Direction(CardinalDirection),
    Rotation { anchor: u8, clockwise: bool },
    Line { origin: u8, direction: CardinalDirection },
}

/// A Swap target and, for an oversized minion, its declared destination anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SwapTarget {
    Minion { unit_id: u16, at: Loc, placement: Option<Loc> },
    RotatedMinion { unit_id: u16, at: Loc, placement: Loc, rotation: FootprintRotation },
    Artifact(u16),
}

/// A turn of an oversized unit's footprint relative to its current orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum FootprintRotation {
    Clockwise,
    HalfTurn,
    Counterclockwise,
}

impl FootprintRotation {
    pub const ALL: [Self; 3] = [Self::Clockwise, Self::HalfTurn, Self::Counterclockwise];
}

/// The object targeted by Displace. An oversized minion can be targeted at a specific portion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum DisplaceTarget {
    Minion { unit_id: u16, at: Loc },
    Artifact(u16),
    Aura(u16),
}

/// A hand reply is bound to a live prompt. Only the banishment can refer to
/// another player's hand, which that effect has revealed to the chooser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum HandChoice {
    Discard { hand_idx: usize },
    DeclineDiscard,
    Banish { owner: PlayerId, hand_idx: usize },
    Transform { unit_id: u16, hand_idx: usize },
}

/// Type requested for one sacrifice. A multi-type card can be matched as either type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SacrificeKind {
    Minion,
    Artifact,
    Aura,
}

/// A unit and a mode are selected together by the active effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum UnitEffect {
    Strike,
    GrantWard,
}

/// The card bearing a Ward mark. Site squares and unit IDs are distinct domains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum WardBearer {
    Unit(u16),
    Site(u8),
}

/// What the combat response applies to. The battle already identifies the
/// attacked ally. After a joint defence the caster must select a defender.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum ResponseTarget {
    AttackedAlly,
    Defender(u16),
}

/// The choice for an activated site ability. The current site at the
/// source square determines its printed cost, range and effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SiteTarget {
    None,
    Element(Element),
    Unit(u16),
    Move { unit_id: u16, dest: u8 },
    /// A lure with more than one possible step. Preserve the anchor's level.
    Step { unit_id: u16, dest: Loc },
    Aim { unit_id: u16, direction: CardinalDirection },
    Transform { unit_id: u16, hand_idx: usize },
    Site(u8),
    Destination(u8),
    Offering(u16),
}

/// What fills the gap after a legal row or column split.
/// A site play consumes the indicated hand card or (when absent) the atlas top.
/// A copy uses the source square *before* the shift. An avatar activation
/// pays the acting avatar's printed cost and leaves the site piles alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum PullApartSource {
    Avatar,
    Site { hand_idx: Option<usize>, copy_from: Option<u8> },
}

/// A single release clears only the selected restraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Restraint {
    /// An adjacent spellcaster can tap to lift the binding.
    Binding,
    /// A unit sharing the captive's location can tap to open the cocoon.
    Cocoon,
}

/// The acting seat's pile supplying a summoned card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum SummonSource {
    Hand,
    Cemetery,
}

/// The resource received when spending stored power.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum PowerGain {
    Mana,
    Life,
}

/// A launch spends one occurrence in this pile and taps the chosen helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum LaunchCost {
    Discard,
    Banish { owner: PlayerId },
}

/// What the player chooses when activating a source. Select from the
/// current offer. The source supplies the costs, limits and effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Activation {
    /// Replace this ally with the indicated form, paying its printed activation cost.
    TransformFromHand { hand_idx: usize },
    /// Banish the specified physical occurrence in an eligible cemetery.
    BanishFromCemetery { owner: PlayerId, index: usize },
    /// Banish a physical cemetery occurrence to activate an effect at a location.
    BanishAt { owner: PlayerId, index: usize, at: Loc },
    /// Discard a chosen card in the acting seat's hand.
    Discard { hand_idx: usize },
    /// Tap a bearer and helper, then spend a card for an effect at a square.
    LaunchAt { helper_id: u16, sq: u8, cost: LaunchCost, index: usize },
    /// Sacrifice the chosen minion to store its power on the source.
    StorePower { unit_id: u16 },
    SpendPower(PowerGain),
    /// Tap this unit to use a roll granted by another local unit.
    TapForRoll { grantor_id: u16 },
    /// The projectile's direction is chosen in the ensuing prompt.
    LaunchProjectile,
    /// Sacrifice this unit and summon the selected card at its square.
    SacrificeToSummon { from: SummonSource, index: usize },
    /// Tap this avatar to summon its declared companion, then flip it.
    SummonCompanion,
    StealArtifact { artifact_id: u16 },
    ThrowUnit { unit_id: u16, sq: u8 },
    /// Select one occupied location of a unit, including its region.
    UnitAt { unit_id: u16, at: Loc },
    /// The participating unit and the separate entity it acts on.
    WithUnit { unit_id: u16, target_id: u16 },
    PullUnit { unit_id: u16 },
    /// Banish this cemetery occurrence and assume its form.
    CopyDeadMinion { owner: PlayerId, index: usize },
    /// The source avatar discards a hand occurrence to gain control of a unit.
    DiscardForControl { unit_id: u16, hand_idx: usize },
    /// Pay to borrow abilities from a card reserved during setup.
    BorrowSetAside,
    /// Banish a collection occurrence to borrow its abilities.
    BanishForAbilities { index: usize },
    DigestSite,
    /// Open the ordered pair of target choices that precede a fight.
    StartFight,
    /// Spend a granted mana ability.
    TapForMana,
    /// Discard a hand occurrence to activate an effect at a square.
    DiscardAt { hand_idx: usize, sq: u8 },
    SwapSites { first: u8, second: u8 },
    /// A slot on the source's registered ability list.
    Printed { slot: u8, target_sq: Option<u8>, target_unit: Option<u16> },
    Search,
    /// Tap a minion to use a borrowed Avatar site ability.
    PlayOrDrawSite,
    PlayAtlas { sq: u8, copy_from: Option<u8> },
    /// Pull a row or column apart and play the atlas top in the seam.
    PlayAtlasInRift { sq: u8, direction: CardinalDirection, copy_from: Option<u8> },
    /// Reveal the unplayable atlas top and leave it in place.
    RevealAtlas,
    /// An artifact supplies the movement rule. A unit pays the tap cost.
    Push { pusher_id: u16, direction: CardinalDirection },
    /// The source supplies the magnitude and duration.
    ApplyPenalty { target_id: u16, penalty: Penalty },
    FreeCaptive { unit_id: u16, restraint: Restraint },
    BreakStealth,
    Aim(CardinalDirection),
    ThrowArtifact { artifact_id: u16, target_id: u16 },
}

/// The rule asking for a shared choice when its input alone would be ambiguous.
///
/// A purpose is presentation information. Only a currently offered reply can
/// advance the decision. New prompts may add purposes in later engine builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum ChoicePurpose {
    /// Choose the recipient or movement of a spell already resolving.
    ResolveSpell,
    /// Continue the voluntary movement declaration of this unit.
    ContinueRoute { unit_id: u16 },
    /// Add cargo to a load too large for one action, or finish it.
    ContinueLoad { unit_id: u16 },
    /// Pick the player who resolves a simultaneous draw first.
    FirstDraw,
    /// Leave one of the remaining units on the surface.
    SpareFromSubmersion,
    /// Place a new site in a vacant square.
    CreateSite,
    /// Add a location to a unit's occupied area.
    ExtendFootprint,
    /// Choose an entity and the location where its destruction resolves.
    DestroyAt,
    /// Choose a card and its entry region at a fixed square.
    ReturnFromCemetery { sq: u8 },
    /// Keep or change the original spell's targets for a copy.
    RetargetCopy,
    /// Declare a spell revealed after its caster was chosen.
    CastRevealedSpell,
    /// Specify costs and extra targets before paying for the cast.
    DeclareCost,
    /// Select or decline a spell target for this acting ally.
    AssignTarget { unit_id: u16 },
    /// Offer one of your entities of this type, or skip the type.
    OfferSacrifice { kind: SacrificeKind },
    /// Choose an entity matching the other player's sacrifice.
    MatchSacrifice { kind: SacrificeKind },
    /// Choose which of several units that arrived together this hunter pursues next.
    OrderPursuit { source_id: u16 },
    /// Choose which hunter pursues the given arrival next.
    OrderHunters { target_id: u16 },
    /// Select the occupied location from which a projectile leaves.
    ProjectileOrigin,
}

/// One legal decision in the current game position.
///
/// Trusted callers select from [`GameState::actions`](crate::state::GameState::actions).
/// Use a [`Session`](crate::session::Session) for untrusted players. Some variants
/// contain private indices or masks. Recompute the offers after each submission.
/// Serialized actions are tied to their engine build.
///
/// New cards add variants, so a `match` needs a wildcard arm. Existing variants
/// can still be constructed by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[non_exhaustive]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Action {
    KeepHand,
    /// Return up to 3 hand indices to bottom of their respective decks and redraw.
    Mulligan { count: u8, indices: [u8; 3] },
    DrawChoice { deck: DeckChoice },
    OrderDrawTrigger { artifact_id: u16, drawer: u8 },
    ChooseCard { card: Option<CardId> },
    /// Commit to searching the spellbook and shuffling it after the choice.
    SearchSpellbook,
    /// Take a result or finish without finding a card. A committed shuffle still happens.
    ChooseFoundCard { card: Option<SearchPick> },
    ChooseSacrifice { sacrifice: bool },
    ChooseSacrificeType { entity_id: u16, kind: SacrificeKind },
    Teleport { unit_id: u16, dest: Loc },
    TeleportFootprint { unit_id: u16, from: Loc, dest: Loc, rotation: FootprintRotation },
    ChooseDirection { direction: CardinalDirection },
    /// Select a line or rotation for a movement spell already resolving.
    ChooseMovement { movement: MovementTarget },
    ChooseTrapProjectile { direction: CardinalDirection, region: Region },
    ChooseProjectileHit { unit_id: u16 },
    ShootRanged { unit_id: u16, direction: CardinalDirection },
    PathShot { direction: Option<CardinalDirection> },
    Pursue { source_id: u16, path: MovePath },
    /// Order a specific hunt when several hunters and entrants compete.
    OrderPursuit { source_id: u16, target_id: u16 },
    /// Apply the selected signed power modifier to an offered unit.
    ChoosePower { unit_id: u16, delta: i16 },
    ChooseWard { bearer: Option<WardBearer> },
    ChooseDamage { origin: DamageOrigin, deal: bool },
    /// Current site and damage, plus the Ward to break for another point or None to finish.
    BoostSiteDamage { site: u8, damage: i16, ward: Option<WardBearer> },
    ChooseDamagePrevention { unit_id: u16, effect: DamagePrevention },
    /// Select which occupied location extends to the declared destination.
    ChooseStepOrigin { unit_id: u16, from: Loc, dest: Loc },
    OrderWallCrossing { aura_id: u16 },
    OrderAttackedSite { sq: u8 },
    OrderAttackedSiteAura { aura_id: u16 },
    ChooseDamageRedirect { from: u16, choice: Option<DamageRedirect> },
    /// Assign a Lance to a split strike's unit share, or apply the next modifier to a hit.
    ChooseDamageModifier { unit_id: u16, modifier: DamageModifier },
    DeclareDrawSplit { sites: u8 },
    OrderStartTrigger { unit_id: u16 },
    OrderStartSiteTrigger { sq: u8 },
    OrderStartArtifactTrigger { artifact_id: u16 },
    ChooseArtifactPayment { source_id: u16, other_id: Option<u16> },
    OrderStartAuraTrigger { aura_id: u16 },
    OrderStartTargetedTrigger { source_id: u16, target_id: u16 },
    OrderCastReaction { source_id: u16 },
    OrderCastSiteReaction { sq: u8 },
    ChooseTarget { target_id: Option<u16> },
    /// Select a realm square, possibly a void. None declines if offered.
    ChooseSquare { sq: Option<u8> },
    ChooseDeck { deck: Option<DeckChoice> },
    ChooseBottom { bottom: bool },
    OrderDeathrite { unit_id: u16 },
    OrderKillTrigger { source_id: u16, victim_id: u16 },
    ChooseKillDraw { source_id: u16, victim_id: u16, draw: bool },
    OrderArtifactDeathTrigger { artifact_id: u16, victim_id: u16 },
    OrderSiteDeathTrigger { sq: u8, victim_id: u16 },
    OrderEndTrigger { source_id: u16 },
    /// Choose which of your sites takes effect next at the end of a turn.
    OrderEndSiteTrigger { sq: u8 },
    /// Step with the pending mover. None declines only when offered.
    ChooseStep { dest: Option<Loc> },
    ChooseBearer { artifact_id: u16, unit_id: u16 },
    ChooseRandomOutcome { outcome: u16 },
    ChooseRandomDiscardKind { site: bool },
    ChooseHandCard { choice: HandChoice },
    AvatarDrawSite,
    FloodAndTeleport { sq: u8 },
    AvatarPlaySite { hand_idx: usize, sq: u8 },
    PlayCollectionSite { card: CardId, sq: u8 },
    AvatarPlayAtlasSite { sq: u8 },
    /// Shift a contiguous partial row or column away from the seam at `sq`.
    PullApart { source: PullApartSource, sq: u8, direction: CardinalDirection },
    ActivateSite { sq: u8, target: SiteTarget },
    PlaySiteCopy { hand_idx: Option<usize>, sq: u8, source_sq: u8 },
    ChooseSiteAffinity { sq: u8, element: Element },
    /// Source slot for each destination from top to bottom in the private look.
    ChooseDeckOrder { order: SlotOrder },
    ChooseLookedDeckCard { slot: u8 },
    /// Wake the identified sleeper to proceed, or leave it asleep.
    ChooseWake { unit_id: u16, wake: bool },
    OrderSiteGenesis { sq: u8 },
    ChooseSiteGenesisTarget { source_sq: u8, target_sq: u8 },
    ChooseSiteGenesisToken { source_sq: u8, region: Option<Region> },
    ChooseGenesisTarget { id: Option<u16>, at: Option<Loc> },
    /// Place a card, copy or unit. None declines only when the effect offers it.
    ChoosePlacement { placement: Option<Placement> },
    /// Accept or decline a specific effect before choosing its parameters.
    ChooseOptional { effect: OptionalEffect, accept: bool },
    SpringTrap { sq: u8, target_sq: Option<u8>, target_unit: Option<u16> },
    SpringTrapAt { sq: u8, target: Loc },
    SpringTrapAlong { sq: u8, target_sq: u8, target_unit: u16, path: FlightPath },
    SpringDirectionalTrap { sq: u8, direction: CardinalDirection, region: Region },
    DeclineTrapReactivation,
    CastSpell { source: CastSource, caster_id: u16, target: CastTarget },
    CastSpellFrom { source: CastSource, caster_id: u16, origin: Loc, target: CastTarget },
    ChooseDestination { dest: Loc },
    ChooseSites { sites: SiteSelection },
    ChooseDrag { source_id: u16, unit_id: Option<u16> },
    ChooseFacing { artifact_id: u16, direction: CardinalDirection },
    CastMinion { hand_idx: u8, sq: u8, region: Region },
    CastMinionWithCaster { hand_idx: usize, caster_id: u16, sq: u8, region: Region },
    ChoosePayment { pay: bool },
    ChooseCost { choice: CostChoice },
    RaiseMinion { dest: Loc },
    CastCemeteryMinion { cemetery_idx: usize, sq: u8, region: Region },
    CastMagic { hand_idx: u8, caster_id: u16, target_sq: Option<u8>, target_unit: Option<u16> },
    CastCemeteryMagic { cemetery_idx: usize, caster_id: u16 },
    ChooseUnitStep { unit_id: u16, dest: Loc },
    /// Choose a unit by stable entity ID. The prompt determines which units qualify.
    ChooseUnit { unit_id: u16 },
    ChooseUnitEffect { unit_id: u16, effect: UnitEffect },
    /// Select an entity and location together. The prompt fixes their relationship.
    ChooseEntityAt { entity_id: u16, at: Loc },
    /// Select a realm entity for an effect. None declines or ends selection if offered.
    ChooseEntity { entity_id: Option<u16> },
    ChooseArtifact { artifact_id: Option<u16> },
    OrderPassiveEntry { unit_id: u16 },
    OrderGenesis { unit_id: u16 },
    /// Resolve the printed Ward, Stealth or Lance trigger for this entrant.
    OrderEntryKeyword { unit_id: u16 },
    /// A borrowed Genesis or a Deathrite that is also a Genesis on this entry.
    OrderGrantedGenesis { unit_id: u16, card: CardId, deathrite: bool },
    OrderSummonSite { unit_id: u16, sq: u8, granted: bool },
    OrderSummonAura { unit_id: u16, aura_id: u16 },
    AnimateAura { aura_id: Option<u16> },
    PlaceAuraCopy { anchor_sq: u8 },
    PlaceOversized { anchor_sq: u8 },
    /// Retain the given original portion squares and place their surviving anchor.
    ShrinkAvatar { unit_id: u16, keep: u32, dest: Loc },
    /// Use a square for a unique origin, or ChooseEntityAt if multiple regions are occupied.
    ChooseProjectileOrigin { sq: u8 },
    TransformSite { sq: u8 },
    SummonEvil { source_id: u16, hand_idx: usize, dest: Loc },
    CastMagicWithX { hand_idx: u8, caster_id: u16, x: u16 },
    CastSiteMagic { hand_idx: usize, sq: u8, region: Region, target_sq: Option<u8> },
    CastPlunderedSiteMagic { cemetery_idx: usize, at: Loc, target_sq: Option<u8> },
    CastArtifact { hand_idx: u8, sq: u8, region: Region },
    CastFacingArtifact { hand_idx: usize, sq: u8, direction: CardinalDirection },
    CastCarriedArtifact { hand_idx: u8, unit_id: u16 },
    CastAura { hand_idx: u8, anchor_sq: u8 },
    CastBorderAura { hand_idx: u8, border: Border },
    ActivateAbility { source_id: u16, ability: Activation },
    /// Begin selecting physical offerings for a copied spell. The source defines the cost.
    CopyFromCemetery { source_id: u16 },
    CastBuriedMagic { owner: PlayerId, cemetery_idx: usize, card: CardId, origin: Option<Loc>, target: CastTarget },
    DeclineBuriedMagic,
    Constrict { source_id: u16, target_id: u16, at: Loc },
    SiteAttack { at: Loc, target_id: u16 },
    DefendWithSite,
    StrikeDefendingSite,
    TapForReveal { unit_id: u16 },
    HideArtifact { artifact_id: u16 },
    SummonRevealed { card: CardId, sq: u8, region: Region },
    BanishRevealed { index: usize },
    BottomRevealed { card: CardId },
    CastFree { card: CardId, caster_id: u16, origin: Option<Loc>, target: CastTarget },
    FinishSelection,
    ClaimTreasure { artifact_id: u16 },
    Stitch { unit_id: u16, card: Option<(PlayerId, usize)> },
    DamagePart { unit_id: u16, slot: u8, amount: i16 },
    CastByBanishment { cemetery_idx: usize, caster_id: u16, origin: Option<Loc>, ally: u16, dest: Loc },
    ChoosePlayer { player: PlayerId },
    ChooseCemeteryCard { card: Option<CemeteryCard> },
    CastCopiedMagic { index: u8, caster_id: u16, origin: Option<Loc>, target: CastTarget },
    ChooseCaster { caster: Spellcaster },
    /// Declare the origin and target for a spell whose source is already fixed.
    ChooseCast { declaration: CastDeclaration },
    PickUp { unit_id: u16, artifact_id: u16 },
    Drop { unit_id: u16, artifact_id: u16 },
    /// Pick up artifacts and passengers together. If the action is full and other cargo still
    /// fits, the load stays open for another `PickUpCargo`, until `FinishSelection`.
    PickUpCargo { unit_id: u16, cargo: Picks },
    /// Drop artifacts and passengers together. A full action stays open as in `PickUpCargo`.
    DropCargo { unit_id: u16, cargo: Picks },
    MoveUnit { unit_id: u16, dest: Loc },
    MoveByPath { unit_id: u16, path: MovePath, attack: Option<AttackTarget> },
    AttackUnit { attacker_id: u16, target_id: u16 },
    AttackUnitAt { attacker_id: u16, target_id: u16, at: Loc },
    AttackSite { attacker_id: u16, sq: u8 },
    MoveAndAttack { attacker_id: u16, dest: Loc, target: AttackTarget },
    ChooseMoveAttack { attacker_id: u16, target: Option<AttackTarget> },
    /// The battle determines the permitted movement and whether declining resumes combat.
    Evade { dest: Option<Loc> },
    CastResponse { source: CastSource, caster_id: u16, target: ResponseTarget },
    PassDefenseResponses,
    PassAttackResponses,
    ChooseDefender { unit_id: u16 },
    /// These units join the defenders who have already arrived. None of them ends the defense.
    Defend { units: Picks },
    StayInFight { stay: bool },
    AllocateDamage { target_id: u16, amount: i16 },
    Intercept { unit_id: Option<u16> },
    RespondToRip { concede: bool },
    DrawFromCollection { card: CardId },
    DeclineCollectionCast,
    EndTurn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum Penalty {
    SpellCost,
    LifeLoss,
    Power,
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn offer_elements_stay_compact() {
    use std::mem::size_of;

    // Every extra word here is repeated across all branches of every offer.
    assert!(size_of::<CastSource>() <= 16);
    assert!(size_of::<Activation>() <= 16);
    assert!(size_of::<Action>() <= 40);
}
