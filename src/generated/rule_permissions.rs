// Generated from reviewed ability permissions.
#[allow(non_upper_case_globals)]
pub mod named {
    use crate::cards::CardId;
    pub const Lance: CardId = CardId(534);
    pub const Treasure: CardId = CardId(1185);
    pub const Fireball: CardId = CardId(337);
    pub const Bruin: CardId = CardId(145);
    pub const ElthamTownsfolk: CardId = CardId(296);
    pub const FootSoldier: CardId = CardId(1183);
    pub const Frog: CardId = CardId(371);
    pub const Ghoul: CardId = CardId(386);
    pub const GrandOldBoar: CardId = CardId(411);
    pub const Hellhounds: CardId = CardId(449);
    pub const HorribleHybrids: CardId = CardId(470);
    pub const KingArthur: CardId = CardId(518);
    pub const PenitentKnight: CardId = CardId(693);
    pub const PigsoftheSounder: CardId = CardId(703);
    pub const QueenGuinevere: CardId = CardId(741);
    pub const SeravaTownsfolk: CardId = CardId(833);
    pub const Shoggoth: CardId = CardId(846);
    pub const Skeleton: CardId = CardId(887);
    pub const Squeakers: CardId = CardId(918);
    pub const Tawny: CardId = CardId(951);
    pub const ConsecratedGround: CardId = CardId(197);
    pub const DesecratedGround: CardId = CardId(246);
    pub const Rubble: CardId = CardId(790);
}
pub(crate) mod delayed {
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // A given catalogue can use a subset of the DSL.
pub(crate) enum Sleeper {
    AlliedSpellcaster,
    AlliedMinion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // A given catalogue can use a subset of the DSL.
pub(crate) enum SearchFilter {
    AnySpell,
    MinionOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchToHand {
    pub filter: SearchFilter,
    pub shuffle: bool,
}

/// Scheduled only on success. The original unit must still be asleep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MayWake {
    pub then: Option<SearchToHand>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SleepUntilHurt {
    pub choose: Sleeper,
    pub next_start: Option<MayWake>,
}

impl SleepUntilHurt {
    pub(crate) fn search(self) -> Option<SearchToHand> {
        self.next_start?.then
    }
}
impl crate::cards::CardId { pub(crate) fn delayed_program(self) -> Option<SleepUntilHurt> {
use Sleeper::*; use SearchFilter::*; match self.0 {
276 => Some(SleepUntilHurt { choose: AlliedSpellcaster, next_start: Some(MayWake { then: Some(SearchToHand { filter: AnySpell, shuffle: true }) }) }),
_ => None,
} } } }
/// On leaving a site, resolve the operation for each departed portion once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Departure {
    ExpireDisables,
    TransferWard,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum EndTurnScope {
    Here,
    Nearby,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum HookEndOfTurn {
    KillSelf,
    UntapOtherAlly { scope: EndTurnScope },
    MaySubmerge { scope: EndTurnScope },
    StrikeSelfOrAdjacent,
    MayStep,
}
pub(crate) const RUBBLE_SITE: crate::cards::CardId = named::Rubble;
pub(crate) const TREASURE_TOKEN: crate::cards::CardId = named::Treasure;
use crate::cards::CardId as OutputCard;
use named::{Skeleton, FootSoldier, Shoggoth, Hellhounds, HorribleHybrids};
#[allow(dead_code)]
pub(crate) mod sequence {
use crate::cards::CardId as Token;
use super::named::Frog;
// Flat, immutable execution vocabulary shared with the standalone engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    AdjacentEnemy,
    AdjacentDisjointEnemy,
    WeakerMinion,
    NearbyEnemyAtSite,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actor {
    AnyAlly,
    With(Relation),
    OrdinaryMortal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ward {
    CheckWard,
    Untargeted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrikeGuard {
    Always,
    Together,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Striker {
    AllyActor,
    DeclaredMover,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Opponent,
    Controller,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Allies,
    Enemies,
    Everyone,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandFilter {
    KnightSirDame,
    SubmersibleArtifact(u8),
    TradableArtifact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    PrintedPower,
    Fixed(i16),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Actors {
    One,
    Each,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strikes {
    NoStrikes,
    AlongPath(Audience),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    ChooseAlly(Actor),
    ChooseRelative(Relation, Ward),
    ChooseWalker(Actors),
    StartPath(Strikes),
    OfferStep(u8),
    TakeStep,
    RecordArrival(Strikes),
    FinishPath(Actors, Strikes),
    MayStep,
    StepActor,
    SelectPortion,
    BindPortion,
    StrikeHere(Audience),
    ChooseEquipment,
    BreakEquipment,
    Strike(StrikeGuard, Striker),
    GrantFlight,
    Approach,
    FlyStep,
    SwapSteps,
    FightIfBothArrived,
    ChooseCloser,
    StepTarget,
    CheckCastPair,
    ChooseContact,
    PushToContact,
    FreezeObjects(Audience),
    ChoosePush,
    PushOne,
    SelectAtTarget(Audience),
    CollectMore,
    CommonStep,
    MoveTogether,
    ChooseOrigin([u8; 2]),
    ChooseDestination([u8; 2]),
    SelectFits,
    TeleportTogether,
    FreezeBurrowed,
    ChooseAbove,
    Drag(Ward),
    ChooseArea,
    BindSites,
    ChooseDeadMinion,
    HoldForSite,
    DamageSites(Damage, Audience),
    ChooseHand(HandFilter),
    SummonAtAlly,
    SubmergeHere,
    EqualRarity,
    Exchange,
    OfferAdjacent([Side; 2]),
    PlayAdjacent,
    ChooseSummonLocation(Token),
    SummonTokens(Token, u8),
}

use self::{Actors::*, Actor::*, Audience::*, Damage::*, HandFilter::*, Relation::*, Side::*, StrikeGuard::*, Striker::*, Strikes::*, Ward::*, Op::*};
pub struct Program { pub replay: &'static str, pub ops: &'static [Op], pub draw: u8 }
pub static PROGRAMS: &[Program] = &[
    Program { replay: "Backstab", ops: &[CheckCastPair, ChooseContact, PushToContact, Strike(Together, DeclaredMover)], draw: 0 },
    Program { replay: "Corpse", ops: &[ChooseArea, BindSites, ChooseDeadMinion, HoldForSite, DamageSites(PrintedPower, Everyone)], draw: 0 },
    Program { replay: "Flanking", ops: &[ChooseOrigin([1, 2]), ChooseDestination([1, 2]), SelectFits, TeleportTogether], draw: 1 },
    Program { replay: "Grasping", ops: &[FreezeBurrowed, ChooseAbove, Drag(CheckWard)], draw: 0 },
    Program { replay: "Harpyon", ops: &[ChooseAlly(With(WeakerMinion)), ChooseRelative(WeakerMinion, CheckWard), GrantFlight, Approach, FlyStep, Strike(Together, AllyActor)], draw: 0 },
    Program { replay: "Joust", ops: &[ChooseAlly(With(AdjacentDisjointEnemy)), ChooseRelative(AdjacentDisjointEnemy, CheckWard), SwapSteps, FightIfBothArrived], draw: 0 },
    Program { replay: "Knighthood", ops: &[ChooseAlly(OrdinaryMortal), ChooseHand(KnightSirDame), SummonAtAlly], draw: 0 },
    Program { replay: "LeapAttack", ops: &[ChooseAlly(AnyAlly), MayStep, StepActor, SelectPortion, BindPortion, StrikeHere(Enemies)], draw: 0 },
    Program { replay: "LedAstray", ops: &[SelectAtTarget(Enemies), CollectMore, CommonStep, MoveTogether], draw: 0 },
    Program { replay: "Lure", ops: &[ChooseAlly(With(NearbyEnemyAtSite)), ChooseRelative(NearbyEnemyAtSite, Untargeted), ChooseCloser, StepTarget], draw: 0 },
    Program { replay: "PlagueOfFrogs", ops: &[ChooseSummonLocation(Frog), SummonTokens(Frog, 7)], draw: 0 },
    Program { replay: "Scatter", ops: &[FreezeObjects(Everyone), ChoosePush, PushOne], draw: 0 },
    Program { replay: "ShatterStrike", ops: &[ChooseAlly(With(AdjacentEnemy)), ChooseRelative(AdjacentEnemy, CheckWard), ChooseEquipment, BreakEquipment, Strike(Always, AllyActor)], draw: 0 },
    Program { replay: "Tactical", ops: &[ChooseWalker(Each), StartPath(NoStrikes), OfferStep(2), TakeStep, RecordArrival(NoStrikes), FinishPath(Each, NoStrikes)], draw: 0 },
    Program { replay: "Whirling", ops: &[ChooseWalker(One), StartPath(AlongPath(Enemies)), OfferStep(2), TakeStep, RecordArrival(AlongPath(Enemies)), FinishPath(One, AlongPath(Enemies))], draw: 0 },
    Program { replay: "Dozmary", ops: &[ChooseHand(SubmersibleArtifact(3)), SubmergeHere], draw: 0 },
    Program { replay: "Imperial", ops: &[OfferAdjacent([Opponent, Controller]), PlayAdjacent], draw: 0 },
    Program { replay: "Trade", ops: &[ChooseHand(TradableArtifact), EqualRarity, Exchange], draw: 0 },
];
}

pub(crate) mod allocation {
// Grid offsets are (lateral, forward, damage). A centre can be specified by
// the cast or chosen during resolution with a rotation that fits the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aim {
    WithinTwo,
    Location,
    PlaceAndRotate,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Projectile,
    AlliedSites,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tribe {
    Monster,
    Undead,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Amount {
    Fixed(i16),
    ArrivalCount,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    Directional,
    Grid {
        aim: Aim,
        cells: &'static [(i8, i8, i16)],
        banish_evil: bool,
        ward_centre: bool,
        minions_only: bool,
    },
    DividePower {
        allied: Tribe,
        per_point: i16,
    },
    SummonNearby {
        dead: Tribe,
    },
    TeleportAllies {
        include_avatar: bool,
    },
    FillVoids {
        limit: u8,
    },
    SlideToLimit {
        draw: u8,
    },
    WrapColumns {
        draw: u8,
    },
    Carry {
        from: Origin,
        damage: Amount,
        disable: bool,
    },
    BreakWards {
        initial: i16,
        per_ward: i16,
    },
    EachDiscards {
        caster_first: bool,
    },
    BottomFromOneCemetery {
        limit: u8,
        draw: u8,
    },
}

impl Plan {
    pub(crate) fn draw(self) -> usize {
        match self {
            Self::BottomFromOneCemetery { draw, .. }
            | Self::WrapColumns { draw }
            | Self::SlideToLimit { draw } => usize::from(draw),
            _ => 0,
        }
    }
}
use self::{Plan::*, Aim::*, Origin::*, Tribe::*, Amount::*};
impl crate::cards::CardId { pub(crate) fn allocation(self) -> Option<&'static Plan> { match self.0 {
    5 => Some(&DividePower { allied: Monster, per_point: 1 }), // Abyssal Assault
    151 => Some(&Directional), // Burning Hands
    162 => Some(&SummonNearby { dead: Undead }), // Carrionette
    179 => Some(&EachDiscards { caster_first: true }), // Chorus of Condemnation
    194 => Some(&Directional), // Cone of Flame
    230 => Some(&Grid { aim: PlaceAndRotate, cells: &[(0, 1, 3), (-1, 0, 3), (0, 0, 7), (1, 0, 3), (0, -1, 3), (0, -2, 3)], banish_evil: true, ward_centre: false, minions_only: false }), // Day of Judgment
    260 => Some(&BreakWards { initial: 1, per_ward: 1 }), // Divine Lance
    339 => Some(&Directional), // Firebreathing
    342 => Some(&Directional), // Flame Strike
    343 => Some(&Directional), // Flame Wave
    539 => Some(&Directional), // Lava Flow
    576 => Some(&Grid { aim: WithinTwo, cells: &[(-1, -1, 3), (0, -1, 5), (1, -1, 3), (-1, 0, 5), (0, 0, 7), (1, 0, 5), (-1, 1, 3), (0, 1, 5), (1, 1, 3)], banish_evil: false, ward_centre: false, minions_only: false }), // Major Explosion
    753 => Some(&TeleportAllies { include_avatar: false }), // Recall
    769 => Some(&BottomFromOneCemetery { limit: 3, draw: 1 }), // Return to Nature
    902 => Some(&Carry { from: Projectile, damage: ArrivalCount, disable: false }), // Snowball
    922 => Some(&FillVoids { limit: 13 }), // Star-seeds of Uhr
    1092 => Some(&Grid { aim: Location, cells: &[(-1, -1, 2), (0, -1, 2), (1, -1, 2), (-1, 0, 2), (1, 0, 2), (-1, 1, 2), (0, 1, 2), (1, 1, 2)], banish_evil: false, ward_centre: true, minions_only: true }), // Wreathed in Righteousness
    1140 => Some(&WrapColumns { draw: 1 }), // Polar Shift
    1149 => Some(&Directional), // Frost Breath
    1170 => Some(&SlideToLimit { draw: 1 }), // Slide
    1176 => Some(&Carry { from: AlliedSites, damage: Fixed(3), disable: true }), // When the Peaks Fell
    _ => None,
} } }
}
pub(crate) mod targeted {
use crate::cards::CardId as Token;
use super::named::{Frog, FootSoldier as Soldier, Skeleton as Bone, ElthamTownsfolk as Eltham, SeravaTownsfolk as Serava};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caster {
    Normal,
    AnyAlly,
    SpiritOrUndead,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Below {
    Underwater,
    Underground,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordEffect {
    GrantCharge,
    GrantLethal,
    NoKeyword,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummonAt {
    Square,
    Unit,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Victims {
    Demons,
    Mortals,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    DamageUnit {
        amount: i16,
        untap: bool,
    },
    DamageSurface {
        base: i16,
        per_site: i16,
    },
    Stealth {
        draw_on_enemy_site: bool,
    },
    FloodAndDraw {
        airborne: bool,
    },
    MovementAndDraw {
        steps: i8,
    },
    SacrificeSite {
        draw_sites: usize,
    },
    DisarmEnemies {
        strike_first: bool,
    },
    ControlThisTurn {
        untap: bool,
    },
    MinionsDamageSites {
        amount: i16,
        skip_untap: bool,
    },
    WardTarget,
    BurrowTarget,
    DivideMaxLife {
        divisor: i16,
    },
    Transform {
        form: Token,
    },
    Banish {
        include_carried: bool,
    },
    SurfaceAll {
        from: Below,
        token: Token,
        count: u8,
    },
    KillTarget,
    Boost {
        keyword: KeywordEffect,
        power: i8,
        heal: i16,
        draw: usize,
    },
    Summon {
        at: SummonAt,
        token: Token,
        count: u8,
        draw: usize,
    },
    SilenceThisTurn {
        tap: bool,
        draw: usize,
    },
    SummonCollectionPair {
        first: Token,
        second: Token,
    },
    AirborneUntilStart {
        draw: usize,
    },
    SacrificeMinions {
        power_each: i8,
    },
    DestroyOccupiedSiteAndArtifacts,
    RecoverDeadMinion,
    KillTribeAndTarget {
        tribe: Victims,
    },
    DestroyArtifactOrDisabledMinion,
    TapAlliesToRevealAndCast,
    RandomLanding {
        include_self: bool,
    },
    SummonAdjacent {
        token: Token,
        count: u8,
    },
}
use self::{Caster::*, Below::*, KeywordEffect::*, SummonAt::*, Victims::*, Rule::*};
impl crate::cards::CardId { pub(crate) fn targeted(self)->Option<(Caster,Rule)>{match self.0 {
    58 => Some((Normal, DisarmEnemies { strike_first: true })), // Attack by Night
    91 => Some((Normal, ControlThisTurn { untap: true })), // Betrayal
    103 => Some((Normal, MinionsDamageSites { amount: 1, skip_untap: true })), // Blasphemy
    108 => Some((Normal, WardTarget)), // Bless
    149 => Some((AnyAlly, BurrowTarget)), // Buried Alive
    174 => Some((Normal, RandomLanding { include_self: true })), // Chaos Twister
    177 => Some((Normal, Boost { keyword: GrantCharge, power: 0, heal: 0, draw: 0 })), // Charge
    236 => Some((Normal, DivideMaxLife { divisor: 2 })), // Deathwish
    240 => Some((Normal, Transform { form: Soldier })), // Degradation
    251 => Some((Normal, TapAlliesToRevealAndCast)), // Dhol Chants
    255 => Some((Normal, Banish { include_carried: true })), // Disintegrate
    277 => Some((Normal, SurfaceAll { from: Underwater, token: Bone, count: 2 })), // Dredge
    311 => Some((Normal, SurfaceAll { from: Underground, token: Bone, count: 2 })), // Exhume
    314 => Some((Normal, Stealth { draw_on_enemy_site: true })), // Fade
    323 => Some((Normal, KillTarget)), // Fatality
    364 => Some((Normal, Summon { at: Square, token: Frog, count: 4, draw: 0 })), // Four Fat Frogs
    382 => Some((Normal, FloodAndDraw { airborne: true })), // Geyser
    390 => Some((Normal, Summon { at: Unit, token: Frog, count: 1, draw: 1 })), // Gift of the Frog
    392 => Some((Normal, Boost { keyword: GrantLethal, power: 0, heal: 0, draw: 1 })), // Gift of the Serpent
    393 => Some((Normal, Boost { keyword: NoKeyword, power: 2, heal: 0, draw: 1 })), // Gift of the Wolf
    394 => Some((Normal, Boost { keyword: NoKeyword, power: 6, heal: 0, draw: 0 })), // Gigantism
    421 => Some((AnyAlly, SilenceThisTurn { tap: true, draw: 1 })), // Grievous Insult
    441 => Some((Normal, SummonCollectionPair { first: Eltham, second: Serava })), // Harvest Festival
    500 => Some((Normal, Boost { keyword: NoKeyword, power: 3, heal: 3, draw: 0 })), // Invigorate
    523 => Some((SpiritOrUndead, KillTarget)), // Kiss of Death
    538 => Some((Normal, DamageUnit { amount: 1, untap: true })), // Lash
    566 => Some((Normal, MovementAndDraw { steps: 1 })), // Mad Dash
    643 => Some((Normal, Boost { keyword: NoKeyword, power: 3, heal: 0, draw: 0 })), // Necropotence
    727 => Some((Normal, AirborneUntilStart { draw: 1 })), // Power of Flight
    728 => Some((Normal, SacrificeMinions { power_each: 1 })), // Powerwish
    750 => Some((Normal, DestroyOccupiedSiteAndArtifacts)), // Raze
    767 => Some((Normal, RecoverDeadMinion)), // Rescue
    805 => Some((Normal, KillTribeAndTarget { tribe: Demons })), // Satanic Panic
    928 => Some((Normal, DamageSurface { base: 1, per_site: 1 })), // Stone Rain
    1016 => Some((Normal, SummonAdjacent { token: Bone, count: 1 })), // Undead Ambush
    1115 => Some((Normal, DestroyArtifactOrDisabledMinion)), // Shatter
    1141 => Some((Normal, SacrificeSite { draw_sites: 3 })), // Ash of Effort
_ => None,
} } }
}
pub(crate) mod magic {
use crate::cards::CardId as MagicToken;
use super::named::{FootSoldier, Skeleton};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tribe {
    Mortal,
    Undead,
    DemonOrUndead,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageArea {
    MinionsHere,
    SurfaceMinions,
    OthersAtTarget,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prelude {
    NoChange,
    DisableHere,
    DestroyBelow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sites {
    NearAvatar,
    BorderingEnemy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MagicRule {
    Damage {
        area: DamageArea,
        amount: i16,
        before: Prelude,
    },
    Summon {
        token: MagicToken,
        sites: Sites,
    },
    DrawPerUniqueAlly,
    DrawPerAlliedMinionRarity,
    WardAlliesAtTargetSite,
    KillMinionsAtTargetWaterSite,
    RemoveAtLocation {
        tribe: Tribe,
        banish: bool,
        destroy_artifacts: bool,
    },
    BanishFireMinionsAndAurasAtTarget,
    DestroyAllAtTargetSite,
    BounceMinionsAndArtifactsAtTargetSite,
    KillAllMinionsByType {
        tribe: Tribe,
    },
    DestroyEverything,
    DestroyUniqueOrElite,
    BanishNearbyEvil,
    BanishNearbySpiritsAndAurasDrawEach,
    FreezeTargetMinion,
    FreezeNearbyEnemies,
    SleepTargetMinion,
    FullyHealBothAvatars,
    ReturnFromDeathsDoor {
        life: i16,
    },
    GainManaPerAlliedSpellcasterHere {
        mana_per_caster: usize,
    },
    HealAlliesByWaterBodySize,
    BuffEvilSpellcasterSpiritAllies {
        power_bonus: i8,
    },
    ShuffleTargetMinionIntoSpellbook,
}
use self::{MagicRule::*, Tribe::*, Sites::*, DamageArea::*, Prelude::*};
impl crate::cards::CardId { pub(crate) fn magic_rule(self) -> Option<MagicRule> { match self.0 {
    20 => Some(KillAllMinionsByType { tribe: Mortal }), // All Mortals Gone
    34 => Some(DestroyAllAtTargetSite), // Apply Alkahest
    49 => Some(DestroyEverything), // Armageddon
    79 => Some(WardAlliesAtTargetSite), // Baptize
    121 => Some(KillMinionsAtTargetWaterSite), // Boil
    163 => Some(ShuffleTargetMinionIntoSpellbook), // Cast into Exile
    241 => Some(BanishNearbyEvil), // Deliverance
    259 => Some(ReturnFromDeathsDoor { life: 1 }), // Divine Intervention
    312 => Some(RemoveAtLocation { tribe: DemonOrUndead, banish: true, destroy_artifacts: false }), // Exorcism
    313 => Some(BanishFireMinionsAndAurasAtTarget), // Extinguish
    352 => Some(HealAlliesByWaterBodySize), // Font of Life
    369 => Some(FreezeTargetMinion), // Freeze
    376 => Some(FreezeNearbyEnemies), // Frost Nova
    427 => Some(Summon { token: FootSoldier, sites: NearAvatar }), // Guards!
    448 => Some(Damage { area: SurfaceMinions, amount: 2, before: DestroyBelow }), // Hellfire
    490 => Some(Damage { area: OthersAtTarget, amount: 4, before: NoChange }), // Incinerate
    520 => Some(DrawPerUniqueAlly), // King's Council
    547 => Some(FullyHealBothAvatars), // Lifewish
    624 => Some(RemoveAtLocation { tribe: Mortal, banish: false, destroy_artifacts: false }), // Mortality
    656 => Some(GainManaPerAlliedSpellcasterHere { mana_per_caster: 2 }), // Occult Ritual
    687 => Some(DestroyUniqueOrElite), // Peasant Revolt
    732 => Some(Damage { area: MinionsHere, amount: 1, before: DisableHere }), // Psionic Blast
    747 => Some(Summon { token: Skeleton, sites: BorderingEnemy }), // Raise Militia
    886 => Some(BanishNearbySpiritsAndAurasDrawEach), // Sjaelström
    891 => Some(SleepTargetMinion), // Sleep
    1022 => Some(DrawPerAlliedMinionRarity), // Unlikely Alliance
    1023 => Some(RemoveAtLocation { tribe: Undead, banish: false, destroy_artifacts: true }), // Unravel
    1026 => Some(BounceMinionsAndArtifactsAtTargetSite), // Upwelling
    1085 => Some(BuffEvilSpellcasterSpiritAllies { power_bonus: 1 }), // Witching Hour
    _ => None,
} }
pub(crate) fn magic_targets_ground(self) -> bool { match self.0 {
    34 => true, // Apply Alkahest
    79 => true, // Baptize
    121 => true, // Boil
    312 => true, // Exorcism
    313 => true, // Extinguish
    490 => true, // Incinerate
    624 => true, // Mortality
    1026 => true, // Upwelling
    _ => false,
} } }
}
pub(crate) mod immediate {
use crate::cards::CardId as Form;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImmediateMagicRule {
    WardAndTransformSite { form: Form },
    NextStrikeDamageBonus { stacks: u8 },
    StrikeAndTransformSite { form: Form },
    TriggerDeathriteStealthAndDraw { draw: u8 },
    DamagePullAndDraw { damage: i16, draw: u8 },
    NextStrikeHealsAndDraw { draw: u8 },
    StrikeSiteAndDamageNearby { damage: i16 },
    DealOuterVoidSpellsKeepVoidwalkOrMonster,
    StealMinionWhileStealthed,
    SubmergeOrPullToVoid,
    AvatarUndefendableAndDrawOnAttack,
    DrawPerDistinctNearbyUndeadOrInstrument,
    EmpowerAlliesThisTurn { power: u8 },
    TargetDrawsAndTakesMaxCost { draw: usize },
    PreventPerNearbyAlly { reduction: u8 },
    AllyStrikesEachEnemyHere,
    SnatchNearbyArtifact,
    SubmergeTargetMinion,
    ExchangeLifeTotals,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinionRule {
    GiantsBanishKills { power: i8 },
    NearbyNonStrikeDamage { factor: i16 },
    ProtectionFromOrdinary,
    ManaPerNearbyEnemyAvatar { amount: u16 },
    ProtectAlliesFromSites { nearby: bool },
    WrapMovement { horizontal: bool, allies_here: bool },
    EnforceOwnerControl,
    KillKillersOtherAllies { nearby: bool },
    LeaveToken { token: OutputCard, on_damage: bool, on_move: bool },
    UntapOnFirstDamage,
    DiscardOnAvatarStrike { count: u8 },
    CastMinionsHere,
    AttackSubsurfaceNearby,
    WrapVerticalShots,
    BlockAlliedEntry,
    PreventNearbyAttacks { minions: bool, locations: bool },
    DamageOnDeparture { amount: i16 },
    GainDeadMinionPower,
}
impl crate::cards::CardId { pub(crate) fn minion_rule(self)->Option<MinionRule> { match self.0 {
    6 => Some(MinionRule::KillKillersOtherAllies { nearby: true }), // Accursed Albatross
    50 => Some(MinionRule::LeaveToken { token: Skeleton, on_damage: true, on_move: true }), // Army of the Dead
    118 => Some(MinionRule::GiantsBanishKills { power: 1 }), // Blunderbore
    267 => Some(MinionRule::NearbyNonStrikeDamage { factor: 2 }), // Doomsday Prophet
    288 => Some(MinionRule::ProtectionFromOrdinary), // Earl of the Ivory Towers
    335 => Some(MinionRule::ManaPerNearbyEnemyAvatar { amount: 2 }), // Finwife
    518 => Some(MinionRule::EnforceOwnerControl), // King Arthur
    591 => Some(MinionRule::DiscardOnAvatarStrike { count: 1 }), // Men of Leng
    660 => Some(MinionRule::CastMinionsHere), // Ominous Owl
    720 => Some(MinionRule::WrapMovement { horizontal: false, allies_here: false }), // Polar Bears
    721 => Some(MinionRule::WrapMovement { horizontal: false, allies_here: true }), // Polar Explorers
    738 => Some(MinionRule::AttackSubsurfaceNearby), // Putrid Presence
    919 => Some(MinionRule::GainDeadMinionPower), // Squirming Mass
    1019 => Some(MinionRule::BlockAlliedEntry), // Undesirables
    1068 => Some(MinionRule::PreventNearbyAttacks { minions: true, locations: true }), // White Hart
    1151 => Some(MinionRule::UntapOnFirstDamage), // Gnarled Laborers
    1154 => Some(MinionRule::ProtectAlliesFromSites { nearby: true }), // Highgate Guide
    1157 => Some(MinionRule::WrapMovement { horizontal: true, allies_here: false }), // Jussi Puffins
    1168 => Some(MinionRule::WrapVerticalShots), // Sissi Marksmen
    1169 => Some(MinionRule::DamageOnDeparture { amount: 2 }), // Slag Slug
_ => None,
} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotRule {
    Volley {
        count: Option<u16>,
        damage: i16,
        range: Option<u8>,
        redirect: bool,
        banish_recast: bool,
    },
    DisableAdjacent {
        damage: i16,
    },
    Explode {
        center: i16,
        adjacent: i16,
    },
    PierceAll {
        damage: i16,
    },
    PierceOptional {
        damage: [i16; 3],
    },
    Bounce {
        damage: [i16; 3],
    },
}
impl crate::cards::CardId { pub(crate) fn shot_rule(self)->Option<ShotRule> { match self.0 {
    41 => Some(ShotRule::Volley { count: None, damage: 1, range: None, redirect: false, banish_recast: false }), // Arcane Barrage
    74 => Some(ShotRule::Bounce { damage: [4, 2, 1] }), // Ball Lightning
    337 => Some(ShotRule::Explode { center: 4, adjacent: 2 }), // Fireball
    338 => Some(ShotRule::Volley { count: Some(3), damage: 1, range: None, redirect: false, banish_recast: false }), // Firebolts
    385 => Some(ShotRule::Volley { count: Some(1), damage: 1, range: None, redirect: false, banish_recast: true }), // Ghostfire
    446 => Some(ShotRule::PierceAll { damage: 2 }), // Heat Ray
    481 => Some(ShotRule::PierceOptional { damage: [3, 2, 1] }), // Ice Lance
    482 => Some(ShotRule::Volley { count: Some(3), damage: 1, range: Some(2), redirect: true, banish_recast: false }), // Ice Shards
    571 => Some(ShotRule::Volley { count: Some(3), damage: 1, range: None, redirect: false, banish_recast: false }), // Magic Missiles
    1110 => Some(ShotRule::DisableAdjacent { damage: 3 }), // Frostbolt
_ => None,
} } }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnArrival {
    #[cfg_attr(feature = "ecs-replay", serde(rename = "MayStrike"))]
    Strike,
    #[cfg_attr(feature = "ecs-replay", serde(rename = "MayFight"))]
    Fight,
    #[cfg_attr(feature = "ecs-replay", serde(rename = "MaySubmerge"))]
    Submerge,
}
use self::OnArrival::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotTrigger {
    DragOnHit { arrival: OnArrival },
    DistinctDirections { mana: u8, shots: u16, damage: i16 },
}
impl crate::cards::CardId { pub(crate) fn shot_trigger(self)->Option<ShotTrigger> { match self.0 {
    644 => Some(ShotTrigger::DragOnHit { arrival: Submerge }), // Nelly Longarms
    733 => Some(ShotTrigger::DragOnHit { arrival: Fight }), // Pudge Butcher
    1127 => Some(ShotTrigger::DistinctDirections { mana: 2, shots: 3, damage: 1 }), // Volcanic Eruption
_ => None,
} } }
pub(crate) mod selection {
/// The printed word "target" enables visibility checks and enemy Ward.
/// Both variants retain the same subject predicate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub enum Selection<T> {
    Choose(T),
    Target(T),
}

impl<T: Copy> Selection<T> {
    pub fn subject(self) -> T {
        match self {
            Self::Choose(subject) | Self::Target(subject) => subject,
        }
    }

    pub fn targeted(self) -> bool {
        matches!(self, Self::Target(_))
    }
}
}
pub(crate) mod entry_choice { use super::selection::Selection::{self,*}; use self::{Reach::*,Subject::*,Outcome::*};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Here,
    Adjacent,
    Nearby,
    Anywhere,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    AnyUnit,
    Minion,
    AlliedMinion,
    Rare,
    Demon,
    Giant,
    Undead,
    Evil,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Kill,
    Ward,
    Burrow,
    Disable,
    Strike,
    ReturnToHand,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptedGenesis {
    Select {
        reach: Reach,
        select: Selection<Subject>,
        optional: bool,
        outcome: Outcome,
    },
    AdjacentArea {
        damage: i16,
        disable: bool,
    },
    MayTeleportToLastKillerAndStrike,
    MoveWeakerHere {
        adjacent_site: bool,
        ignore_regions: bool,
        may_strike: bool,
    },
}
impl crate::cards::CardId { pub(crate) fn prompted_genesis(self)->Option<PromptedGenesis> { match self.0 {
    29 => Some(PromptedGenesis::Select { reach: Adjacent, select: Target(Rare), optional: false, outcome: Kill }), // Angry Mob
    77 => Some(PromptedGenesis::Select { reach: Here, select: Target(Minion), optional: true, outcome: Kill }), // Bane Widow
    93 => Some(PromptedGenesis::Select { reach: Nearby, select: Target(Evil), optional: false, outcome: Strike }), // Bitten
    94 => Some(PromptedGenesis::MayTeleportToLastKillerAndStrike), // Bitter Departed
    185 => Some(PromptedGenesis::MoveWeakerHere { adjacent_site: false, ignore_regions: false, may_strike: true }), // Clamor of Harpies
    242 => Some(PromptedGenesis::Select { reach: Adjacent, select: Target(Demon), optional: false, outcome: Kill }), // Demon Hunter
    330 => Some(PromptedGenesis::Select { reach: Here, select: Choose(Minion), optional: true, outcome: ReturnToHand }), // Fey Changeling
    387 => Some(PromptedGenesis::Select { reach: Nearby, select: Target(Giant), optional: false, outcome: Kill }), // Giant Killer
    415 => Some(PromptedGenesis::Select { reach: Adjacent, select: Target(Undead), optional: false, outcome: Burrow }), // Gravedigger
    531 => Some(PromptedGenesis::MoveWeakerHere { adjacent_site: true, ignore_regions: true, may_strike: false }), // Lacuna Entity
    1047 => Some(PromptedGenesis::Select { reach: Anywhere, select: Choose(AlliedMinion), optional: false, outcome: Ward }), // Virgin in Prayer
    1119 => Some(PromptedGenesis::Select { reach: Adjacent, select: Target(AnyUnit), optional: false, outcome: Disable }), // Frost Elemental
    1152 => Some(PromptedGenesis::AdjacentArea { damage: 1, disable: true }), // Hailstriker
_ => None,
} } } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryConstraint {
    Outerbound,
    ImmuneToDisable,
}
impl crate::cards::CardId { pub(crate) fn entry_constraint(self)->Option<EntryConstraint> { match self.0 {
    1143 => Some(EntryConstraint::ImmuneToDisable), // Arctic Fox
    1144 => Some(EntryConstraint::Outerbound), // A Yeti So Shy
_ => None,
} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZonePlan {
    CollectionForm { form: OutputCard, water: u8 },
    MortalToEvilFromHand,
    BindUntilSpellcaster { on_entry: bool },
    DrawDistinctEvilMinions { top: u8, up_to: u8 },
    LinkContiguousSites { water: bool },
    RevealAndBanish { caster_chooses_if_evil: bool },
    BanishNamedSpellFromOpponentZones,
    DestroyChosenAlliedSitesAndContents,
    Sequence { first: ZoneAction, then: Option<ZoneContinuation> },
    LinkTwoSites,
    MayTransformFromTop { look: u8 },
    DisableThenMayTransformAtStart { form: OutputCard },
    MatchSacrificesByType,
}

/// A pull chooses a single-square surface unit after the site is targeted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullSite {
    Water,
    Land,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullSubject {
    AbovegroundUnit,
    SurfaceMinion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdjacentPull {
    pub destination: PullSite,
    pub subject: PullSubject,
}

/// The cast target can be lost before resolution. A valid target with no
/// eligible candidate skips only this action. A choice suspends the sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionDecision {
    Cancel,
    Skip,
    Choose,
}

impl SelectionDecision {
    pub const fn classify(valid_target: bool, has_candidates: bool) -> Self {
        match (valid_target, has_candidates) {
            (false, _) => Self::Cancel,
            (true, false) => Self::Skip,
            (true, true) => Self::Choose,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneAction {
    PullAdjacent(AdjacentPull),
    RecycleUniques,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneContinuation {
    Draw,
}
use self::{PullSite::*, PullSubject::*, ZoneAction::*, ZoneContinuation::*};
impl crate::cards::CardId { pub(crate) fn zone_plan(self)->Option<ZonePlan> { match self.0 {
    9 => Some(ZonePlan::RevealAndBanish { caster_chooses_if_evil: true }), // Accusation
    92 => Some(ZonePlan::BindUntilSpellcaster { on_entry: false }), // Bind Evil
    97 => Some(ZonePlan::DrawDistinctEvilMinions { top: 7, up_to: 3 }), // Black Mass
    324 => Some(ZonePlan::BanishNamedSpellFromOpponentZones), // Feast for Crows
    396 => Some(ZonePlan::CollectionForm { form: HorribleHybrids, water: 4 }), // Gilman House
    580 => Some(ZonePlan::LinkContiguousSites { water: true }), // Marine Voyage
    603 => Some(ZonePlan::LinkContiguousSites { water: false }), // Minecart Madness
    617 => Some(ZonePlan::DisableThenMayTransformAtStart { form: HorribleHybrids }), // Monstermorphosis
    691 => Some(ZonePlan::Sequence { first: RecycleUniques, then: Some(Draw) }), // Pendragon Legacy
    779 => Some(ZonePlan::Sequence { first: PullAdjacent(AdjacentPull { destination: Water, subject: AbovegroundUnit }), then: Some(Draw) }), // Riptide
    812 => Some(ZonePlan::DestroyChosenAlliedSitesAndContents), // Scorched Earth
    836 => Some(ZonePlan::BindUntilSpellcaster { on_entry: true }), // Shackled Demon
    839 => Some(ZonePlan::MayTransformFromTop { look: 5 }), // Shapeshift
    857 => Some(ZonePlan::MortalToEvilFromHand), // Sinister Pond
    946 => Some(ZonePlan::MatchSacrificesByType), // Symmetric Suffering
    1062 => Some(ZonePlan::LinkTwoSites), // Waypoint Portal
_ => None,
} } }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum TerrainRule {
SubmergeOnWaterEntryAndReturn,
SummonSpiritWithChargeAndReturn,
BanishDeadMinionToPreventSiteDamage,
BurrowSpiritOrUndeadOnLand,
DestroyAndBlockSitePlay,
PlayAtlasTopAndDoubleIncome,
SilenceMortalsAsBeasts,
SpellDrawLimit(u8),
TapForMana(u8),
GrantVoidTraversal,
ShieldBeastsFromEnemyTargets,
}
impl crate::cards::CardId { pub(crate) fn terrain_rule(self)->Option<TerrainRule> { match self.0 {
    136 => Some(TerrainRule::SilenceMortalsAsBeasts), // Bower of Bliss
    308 => Some(TerrainRule::SummonSpiritWithChargeAndReturn), // Evil Presence
    379 => Some(TerrainRule::SpellDrawLimit(1)), // Garden of Eden
    467 => Some(TerrainRule::TapForMana(1)), // Homecoming
    581 => Some(TerrainRule::SubmergeOnWaterEntryAndReturn), // Mariner's Curse
    623 => Some(TerrainRule::BanishDeadMinionToPreventSiteDamage), // Mortal Soil
    713 => Some(TerrainRule::GrantVoidTraversal), // Planar Gate
    768 => Some(TerrainRule::BurrowSpiritOrUndeadOnLand), // Rest in Peace
    800 => Some(TerrainRule::DestroyAndBlockSitePlay), // Salt the Earth
    905 => Some(TerrainRule::PlayAtlasTopAndDoubleIncome), // Sow the Earth
    1036 => Some(TerrainRule::ShieldBeastsFromEnemyTargets), // Varmint Warrens
_ => None,
} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BattleRule {
    AttackUnits { limit: usize },
    MoveAttackedAllyAdjacent,
    BoostDefender { power: i8 },
    TeleportWhenAttackedNearby,
    ForbidAttackAndDefense,
    DrawOnAvatarStrikeUnlessPaid { life: i16 },
}
impl crate::cards::CardId { pub(crate) fn battle_rule(self)->Option<BattleRule> { match self.0 {
    262 => Some(BattleRule::MoveAttackedAllyAdjacent), // Dodge Roll
    451 => Some(BattleRule::ForbidAttackAndDefense), // Hellstar
    496 => Some(BattleRule::DrawOnAvatarStrikeUnlessPaid { life: 3 }), // Interrogator
    512 => Some(BattleRule::AttackUnits { limit: 3 }), // Karkemish Chimera
    1029 => Some(BattleRule::BoostDefender { power: 4 }), // Valor
    1077 => Some(BattleRule::TeleportWhenAttackedNearby), // Wills-o'-the-Wisp
_ => None,
} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermanentRule {
    OpponentBuries {
        water: bool,
        draw: u8,
    },
    TreasureOnResummon {
        count: u8,
        escape_on_death: bool,
    },
    HideSoul {
        turns: u8,
    },
    KillHereAndAdjacent,
    ToggleBurialHere,
    ConjureBrokenArms,
    OpponentStepsLeavingTreasure {
        steps: u8,
    },
    ConjureTreasureOnEnemySite,
    SacrificeAtSiteInsteadOfDeathOnce,
    OpenArmsMarket {
        discount: u16,
    },
    OccupyAll {
        minimum_voids: u32,
        ignore_sites: bool,
    },
    OpponentDrawsOnNearbyTap {
        spells: usize,
    },
}
impl crate::cards::CardId { pub(crate) fn permanent_rule(self)->Option<PermanentRule> { match self.0 {
    22 => Some(PermanentRule::SacrificeAtSiteInsteadOfDeathOnce), // Altar of Malachai
    83 => Some(PermanentRule::ConjureBrokenArms), // Battlefield
    150 => Some(PermanentRule::OpponentBuries { water: false, draw: 2 }), // Buried Treasure
    287 => Some(PermanentRule::OpenArmsMarket { discount: 1 }), // Dwarven Forge
    321 => Some(PermanentRule::OpponentDrawsOnNearbyTap { spells: 1 }), // False Idol
    529 => Some(PermanentRule::HideSoul { turns: 3 }), // Koschei's Egg
    692 => Some(PermanentRule::KillHereAndAdjacent), // Pendulum of Peril
    937 => Some(PermanentRule::OpponentBuries { water: true, draw: 2 }), // Sunken Treasure
    1017 => Some(PermanentRule::ToggleBurialHere), // Undertaker Engine
    1098 => Some(PermanentRule::OccupyAll { minimum_voids: 5, ignore_sites: true }), // Yog-Sothoth
    1178 => Some(PermanentRule::OpponentStepsLeavingTreasure { steps: 5 }), // Loot Goblin
    1179 => Some(PermanentRule::ConjureTreasureOnEnemySite), // Pirates
    1181 => Some(PermanentRule::TreasureOnResummon { count: 5, escape_on_death: true }), // Sindbad
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn court_guest(self)->bool { match self.0 {
96 => true, // Black Knight
116 => true, // Blue Knight
142 => true, // Brother Knight
224 => true, // Dame Britomart
234 => true, // Death Knight
518 => true, // King Arthur
693 => true, // Penitent Knight
737 => true, // Purple Knight
860 => true, // Sir Agravaine
861 => true, // Sir Balin
862 => true, // Sir Bedivere
863 => true, // Sir Bors the Younger
864 => true, // Sir Gaheris
865 => true, // Sir Galahad
866 => true, // Sir Gareth
867 => true, // Sir Gawain
868 => true, // Sir Ironside
869 => true, // Sir Kay
870 => true, // Sir Lamorak
871 => true, // Sir Lancelot
872 => true, // Sir Mordred
873 => true, // Sir Morien
874 => true, // Sir Pelleas
875 => true, // Sir Pellinore
876 => true, // Sir Perceval
877 => true, // Sir Priamus
878 => true, // Sir Tom Thumb
879 => true, // Sir Tristan
880 => true, // Sir Yvain
970 => true, // The Green Knight
1032 => true, // Vanguard Knights
1041 => true, // Verdant Knight
1069 => true, // White Knight
1097 => true, // Yellow Knight
_=>false,} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquipmentRule {
    BackRowCourt { draw: u8 },
    CapNearbyStrikes { amount: i16 },
    DisableBearer { enemy_allowed: bool },
    BearerIgnoresSites,
    SilenceAndReattach,
    PreventAlliedDamage { break_at: i16 },
    NearbyStrikes { mandatory: bool, factor: i16 },
    Spellcaster { power_per_cast: i16 },
    LevelOnMatchingCost { draw: u8, win_at: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponCost {
    OnceOnYourTurn,
    TapBearerAndAlly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponTarget {
    AdjacentMinion,
    UnitWithinTwoSteps,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Weapon {
    pub cost: WeaponCost,
    pub target: WeaponTarget,
    pub damage: i16,
}
impl crate::cards::CardId { pub(crate) fn equipment_rule(self)->Option<EquipmentRule> { match self.0 {
    404 => Some(EquipmentRule::CapNearbyStrikes { amount: 2 }), // Golden Harp
    503 => Some(EquipmentRule::DisableBearer { enemy_allowed: true }), // Iron Shackles
    516 => Some(EquipmentRule::BearerIgnoresSites), // Key to the City
    573 => Some(EquipmentRule::SilenceAndReattach), // Magnetic Muzzle
    577 => Some(EquipmentRule::PreventAlliedDamage { break_at: 3 }), // Makeshift Barricade
    583 => Some(EquipmentRule::NearbyStrikes { mandatory: true, factor: 2 }), // Mask of Mayhem
    594 => Some(EquipmentRule::Spellcaster { power_per_cast: 1 }), // Merlin's Staff
    972 => Some(EquipmentRule::LevelOnMatchingCost { draw: 1, win_at: 8 }), // The Immortal Throne
    980 => Some(EquipmentRule::BackRowCourt { draw: 1 }), // The Round Table
_ => None,
} } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncounterRule {
    SacrificeMortalToSummonFromHand,
    PullAcrossWater { damage: i16 },
    ThrowWeakerAllyOnce,
    StealWithoutBreakingStealth,
    PullAdjacentKiller,
    ShootOrGainSpellcaster { damage: i16 },
    ConjureBrokenArtifact,
    QuestSite { opponent_chooses: bool },
    BeastCompanion { adjacent_power: i16 },
    RaiseMortalOrArtifactThenShuffleSelf,
    Frozen { turns: u8 },
    RaiseNearbyVoidwalkers,
    ConfineNearbyEnemies,
    RevealHandInMovementRange,
    MirrorUndefendedLoss,
    MayDrawWhenBehind,
    StrikeAfterAdjacentAttack,
    DestroySiteAndBurrowOnAvatarStrike,
    DrawOnStrongestKill,
}
impl crate::cards::CardId { pub(crate) fn encounter_rule(self)->Option<EncounterRule> { match self.0 {
    587 => Some(EncounterRule::ConfineNearbyEnemies), // Maze Minotaur
    589 => Some(EncounterRule::PullAdjacentKiller), // Megalurker
    619 => Some(EncounterRule::SacrificeMortalToSummonFromHand), // Moon Clan Werewolf
    621 => Some(EncounterRule::MirrorUndefendedLoss), // Mordric Druids
    661 => Some(EncounterRule::ShootOrGainSpellcaster { damage: 1 }), // One-shot Wizard
    672 => Some(EncounterRule::PullAcrossWater { damage: 1 }), // Ormund Harpooneers
    742 => Some(EncounterRule::MayDrawWhenBehind), // Queen of Midland
    810 => Some(EncounterRule::ConjureBrokenArtifact), // Scavenging Fiend
    851 => Some(EncounterRule::ThrowWeakerAllyOnce), // Siege Giant
    860 => Some(EncounterRule::StrikeAfterAdjacentAttack), // Sir Agravaine
    861 => Some(EncounterRule::DestroySiteAndBurrowOnAvatarStrike), // Sir Balin
    875 => Some(EncounterRule::DrawOnStrongestKill), // Sir Pellinore
    876 => Some(EncounterRule::QuestSite { opponent_chooses: true }), // Sir Perceval
    880 => Some(EncounterRule::BeastCompanion { adjacent_power: 2 }), // Sir Yvain
    900 => Some(EncounterRule::StealWithoutBreakingStealth), // Sneak Thief
    943 => Some(EncounterRule::RevealHandInMovementRange), // Swiven Scout
    974 => Some(EncounterRule::RaiseMortalOrArtifactThenShuffleSelf), // The Lady of the Lake
    985 => Some(EncounterRule::Frozen { turns: 3 }), // Thing in the Ice
    1015 => Some(EncounterRule::RaiseNearbyVoidwalkers), // Ultimate Horror
_ => None,
} } }
pub(crate) fn damage_traps() -> impl Iterator<Item=(usize,crate::effects::TrapAbility)> {
    use crate::{cards::Thresholds, effects::{TrapAbility, TrapEffect, TrapDamage}};
    [
        (1126, TrapAbility { mana: 1, thresholds: Thresholds { fire: 0, ..Thresholds::default() }, effect: TrapEffect::Damage(TrapDamage::UnitHere(3)) }), // Spike Trap
        (1131, TrapAbility { mana: 4, thresholds: Thresholds { fire: 0, ..Thresholds::default() }, effect: TrapEffect::Damage(TrapDamage::OtherAdjacentLocation(3)) }), // Combusting Busts
        (1132, TrapAbility { mana: 1, thresholds: Thresholds { fire: 0, ..Thresholds::default() }, effect: TrapEffect::Damage(TrapDamage::AdjacentMinions(1)) }), // Sulfur Vents
        (1134, TrapAbility { mana: 7, thresholds: Thresholds { fire: 3, ..Thresholds::default() }, effect: TrapEffect::Damage(TrapDamage::SurfaceMinions(20)) }), // Supervolcano
    ].into_iter()
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct Grid(pub &'static [(i8, i8, i16)]);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningRule {
    Hand {
        sites: u8,
        spells: u8,
        sites_in_spellbook: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarActivation {
    TapDraw { spells: u8 },
    SummonHere { token: OutputCard, mana: u8, once: bool },
    WardNewMinion { mana: u8 },
    StepTowardClosestEvil { may_brand_enemy: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryCommand {
    PrivateHand { spells: u8 },
    PreviousPlayerControlsNextTurn { include_self: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteArrival {
    ChoosePermanentAffinity { elements: u8 },
    EnemyLifePerNearbySite { loss: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteSacrifice {
    DestroySite { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtlasSpell {
    DrawThenMayPlay { draw: u8, water: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerrainPolicy {
    EnterUnderOpponent,
    BlockSummons { here: bool, front: bool },
    BlockGroundBorder { top: bool },
    ForbidEntry { min_power: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitTrait {
    AllTypesAndElements { suppressed_elements: u8 },
    PreventMinionUntap { exclude_source: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactIncome {
    InVoid { mana: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteEngagement {
    FightHere {
        attack: bool,
        defend: bool,
        once: bool,
    },
    DiscardSpellOnSuccess {
        first_only: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndSiteRemoval {
    MayBanishAdjacent { except_avatar: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteCasterGrant {
    ThisTurn { air: u8, next_magic_discount: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtlasReplacement {
    ColumnFromControllers { start_at_home: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarCastMode {
    HandMagicAsSpirit { power_per_cost: i16 },
    BanishCemeteryMagicCopyOne { offerings: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionRule {
    SummonThenFlip {
        first_turn_site_action: Companion,
        tap: Companion,
        enemy_entry_damage: i16,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtlasPlay {
    TopAdjacentOnly { move_there: bool },
    ReplaceRubble { fill_void_after_earth: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteStack {
    Foundation {
        group: u8,
    },
    Crown {
        group: u8,
        draw: u8,
        may_cast_free: bool,
    },
    BanishForCollectionSite {
        rarity: PriceRarity,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceRarity {
    Ordinary,
    Exceptional,
    Elite,
    Unique,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationPrice {
    Rarity {
        target: PriceRarity,
        nearby: bool,
        less: u8,
    },
    Dragon {
        less: u8,
        waive_threshold: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiggingGrant {
    AllMinions { earth: u8 },
    AlliedOnSites { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionAccessRule {
    Tax { mana: u8 },
    RipToDraw { require_control: bool },
    SacrificeHereCast { minion: OutputCard, submerged: bool },
    SummonAtAvatar { minion: OutputCard, count: u8, charge: bool },
    NewSiteDrain { heal: i16, loss: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liability {
    SiteControllerUnspent { loss_per_mana: i16 },
    ControllerLoss { life: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteUpkeep {
    LoseLifeGainMana { loss: i16, mana: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactPull {
    StepTowardSource {
        include_bearer: bool,
        same_region: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipmentPermission {
    PickUpCarried { maximum_cost: u8 },
    CastOnAnyUnit { include_avatar: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeRule {
    ConnectOpposite,
    Forbid { crossing: bool, shifting: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaSilence {
    Affected { sites: bool, artifacts: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastReaction {
    CasterLoses { elite: u8, unique: u8 },
    NearbyAvatarLoss { per_spell: i16 },
    MayRepeatRiverGenesis { diagonal: bool },
    EnemyMagicApproachStrike { diagonal_strike: bool },
    BearerMayDamageNearby { damage: i16, heal: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummonModifier {
    Surcharge { rarity: PriceRarity, mana: u8 },
    BanishUnlessHandCast { diagonal: bool },
    UndergroundAmbush { safe: bool, enemy_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopAccess {
    ReadOwnMagic { include_start: bool },
    RevealMinionsHere { evil_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ambush {
    KillMortal { silence_first: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrySpell {
    DealMinionsToRow {
        back: bool,
        charge_at_deaths_door: bool,
    },
    TokensAtBorders {
        token: OutputCard,
        diagonal: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteFlight {
    ToVacancy {
        air: u8,
        diagonal: bool,
        once_per_turn: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyShape {
    Expand {
        void_only: bool,
        power_per_location: i16,
    },
    SquareTwoByTwo,
    OuterRing,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteOverlap {
    AdditionalVoid,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteExchange {
    OnEntry { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteContact {
    KillEnteringMinion { spare_airborne: bool },
    CrossingDamage { enemies_only: bool, amount: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travel {
    TrailThisTurn {
        movement: i8,
        prevent_interception: bool,
        damage: i16,
    },
    AllyFires {
        move_shooter: bool,
        arrival: OnArrival,
    },
    TapBearerToFire {
        move_shooter: bool,
        arrival: OnArrival,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncounterGenesis {
    Banish {
        demons: bool,
        spirits: bool,
        auras: bool,
        diagonal: bool,
    },
    FightTwoEnemyMinions {
        diagonal: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitAction {
    BreakStealthDestroyOthers { site: bool, artifacts: bool },
    TapThrowForCost { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndMovement {
    MayCrossTopBottom { gain_stealth: bool },
    TakeArtifact { loose_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitResponse {
    OnAttackBankRemainingMana { enemy_only: bool },
    FromVoidMaySummonSpirit { either_cemetery: bool },
    DestroyStruckSite { other_minions: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiftAction {
    SplitAndDamageNearRubble {
        earth: u8,
        fire: u8,
        mana: u16,
        damage: i16,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionEntry {
    CastAlphaBeastHere { disable_until_next_start: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tether {
    FollowAvatar {
        summon_here: bool,
        prevent_separation: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterPursuit {
    FightOnArrival { enemies_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unburrow {
    MayRepeatDesertGenesis { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelocationSpell {
    TeleportAllyToSurface,
    TeleportAllyThenDraw {
        diagonal: bool,
        draw: u8,
    },
    StepToWaterThenSubmerge {
        diagonal: bool,
    },
    ExchangeLocations {
        minions: bool,
        artifacts: bool,
    },
    DiagonalTeleport {
        minions: bool,
        artifacts: bool,
        auras: bool,
    },
    PushSurfaceCardinal {
        artifacts: bool,
        auras: bool,
    },
    RotateSurfaceSquare {
        artifacts: bool,
        auras: bool,
    },
    FloodLineFromAlliedWater {
        enemies_only: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CourtRule {
    DisableCourtsUntilNextStart { exclude_source: bool },
    DisableHostSite { surface_only: bool },
    SurchargeByRarity { elite: u16, unique: u16 },
    CasterSurcharge { nearby: u16 },
    FirstNewElementDiscount { amount: u16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawEffect {
    TapStrongest { untapped_only: bool },
    NearbyLifeLoss { per_draw: u16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeControl {
    BanishDeadCopyUntilNextStart { both_cemeteries: bool },
    AvatarDiscardToControl { diagonal: bool },
    MayGiveToHostForNextTurnTruce { other_controller: bool },
    ControlHereWhilePresent { tapped_only: bool },
    NextAvatarStrikePullBothHere { allied_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveCycle {
    CaptureOnEntryRestoreOnDeath { banish_source: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationRule {
    AnimateAdjacentArtifacts { power: i16 },
    TapToControlAndAnimateAtCost { diagonal: bool },
    OnCastMayAnimateAuraUntilNextStart { same_region: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkedReward {
    BanishAtMarkForTreasure { count: u8, exclude_center: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapBonus {
    MarkedDocuments { distinct: bool, movement: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlunderRule {
    OnAttack { spells: usize },
    OnEnemyAttackKill { spells: usize },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resurrection {
    RandomDeadMinion { banish_if_no_location: bool },
    EachMaySummonHere { nonactive_first: bool },
    MayReturnHereOnSitePlay { element: u8 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentCast {
    OnceCastDeadAsUndeadBanishOnDeath { spellcaster_bearer: bool },
    OnceCastCollectionMagicAtEnemyCaster { location: bool, site: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inheritance {
    BanishAllyToCastHereWithPowerAndAbilities { evil_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactCopy {
    ConjureCarriedCopy {
        allow_void: bool,
        enter_tapped: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevealGenesis {
    HideCarriableUnderSite { diagonal: bool },
    RevealOpponentHand { may_banish: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SightTrigger {
    OpponentSees { hand: bool, book: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mortality {
    OnNearbyEvilDeath { life: i16 },
    HealBearerAndBanishSelf { minions_only: bool },
    LifeLossPerNearbySite { amount: i16 },
    BanishKilledMinionAndCopies { search_owner: bool },
    ReturnOtherAllyInstead { diagonal: bool },
    GenesisAlsoDeathrite { include_depths: bool },
    HealSurvivingDamage { fully: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteDefence {
    PreventEnemyDestruction { diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrikeRider {
    BonusPerTrait {
        amount: i16,
        evil: bool,
        bearer: bool,
        caster: bool,
        voidwalk: bool,
        submerge: bool,
        burrowing: bool,
        frog: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttackKill {
    DrawSpells { count: usize, optional: bool },
    UntapBearer { enemy_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AimCost {
    Tap,
    OncePerTurn,
    OncePerGame,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AimEffect {
    Projectile(i16),
    Volley(i16),
    LethalArea(Grid),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aim {
    pub cost: AimCost,
    pub effect: AimEffect,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Burst {
    SacrificeSiteOnEntry { grid: Grid },
    StartDamageOthers { grid: Grid },
    DiscardSiteForBlast { grid: Grid, destroy: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaDamage {
    OtherNearbyMinionsLethal { damage: i16 },
    EnemiesFromCasterOrWard { centre: i16, side: i16, corner: i16 },
    LocationWithinTwoSteps { damage: i16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellPlan {
    DestroyOwnedOrControlledThenExplode {
        damage: i16,
    },
    RedirectNearbyAlliesUntilNextTurn {
        ward: bool,
    },
    EnemySurfaceMinions {
        damage: i16,
        cemetery_then_banish: bool,
    },
    AllyPowerThisTurn {
        power: i8,
    },
    StepAlliedMinion {
        cemetery_then_banish: bool,
    },
    StrikeAdjacentEnemy {
        any_ally: bool,
        banish_evil: bool,
    },
    DamageNearbyMinion {
        damage: i16,
        any_ally: bool,
    },
    StealthAlliedMinions {
        draw: u8,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialAction {
    BanishFromCemeteryForStealthAndDisableImmunity {
        mana: u8,
    },
    TransformMortalOrBearFromHand {
        water: u8,
        untap: bool,
    },
    PickupAdjacentEnemies {
        weaker_only: bool,
        disable: bool,
    },
    Fight {
        each_nearby: bool,
        defer_death: bool,
    },
    CastMinionsToThisVoid {
        grant_voidwalk: bool,
    },
    MayUnburrowOnEnemyEntry {
        allied_site: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RandomEvent {
    BearerExtraRolls {
        extra: u8,
    },
    StartTeleport {
        include_void: bool,
    },
    TapOtherHereD20 {
        minimum: u16,
        draw: usize,
    },
    DeathDiscard {
        opponent: bool,
    },
    EndDiscardNearbyAvatars {
        include_self: bool,
    },
    DamageUnitAtLocation {
        amount: i16,
    },
    StartMutation {
        airborne: bool,
        ranged: bool,
        lethal: bool,
        power: i16,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovementTrap {
    FlingAtopUnit { mana: u8, diagonal: bool },
    ExchangeSites { mana: u8, diagonal: bool },
    SweepSurface { mana: u8, forward: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteEvent {
    ReactivateAdjacentTrap {
        discount: u8,
    },
    FirstAvatarStopDrawAndSkip {
        draw: u8,
    },
    PullWaterBodyOneStep {
        minions_only: bool,
    },
    NearbyAngelOrWardAffinity {
        air: u8,
        earth: u8,
        fire: u8,
        water: u8,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelicEvent {
    TapHereToRoll {
        damage: i16,
    },
    StretchStruckAvatar {
        life_per_location: i16,
    },
    EndTurnCountdown {
        counters: u8,
        quadrant: [[i16; 3]; 3],
    },
    TapCurseAvatar {
        tax: u8,
        loss: i16,
        penalty: i16,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapRule {
    RollBoulderFromCollection {
        mana: u8,
    },
    DestroyAdjacentMinion {
        mana: u8,
        disabled: bool,
        immobile: bool,
    },
    TapMinionsAtAdjacentSite {
        mana: u8,
        skip_untap: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryChoice {
    StealthNearbyAlly { optional: bool, other_only: bool },
    ProhibitSpellUntilNextTurn { include_minions: bool },
    StealRandomSpellUntilDeparture { opponent: bool },
    CageMinions { max_power: i16 },
    StitchFromOneCemetery { limit: u8 },
    CastOrdinaryMagicAndBanish { either_cemetery: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    ReplaceAttackWithRescue { mortals_only: bool },
    ConstrictUntilUntapKill { may_step: bool },
    RestingDisable { here: bool, forward: bool },
    RangedDuringBasicMove { include_origin: bool },
    TargetPriority { source: u8, site: u8, occupant: u8 },
    TapNextFreeCastHere { dragon_only: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEvent {
    EndAttachIfAbandoned { diagonal: bool },
    StartMoveKillOtherMinions { tap: bool, diagonal: bool },
    StartDrawIfEquipped { cards: u8 },
    EndDieUnlessAttacked { unless_fought: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvatarAction {
    TapRandomDamageByAirCast { exclude_self: bool, diagonal: bool },
    FlyFromAirSite { once_per_turn: bool, diagonal: bool },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastResponse {
    CopyNearbyMagic {
        once_per_turn: bool,
        diagonal: bool,
    },
    WardSingleChosenAlliedMinion {
        bearer_only: bool,
    },
    BeastOrFaerieOnAffectedSite {
        spells: usize,
        dispel_on_attack: bool,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellSequence {
    RandomFreeCopyThenOffer { magic_only: bool, next_player: bool },
    RearrangeTwoByTwo { burrow: bool },
    SacrificeCasterOrLoseHalf { round_up: bool, draw: u8 },
    FloodRealmAndSubmerge { spare_one_per_type: bool },
}
impl crate::cards::CardId { pub(crate) fn spell_sequence(self)->Option<SpellSequence> { match self.0 {
    175 => Some(SpellSequence::RandomFreeCopyThenOffer { magic_only: false, next_player: true }), // Chaoswish
    289 => Some(SpellSequence::RearrangeTwoByTwo { burrow: true }), // Earthquake
    678 => Some(SpellSequence::SacrificeCasterOrLoseHalf { round_up: true, draw: 3 }), // Pact with the Devil
    966 => Some(SpellSequence::FloodRealmAndSubmerge { spare_one_per_type: true }), // The Flood
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn cast_response(self)->Option<CastResponse> { match self.0 {
    128 => Some(CastResponse::WardSingleChosenAlliedMinion { bearer_only: true }), // Book of Blessings
    667 => Some(CastResponse::CopyNearbyMagic { once_per_turn: true, diagonal: true }), // Orb of Ba'al Berith
    945 => Some(CastResponse::BeastOrFaerieOnAffectedSite { spells: 1, dispel_on_attack: true }), // Sylvan Splendor
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn avatar_action(self)->Option<AvatarAction> { match self.0 {
    63 => Some(AvatarAction::FlyFromAirSite { once_per_turn: true, diagonal: true }), // Avatar of Air
    906 => Some(AvatarAction::TapRandomDamageByAirCast { exclude_self: true, diagonal: true }), // Sparkmage
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn turn_event(self)->Option<TurnEvent> { match self.0 {
    573 => Some(TurnEvent::EndAttachIfAbandoned { diagonal: true }), // Magnetic Muzzle
    736 => Some(TurnEvent::StartMoveKillOtherMinions { tap: true, diagonal: false }), // Purge Juggernaut
    759 => Some(TurnEvent::EndDieUnlessAttacked { unless_fought: false }), // Redcap Powries
    862 => Some(TurnEvent::StartDrawIfEquipped { cards: 1 }), // Sir Bedivere
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn interaction(self)->Option<Interaction> { match self.0 {
    104 => Some(Interaction::TargetPriority { source: 3, site: 2, occupant: 1 }), // Blasted Oak
    153 => Some(Interaction::TapNextFreeCastHere { dragon_only: true }), // Caelestis
    224 => Some(Interaction::ReplaceAttackWithRescue { mortals_only: true }), // Dame Britomart
    460 => Some(Interaction::RestingDisable { here: true, forward: true }), // Hillock Basilisk
    889 => Some(Interaction::RangedDuringBasicMove { include_origin: true }), // Skirmishers of Mu
    1007 => Some(Interaction::ConstrictUntilUntapKill { may_step: true }), // Tringh Constrictor
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn entry_choice(self)->Option<EntryChoice> { match self.0 {
    155 => Some(EntryChoice::CageMinions { max_power: 2 }), // Cage of Sidrak
    479 => Some(EntryChoice::ProhibitSpellUntilNextTurn { include_minions: true }), // Hyter Sprites
    709 => Some(EntryChoice::StealRandomSpellUntilDeparture { opponent: true }), // Pith Imp
    888 => Some(EntryChoice::CastOrdinaryMagicAndBanish { either_cemetery: true }), // Skeleton Mage
    927 => Some(EntryChoice::StitchFromOneCemetery { limit: 3 }), // Stitched Abomination
    942 => Some(EntryChoice::StealthNearbyAlly { optional: false, other_only: true }), // Swindler Troupe
    1004 => Some(EntryChoice::StealthNearbyAlly { optional: true, other_only: false }), // Treetop Hideout
_ => None,
} } }
pub(crate) const COLLECTION_BOULDER: crate::cards::CardId = crate::cards::CardId(785);
impl crate::cards::CardId { pub(crate) fn trap_rule(self)->Option<TrapRule> { match self.0 {
    1128 => Some(TrapRule::DestroyAdjacentMinion { mana: 1, disabled: true, immobile: true }), // Icicle Dome
    1130 => Some(TrapRule::TapMinionsAtAdjacentSite { mana: 1, skip_untap: true }), // Deep Snow
    1136 => Some(TrapRule::RollBoulderFromCollection { mana: 6 }), // Bouldermaw
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn relic_event(self)->Option<RelicEvent> { match self.0 {
    266 => Some(RelicEvent::EndTurnCountdown { counters: 6, quadrant: [[20, 8, 4], [8, 4, 2], [4, 2, 0]] }), // Doomsday Device
    785 => Some(RelicEvent::TapHereToRoll { damage: 4 }), // Rolling Boulder
    979 => Some(RelicEvent::StretchStruckAvatar { life_per_location: 1 }), // The Rack
    1084 => Some(RelicEvent::TapCurseAvatar { tax: 1, loss: 2, penalty: 3 }), // Witch
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_event(self)->Option<SiteEvent> { match self.0 {
    568 => Some(SiteEvent::PullWaterBodyOneStep { minions_only: true }), // Maelström
    964 => Some(SiteEvent::NearbyAngelOrWardAffinity { air: 1, earth: 1, fire: 1, water: 1 }), // The Empyrean
    1039 => Some(SiteEvent::FirstAvatarStopDrawAndSkip { draw: 3 }), // Vaults of Zul
    1135 => Some(SiteEvent::ReactivateAdjacentTrap { discount: 1 }), // Trapper's Rest
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn movement_trap(self)->Option<MovementTrap> { match self.0 {
    1129 => Some(MovementTrap::FlingAtopUnit { mana: 1, diagonal: true }), // Springstem Meadow
    1133 => Some(MovementTrap::SweepSurface { mana: 2, forward: true }), // Avalanche
    1159 => Some(MovementTrap::ExchangeSites { mana: 2, diagonal: false }), // Landslide
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn random_event(self)->Option<RandomEvent> { match self.0 {
    204 => Some(RandomEvent::EndDiscardNearbyAvatars { include_self: true }), // Court Jester
    442 => Some(RandomEvent::StartTeleport { include_void: true }), // Hauntless Head
    444 => Some(RandomEvent::StartTeleport { include_void: true }), // Headless Haunt
    549 => Some(RandomEvent::DamageUnitAtLocation { amount: 3 }), // Lightning Bolt
    562 => Some(RandomEvent::BearerExtraRolls { extra: 1 }), // Lucky Charm
    724 => Some(RandomEvent::DeathDiscard { opponent: true }), // Pookas
    774 => Some(RandomEvent::StartMutation { airborne: true, ranged: true, lethal: true, power: 3 }), // Ribble Boggart
    799 => Some(RandomEvent::TapOtherHereD20 { minimum: 14, draw: 3 }), // Salmon of Knowledge
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn special_action(self)->Option<SpecialAction> { match self.0 {
    106 => Some(SpecialAction::Fight { each_nearby: true, defer_death: true }), // Blaze of Glory
    119 => Some(SpecialAction::PickupAdjacentEnemies { weaker_only: true, disable: true }), // Bodach Bogeyman
    284 => Some(SpecialAction::Fight { each_nearby: false, defer_death: false }), // Duel
    561 => Some(SpecialAction::CastMinionsToThisVoid { grant_voidwalk: true }), // Lucid Dreamers
    1123 => Some(SpecialAction::MayUnburrowOnEnemyEntry { allied_site: true }), // Pass-plug Serpent
    1143 => Some(SpecialAction::BanishFromCemeteryForStealthAndDisableImmunity { mana: 1 }), // Arctic Fox
    1145 => Some(SpecialAction::TransformMortalOrBearFromHand { water: 2, untap: true }), // Bearserker
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn spell_plan(self)->Option<SpellPlan> { match self.0 {
    249 => Some(SpellPlan::DestroyOwnedOrControlledThenExplode { damage: 3 }), // Detonate
    299 => Some(SpellPlan::RedirectNearbyAlliesUntilNextTurn { ward: true }), // Enduring Faith
    637 => Some(SpellPlan::EnemySurfaceMinions { damage: 1, cemetery_then_banish: true }), // Murder of Crows
    677 => Some(SpellPlan::AllyPowerThisTurn { power: 2 }), // Overpower
    823 => Some(SpellPlan::StepAlliedMinion { cemetery_then_banish: true }), // Second Wind
    897 => Some(SpellPlan::StrikeAdjacentEnemy { any_ally: true, banish_evil: true }), // Smite
    1005 => Some(SpellPlan::DamageNearbyMinion { damage: 3, any_ally: true }), // Trial by Fire
    1033 => Some(SpellPlan::StealthAlliedMinions { draw: 1 }), // Vanishment
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn area_damage(self)->Option<AreaDamage> { match self.0 {
    464 => Some(AreaDamage::EnemiesFromCasterOrWard { centre: 3, side: 2, corner: 1 }), // Holy Nova
    604 => Some(AreaDamage::LocationWithinTwoSteps { damage: 3 }), // Minor Explosion
    717 => Some(AreaDamage::OtherNearbyMinionsLethal { damage: 1 }), // Poison Nova
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn burst(self)->Option<Burst> { match self.0 {
 209 => Some(Burst::DiscardSiteForBlast {grid:Grid(&[(-2, 2, 1), (-1, 2, 2), (0, 2, 4), (1, 2, 2), (2, 2, 1), (-2, 1, 2), (-1, 1, 4), (0, 1, 7), (1, 1, 4), (2, 1, 2), (-2, 0, 4), (-1, 0, 7), (0, 0, 10), (1, 0, 7), (2, 0, 4), (-2, -1, 2), (-1, -1, 4), (0, -1, 7), (1, -1, 4), (2, -1, 2), (-2, -2, 1), (-1, -2, 2), (0, -2, 4), (1, -2, 2), (2, -2, 1)]),destroy:true}), // Craterize
 451 => Some(Burst::StartDamageOthers {grid:Grid(&[(-1, 1, 3), (0, 1, 5), (1, 1, 3), (-1, 0, 5), (0, 0, 7), (1, 0, 5), (-1, -1, 3), (0, -1, 5), (1, -1, 3)])}), // Hellstar
 1158 => Some(Burst::SacrificeSiteOnEntry {grid:Grid(&[(-1, 1, 3), (0, 1, 3), (1, 1, 3), (-1, 0, 3), (0, 0, 5), (1, 0, 3), (-1, -1, 3), (0, -1, 3), (1, -1, 3)])}), // King Krakalak
_=>None, } } }
impl crate::cards::CardId { pub(crate) fn frog_token(self)->bool { match self.0 {
371 => true, // Frog
372 => true, // Frog (Blue)
373 => true, // Frog (Green)
374 => true, // Frog (Red)
_=>false, } } }
impl crate::cards::CardId { pub(crate) fn attack_kill(self)->Option<AttackKill> { match self.0 {
    84 => Some(AttackKill::DrawSpells { count: 1, optional: true }), // Battlemage
    815 => Some(AttackKill::UntapBearer { enemy_only: true }), // Screaming Skull
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn strike_rider(self)->Option<StrikeRider> { match self.0 {
    686 => Some(StrikeRider::BonusPerTrait { amount: 1, evil: true, bearer: true, caster: true, voidwalk: true, submerge: true, burrowing: true, frog: true }), // Peacemaker Arbalest
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_defence(self)->Option<SiteDefence> { match self.0 {
    669 => Some(SiteDefence::PreventEnemyDestruction { diagonal: true }), // Order of the Sacred Oak
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn mortality(self)->Option<Mortality> { match self.0 {
    100 => Some(Mortality::LifeLossPerNearbySite { amount: 1 }), // Bladderblimp
    395 => Some(Mortality::HealBearerAndBanishSelf { minions_only: true }), // Gilded Aegis
    424 => Some(Mortality::BanishKilledMinionAndCopies { search_owner: true }), // Grim Reaper
    532 => Some(Mortality::ReturnOtherAllyInstead { diagonal: true }), // Lady Iseult
    735 => Some(Mortality::OnNearbyEvilDeath { life: 1 }), // Purgatory
    828 => Some(Mortality::HealSurvivingDamage { fully: true }), // Seirawan Hydra
    967 => Some(Mortality::GenesisAlsoDeathrite { include_depths: true }), // The Geistwood
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn summon_when_seen(self)->Option<SightTrigger> { match self.0 {
    973 => Some(SightTrigger::OpponentSees { hand: true, book: true }), // The Inquisition
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn reveal_genesis(self)->Option<RevealGenesis> { match self.0 {
    370 => Some(RevealGenesis::HideCarriableUnderSite { diagonal: true }), // Frisky Red Squirrel
    973 => Some(RevealGenesis::RevealOpponentHand { may_banish: true }), // The Inquisition
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn artifact_copy(self)->Option<ArtifactCopy> { match self.0 {
    766 => Some(ArtifactCopy::ConjureCarriedCopy { allow_void: true, enter_tapped: false }), // Replication
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn inheritance(self)->Option<Inheritance> { match self.0 {
    422 => Some(Inheritance::BanishAllyToCastHereWithPowerAndAbilities { evil_only: true }), // Grigori Rasputin
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn document_cast(self)->Option<DocumentCast> { match self.0 {
    129 => Some(DocumentCast::OnceCastDeadAsUndeadBanishOnDeath { spellcaster_bearer: true }), // Book of the Dead
    975 => Some(DocumentCast::OnceCastCollectionMagicAtEnemyCaster { location: true, site: true }), // The Malleus Maleficarum
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn resurrection(self)->Option<Resurrection> { match self.0 {
    123 => Some(Resurrection::MayReturnHereOnSitePlay { element: 2 }), // Bone Rabble
    125 => Some(Resurrection::EachMaySummonHere { nonactive_first: true }), // Boneyard
    746 => Some(Resurrection::RandomDeadMinion { banish_if_no_location: true }), // Raise Dead
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn plunder_rule(self)->Option<PlunderRule> { match self.0 {
    160 => Some(PlunderRule::OnAttack { spells: 3 }), // Captain Baldassare
    816 => Some(PlunderRule::OnEnemyAttackKill { spells: 1 }), // Sea Raider
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn map_bonus(self)->Option<MapBonus> { match self.0 {
    1180 => Some(MapBonus::MarkedDocuments { distinct: true, movement: 1 }), // Seeker
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn marked_reward(self)->Option<MarkedReward> { match self.0 {
    1182 => Some(MarkedReward::BanishAtMarkForTreasure { count: 5, exclude_center: true }), // Treasure Map
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn animation_rule(self)->Option<AnimationRule> { match self.0 {
    297 => Some(AnimationRule::OnCastMayAnimateAuraUntilNextStart { same_region: true }), // Enchantress
    425 => Some(AnimationRule::TapToControlAndAnimateAtCost { diagonal: true }), // Grösse Poltergeist
    493 => Some(AnimationRule::AnimateAdjacentArtifacts { power: 2 }), // Infusion Factory
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn archive_cycle(self)->Option<ArchiveCycle> { match self.0 {
    511 => Some(ArchiveCycle::CaptureOnEntryRestoreOnDeath { banish_source: true }), // Kairos the Archivist
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn change_control(self)->Option<ChangeControl> { match self.0 {
    53 => Some(ChangeControl::BanishDeadCopyUntilNextStart { both_cemeteries: true }), // Assimilator Snail
    229 => Some(ChangeControl::NextAvatarStrikePullBothHere { allied_only: true }), // Darkest Dungeon
    685 => Some(ChangeControl::MayGiveToHostForNextTurnTruce { other_controller: true }), // Peace Offering
    734 => Some(ChangeControl::ControlHereWhilePresent { tapped_only: true }), // Puppet Master
    822 => Some(ChangeControl::AvatarDiscardToControl { diagonal: true }), // Seasoned Sellsword
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn court(self)->bool { match self.0 {
204 => true, // Court Jester
432 => true, // Mock Court
433 => true, // Overflowing Court
434 => true, // Court of Equity
435 => true, // Mobbed Court
826 => true, // Seelie Court
1024 => true, // Unseelie Court
_=>false, } } }
impl crate::cards::CardId { pub(crate) fn draw_effect(self)->Option<DrawEffect> { match self.0 {
    173 => Some(DrawEffect::TapStrongest { untapped_only: true }), // Chains of Prometheus
    501 => Some(DrawEffect::NearbyLifeLoss { per_draw: 1 }), // Iron Maiden
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn court_rule(self)->Option<CourtRule> { match self.0 {
    111 => Some(CourtRule::DisableHostSite { surface_only: true }), // Blightstone
    433 => Some(CourtRule::DisableCourtsUntilNextStart { exclude_source: true }), // Overflowing Court
    434 => Some(CourtRule::SurchargeByRarity { elite: 1, unique: 2 }), // Court of Equity
    567 => Some(CourtRule::CasterSurcharge { nearby: 2 }), // Maddening Bells
    701 => Some(CourtRule::FirstNewElementDiscount { amount: 1 }), // Philosopher's Stone
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn relocation(self)->Option<RelocationSpell> { match self.0 {
    112 => Some(RelocationSpell::TeleportAllyThenDraw { diagonal: true, draw: 1 }), // Blink
    156 => Some(RelocationSpell::StepToWaterThenSubmerge { diagonal: false }), // Call of the Sea
    257 => Some(RelocationSpell::DiagonalTeleport { minions: true, artifacts: true, auras: true }), // Displace
    941 => Some(RelocationSpell::ExchangeLocations { minions: true, artifacts: true }), // Swap
    954 => Some(RelocationSpell::TeleportAllyToSurface), // Teleport
    1059 => Some(RelocationSpell::FloodLineFromAlliedWater { enemies_only: true }), // Wave of Eviction
    1067 => Some(RelocationSpell::RotateSurfaceSquare { artifacts: true, auras: false }), // Whirlwind
    1079 => Some(RelocationSpell::PushSurfaceCardinal { artifacts: true, auras: true }), // Windblast
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn on_unburrow(self)->Option<Unburrow> { match self.0 {
    517 => Some(Unburrow::MayRepeatDesertGenesis { diagonal: true }), // Khamaseen Mummy
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn water_pursuit(self)->Option<WaterPursuit> { match self.0 {
    388 => Some(WaterPursuit::FightOnArrival { enemies_only: false }), // Giant Shark
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn tether(self)->Option<Tether> { match self.0 {
    171 => Some(Tether::FollowAvatar { summon_here: true, prevent_separation: true }), // Cerberus in Chains
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn collection_entry(self)->Option<CollectionEntry> { match self.0 {
    1142 => Some(CollectionEntry::CastAlphaBeastHere { disable_until_next_start: true }), // Ancient Thaw
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn rift_action(self)->Option<RiftAction> { match self.0 {
    1109 => Some(RiftAction::SplitAndDamageNearRubble { earth: 2, fire: 2, mana: 3, damage: 1 }), // Lavamancer
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn unit_response(self)->Option<UnitResponse> { match self.0 {
    138 => Some(UnitResponse::OnAttackBankRemainingMana { enemy_only: true }), // Bridge Troll
    383 => Some(UnitResponse::FromVoidMaySummonSpirit { either_cemetery: true }), // Ghost Ship
    554 => Some(UnitResponse::DestroyStruckSite { other_minions: true }), // Lord of Destruction
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn end_movement(self)->Option<EndMovement> { match self.0 {
    15 => Some(EndMovement::MayCrossTopBottom { gain_stealth: true }), // Aino
    556 => Some(EndMovement::TakeArtifact { loose_only: false }), // Lord of Greed
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn unit_action(self)->Option<UnitAction> { match self.0 {
    52 => Some(UnitAction::BreakStealthDestroyOthers { site: true, artifacts: true }), // Asmodeus
    322 => Some(UnitAction::TapThrowForCost { diagonal: false }), // Far East Assassin
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn encounter_genesis(self)->Option<EncounterGenesis> { match self.0 {
    48 => Some(EncounterGenesis::Banish { demons: true, spirits: true, auras: true, diagonal: false }), // Arjaro Exorcist
    495 => Some(EncounterGenesis::FightTwoEnemyMinions { diagonal: true }), // Instigator Imp
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn travel(self)->Option<Travel> { match self.0 {
    105 => Some(Travel::TrailThisTurn { movement: 2, prevent_interception: true, damage: 2 }), // Blaze
    413 => Some(Travel::AllyFires { move_shooter: true, arrival: Strike }), // Grapple Shot
    588 => Some(Travel::TapBearerToFire { move_shooter: false, arrival: Fight }), // Meat Hook
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_contact(self)->Option<SiteContact> { match self.0 {
    132 => Some(SiteContact::KillEnteringMinion { spare_airborne: true }), // Bottomless Pit
    137 => Some(SiteContact::CrossingDamage { enemies_only: true, amount: 1 }), // Briar Patch
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_exchange(self)->Option<SiteExchange> { match self.0 {
    57 => Some(SiteExchange::OnEntry { diagonal: false }), // Atlas Wanderers
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_overlap(self)->Option<SiteOverlap> { match self.0 {
    981 => Some(SiteOverlap::AdditionalVoid), // The Void
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn body_shape(self)->Option<BodyShape> { match self.0 {
    14 => Some(BodyShape::Expand { void_only: true, power_per_location: 1 }), // Aethermoeba
    590 => Some(BodyShape::Expand { void_only: false, power_per_location: 1 }), // Megamoeba
    628 => Some(BodyShape::SquareTwoByTwo), // Mountain Giant
    1156 => Some(BodyShape::OuterRing), // Jormungand
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_flight(self)->Option<SiteFlight> { match self.0 {
    187 => Some(SiteFlight::ToVacancy { air: 3, diagonal: true, once_per_turn: true }), // Cloud City
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn entry_spell(self)->Option<EntrySpell> { match self.0 {
    130 => Some(EntrySpell::TokensAtBorders { token: FootSoldier, diagonal: false }), // Border Militia
    403 => Some(EntrySpell::DealMinionsToRow { back: true, charge_at_deaths_door: true }), // Golden Dawn
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn ambush(self)->Option<Ambush> { match self.0 {
    506 => Some(Ambush::KillMortal { silence_first: true }), // Jack the Ripper
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn top_access(self)->Option<TopAccess> { match self.0 {
    265 => Some(TopAccess::RevealMinionsHere { evil_only: true }), // Doomsday Cult
    593 => Some(TopAccess::ReadOwnMagic { include_start: true }), // Merlin
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn summon_modifier(self)->Option<SummonModifier> { match self.0 {
    68 => Some(SummonModifier::UndergroundAmbush { safe: true, enemy_only: true }), // Awakened Mummies
    432 => Some(SummonModifier::Surcharge { rarity: Ordinary, mana: 1 }), // Mock Court
    670 => Some(SummonModifier::BanishUnlessHandCast { diagonal: true }), // Order of the White Wing
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn cast_reaction(self)->Option<CastReaction> { match self.0 {
    327 => Some(CastReaction::MayRepeatRiverGenesis { diagonal: true }), // Fenvale Muse
    435 => Some(CastReaction::CasterLoses { elite: 1, unique: 2 }), // Mobbed Court
    778 => Some(CastReaction::BearerMayDamageNearby { damage: 1, heal: 1 }), // Ring of Morrigan
    932 => Some(CastReaction::EnemyMagicApproachStrike { diagonal_strike: false }), // Sturmgeist
    987 => Some(CastReaction::NearbyAvatarLoss { per_spell: 1 }), // Thumb Screws
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn area_silence(self)->Option<AreaSilence> { match self.0 {
    10 => Some(AreaSilence::Affected { sites: true, artifacts: true }), // Acid Rain
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn edge_rule(self)->Option<EdgeRule> { match self.0 {
    570 => Some(EdgeRule::ConnectOpposite), // Magellan Globe
    1125 => Some(EdgeRule::Forbid { crossing: true, shifting: true }), // Flat Realm Society
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn equipment_permission(self)->Option<EquipmentPermission> { match self.0 {
    947 => Some(EquipmentPermission::CastOnAnyUnit { include_avatar: false }), // Tabula Rasa
    983 => Some(EquipmentPermission::PickUpCarried { maximum_cost: 1 }), // Thieving Magpie
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn artifact_pull(self)->Option<ArtifactPull> { match self.0 {
    757 => Some(ArtifactPull::StepTowardSource { include_bearer: true, same_region: true }), // Red Rock of Ravannis
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_upkeep(self)->Option<SiteUpkeep> { match self.0 {
    98 => Some(SiteUpkeep::LoseLifeGainMana { loss: 2, mana: 2 }), // Black Obelisk
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn artifact_liability(self)->Option<Liability> { match self.0 {
    101 => Some(Liability::ControllerLoss { life: 2 }), // Blade of Thorns
    640 => Some(Liability::SiteControllerUnspent { loss_per_mana: 1 }), // Nadir Seed
_ => None,
} } }
use PriceRarity::{Ordinary, Elite, Unique};
impl crate::cards::CardId { pub(crate) fn collection_access(self)->Option<CollectionAccessRule> { match self.0 {
    148 => Some(CollectionAccessRule::Tax { mana: 2 }), // Bureau of Occult Control
    294 => Some(CollectionAccessRule::SacrificeHereCast { minion: Shoggoth, submerged: true }), // Elder Ruins
    303 => Some(CollectionAccessRule::RipToDraw { require_control: true }), // Erik's Curiosa
    344 => Some(CollectionAccessRule::NewSiteDrain { heal: 1, loss: 1 }), // Flame of the First Ones
    762 => Some(CollectionAccessRule::SummonAtAvatar { minion: Hellhounds, count: 2, charge: true }), // Release the Hounds
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn digging_grant(self)->Option<DiggingGrant> { match self.0 {
    286 => Some(DiggingGrant::AlliedOnSites { diagonal: true }), // Dwarven Digging Team
    521 => Some(DiggingGrant::AllMinions { earth: 3 }), // Kingdom of Agartha
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn destination_price(self)->Option<DestinationPrice> { match self.0 {
    158 => Some(DestinationPrice::Rarity { target: Unique, nearby: true, less: 1 }), // Camelot
    273 => Some(DestinationPrice::Dragon { less: 1, waive_threshold: true }), // Dragonlord's Lair
    431 => Some(DestinationPrice::Rarity { target: Ordinary, nearby: false, less: 1 }), // Hamlet
    575 => Some(DestinationPrice::Rarity { target: Elite, nearby: false, less: 1 }), // Major City
    1000 => Some(DestinationPrice::Rarity { target: Exceptional, nearby: false, less: 1 }), // Town
_ => None,
} } }
use crate::cards::CardId as Companion; use named::{Tawny, Bruin}; use PriceRarity::Exceptional;
pub const COPY_OFFERINGS:usize=3;
impl crate::cards::CardId {
        pub fn plays_only_from_atlas(self)->bool { matches!(self.atlas_play(),Some(AtlasPlay::TopAdjacentOnly { .. })) }
        pub fn replaces_rubble_from_atlas(self)->bool { matches!(self.atlas_play(),Some(AtlasPlay::ReplaceRubble { .. })) }
    }
impl crate::cards::CardId { pub(crate) fn site_stack(self)->Option<SiteStack> { match self.0 {
    304 => Some(SiteStack::BanishForCollectionSite { rarity: Exceptional }), // Ersatz Platz
    959 => Some(SiteStack::Crown { group: 1, draw: 1, may_cast_free: true }), // The Apex of Babel
    960 => Some(SiteStack::Foundation { group: 1 }), // The Base of Babel
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn atlas_play(self)->Option<AtlasPlay> { match self.0 {
    381 => Some(AtlasPlay::ReplaceRubble { fill_void_after_earth: 1 }), // Geomancer
    683 => Some(AtlasPlay::TopAdjacentOnly { move_there: true }), // Pathfinder
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn companion_rule(self)->Option<CompanionRule> { match self.0 {
    282 => Some(CompanionRule::SummonThenFlip { first_turn_site_action: Tawny, tap: Bruin, enemy_entry_damage: 1 }), // Druid
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn avatar_cast_mode(self)->Option<AvatarCastMode> { match self.0 {
    30 => Some(AvatarCastMode::HandMagicAsSpirit { power_per_cost: 1 }), // Animist
    46 => Some(AvatarCastMode::BanishCemeteryMagicCopyOne { offerings: 3 }), // Archimago
_ => None,
} } }
pub(crate) const ENTRY_POWER:i16=3;
impl crate::cards::CardId { pub(crate) fn atlas_replacement(self)->Option<AtlasReplacement> { match self.0 {
    1174 => Some(AtlasReplacement::ColumnFromControllers { start_at_home: true }), // Terraform
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_caster_grant(self)->Option<SiteCasterGrant> { match self.0 {
    595 => Some(SiteCasterGrant::ThisTurn { air: 3, next_magic_discount: 3 }), // Merlin's Tower
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn end_site_removal(self)->Option<EndSiteRemoval> { match self.0 {
    559 => Some(EndSiteRemoval::MayBanishAdjacent { except_avatar: true }), // Lord of the Void
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_engagement(self)->Option<SiteEngagement> { match self.0 {
    368 => Some(SiteEngagement::FightHere { attack: true, defend: true, once: true }), // Free City
    1087 => Some(SiteEngagement::DiscardSpellOnSuccess { first_only: true }), // Wizard's Den
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn artifact_income(self)->Option<ArtifactIncome> { match self.0 {
    307 => Some(ArtifactIncome::InVoid { mana: 3 }), // Ether Core
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn unit_trait(self)->Option<UnitTrait> { match self.0 {
    69 => Some(UnitTrait::AllTypesAndElements { suppressed_elements: 4 }), // Azuridge Caravan
    772 => Some(UnitTrait::PreventMinionUntap { exclude_source: true }), // Rhitta Gawr of Snowdonia
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn terrain_policy(self)->Option<TerrainPolicy> { match self.0 {
    401 => Some(TerrainPolicy::ForbidEntry { min_power: 3 }), // Gnome Hollows
    648 => Some(TerrainPolicy::BlockSummons { here: true, front: true }), // No Man's Land
    695 => Some(TerrainPolicy::BlockGroundBorder { top: true }), // Perilous Bridge
    726 => Some(TerrainPolicy::EnterUnderOpponent), // Postern Gate
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn atlas_spell(self)->Option<AtlasSpell> { match self.0 {
    537 => Some(AtlasSpell::DrawThenMayPlay { draw: 1, water: false }), // Landmass
    676 => Some(AtlasSpell::DrawThenMayPlay { draw: 1, water: true }), // Overflow
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_sacrifice(self)->Option<SiteSacrifice> { match self.0 {
    858 => Some(SiteSacrifice::DestroySite { diagonal: true }), // Sinkhole
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn site_arrival(self)->Option<SiteArrival> { match self.0 {
    718 => Some(SiteArrival::EnemyLifePerNearbySite { loss: 1 }), // Poisoned Well
    1028 => Some(SiteArrival::ChoosePermanentAffinity { elements: 15 }), // Valley of Delight
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn opening_hand(self)->Option<OpeningRule> { match self.0 {
    285 => Some(OpeningRule::Hand { sites: 2, spells: 2, sites_in_spellbook: false }), // Duplicator
    572 => Some(OpeningRule::Hand { sites: 0, spells: 7, sites_in_spellbook: true }), // Magician
    683 => Some(OpeningRule::Hand { sites: 0, spells: 3, sites_in_spellbook: false }), // Pathfinder
    910 => Some(OpeningRule::Hand { sites: 3, spells: 4, sites_in_spellbook: false }), // Spellslinger
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn avatar_activation(self)->Option<AvatarActivation> { match self.0 {
    641 => Some(AvatarActivation::SummonHere { token: Skeleton, mana: 1, once: true }), // Necromancer
    696 => Some(AvatarActivation::StepTowardClosestEvil { may_brand_enemy: true }), // Persecutor
    806 => Some(AvatarActivation::WardNewMinion { mana: 1 }), // Savior
    904 => Some(AvatarActivation::TapDraw { spells: 1 }), // Sorcerer
_ => None,
} } }
impl crate::cards::CardId { pub(crate) fn entry_hand_or_control(self)->Option<EntryCommand> { match self.0 {
    205 => Some(EntryCommand::PreviousPlayerControlsNextTurn { include_self: true }), // Courtesan Thaïs
    622 => Some(EntryCommand::PrivateHand { spells: 3 }), // Morgana le Fay
_ => None,
} } }
impl crate::cards::CardId { pub fn uses_spellbook_for_sites(self)->bool {matches!(self.opening_hand(), Some(OpeningRule::Hand{sites_in_spellbook:true,..}))} }
impl crate::cards::CardId { pub(crate) fn aim(self) -> Option<Aim> { match self.0 {
    75 => Some(Aim { cost: AimCost::OncePerTurn, effect: AimEffect::Volley(2) }), // Balor of the Evil Eye
    178 => Some(Aim { cost: AimCost::Tap, effect: AimEffect::Projectile(4) }), // Cherubim
    598 => Some(Aim { cost: AimCost::Tap, effect: AimEffect::LethalArea(Grid(&[(0, 2, 1), (-1, 1, 1), (0, 1, 1), (1, 1, 1)])) }), // Mester Stoor Worm
    1148 => Some(Aim { cost: AimCost::OncePerTurn, effect: AimEffect::Projectile(1) }), // Flametongue Newt
    1172 => Some(Aim { cost: AimCost::OncePerGame, effect: AimEffect::Projectile(1) }), // Sunspear Tribe
    _ => None,
} } }
impl crate::cards::CardId {
 pub(crate) fn payment(self)->Option<&'static crate::casting::costs::CostRule>{
 use crate::casting::costs::{CostRule,Pay,Zone::*,Fate,Offering,Extra,ExtraDomain,CostSubject};
 Some(match self.0 {
38=> &CostRule{required:&[],optional:&[],discard_random_for_mana:true,extra_targets:None}, // Aramos Mercenaries
172=> &CostRule{required:&[],optional:&[],discard_random_for_mana:false,extra_targets:Some(Extra{mana_each:2,min:0,max:255,domain:ExtraDomain::NearbyChain})}, // Chain Lightning
243=> &CostRule{required:&[Pay::Life(4),Pay::Offer(Offering {zones:&[Realm, Artifacts], subject:CostSubject::AccordOrMortal, fate:Fate::Sacrifice, reduces:0, max:1})],optional:&[],discard_random_for_mana:false,extra_targets:None}, // Demonic Contract
399=> &CostRule{required:&[],optional:&[Offering {zones:&[Realm], subject:CostSubject::AtDestination, fate:Fate::Sacrifice, reduces:2, max:255}],discard_random_for_mana:false,extra_targets:None}, // Gnarled Wendigo
480=> &CostRule{required:&[],optional:&[Offering {zones:&[Realm, Hand, Cemetery], subject:CostSubject::Minion, fate:Fate::Banish, reduces:1, max:255}],discard_random_for_mana:false,extra_targets:None}, // I Am Colossus!
599=> &CostRule{required:&[],optional:&[],discard_random_for_mana:false,extra_targets:Some(Extra{mana_each:0,min:3,max:3,domain:ExtraDomain::OrderedSites})}, // Meteor Shower
1040=> &CostRule{required:&[],optional:&[Offering {zones:&[EitherCemetery], subject:CostSubject::KnightSirOrDame, fate:Fate::Banish, reduces:0, max:1}],discard_random_for_mana:false,extra_targets:None}, // Vengeful Heir
1177=> &CostRule{required:&[],optional:&[Offering {zones:&[Artifacts], subject:CostSubject::CarriedTreasure, fate:Fate::Sacrifice, reduces:2, max:4}],discard_random_for_mana:false,extra_targets:None}, // Krampus Crew
_=>return None,})
 }
 pub(crate) fn payment_result(self)->Option<crate::catalog::cast_costs::CastResult>{ use crate::catalog::cast_costs::CastResult; match self.0 {
114=>Some(CastResult::NextSpellLife(1)), // Blood Mana
172=>Some(CastResult::DamageChosen(2)), // Chain Lightning
243=>Some(CastResult::RevealToHandThenShuffle { cap:crate::generated_cards::DEMON_MINION_TYPE }), // Demonic Contract
599=>Some(CastResult::AtopSites(&[Grid(&[(-1, 1, 3), (0, 1, 5), (1, 1, 3), (-1, 0, 5), (0, 0, 7), (1, 0, 5), (-1, -1, 3), (0, -1, 5), (1, -1, 3)]),Grid(&[(0, 1, 2), (-1, 0, 2), (0, 0, 4), (1, 0, 2), (0, -1, 2)]),Grid(&[(0, 0, 3)])])), // Meteor Shower
1040=>Some(CastResult::CopyOffered), // Vengeful Heir
_=>None,}
 }
pub(crate) fn accord_object(self)->bool{matches!(self.0,0 | 28 | 150 | 250 | 328 | 364 | 371 | 372 | 373 | 374 | 402 | 529 | 937 | 1185)}
pub(crate) fn treasure_token(self) -> bool { self == TREASURE_TOKEN }
}

pub(crate) mod borrowing {
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifetime {
    Mask,
    ThisTurn,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Borrow {
    SetAsideDragon {
        unique: bool,
        mana: u8,
        threshold: bool,
        until: Lifetime,
    },
    BanishAvatar {
        mana: u8,
        until: Lifetime,
    },
    FightOtherUnits {
        adjacent_only: bool,
    },
    BanishDeadMinion {
        grant_types: bool,
    },
    PrintedInRealm {
        avatars: bool,
        spellcasters: bool,
    },
    RepeatDeathrite {
        surface_only: bool,
    },
    DestroyStruckSite {
        immobilize: bool,
        digest: u8,
    },
    StepAfterFirstAttack {
        may_attack: bool,
    },
}
use self::{Borrow::*,Lifetime::*};
impl crate::cards::CardId { pub(crate) fn borrowing(self) -> Option<Borrow> { match self.0 {
    102 => Some(StepAfterFirstAttack { may_attack: true }), // Bladedancer
    272 => Some(SetAsideDragon { unique: true, mana: 3, threshold: true, until: ThisTurn }), // Dragonlord
    489 => Some(BanishAvatar { mana: 3, until: Mask }), // Imposter
    557 => Some(FightOtherUnits { adjacent_only: false }), // Lord of Lies
    751 => Some(DestroyStruckSite { immobilize: true, digest: 1 }), // Realm-Eater
    798 => Some(RepeatDeathrite { surface_only: false }), // Saintweald
    978 => Some(BanishDeadMinion { grant_types: true }), // The Pallid Bust
    1048 => Some(PrintedInRealm { avatars: true, spellcasters: true }), // Vivien the Enchantress
    _ => None,
} } }
}
#[allow(dead_code)]
pub(crate) mod resolution {
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach { Adjacent, Nearby }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject { TappedAlly, AnyUnit, EnemyMinion, SpellcasterMinion, Monster, WoundedMinion, Warded }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome { Untap, Damage(u8), TapAndPull, Kill, Ward, TransferWard }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    pub reach: Reach,
    pub select: Selection<Subject>,
    pub outcome: Outcome,
    pub heal_instead: Option<u8>,
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckOp { MayBottom, OpponentMayExchange, Draw(u8) }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PileAccess { SearchSpellbook, LookAtCollection }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFilter { AnyCard, Beasts }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickCount { Required(u8), UpTo(u8) }
impl PickCount {
    pub fn limit(self) -> u8 {
        match self {
            Self::Required(n) | Self::UpTo(n) => n,
        }
    }
    pub fn allows_stop(self) -> bool {
        matches!(self, Self::UpTo(_))
    }
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BanishPlan {
    pub access: PileAccess,
    pub count: PickCount,
    pub eligible: PickFilter,
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter { SameName, Angel, Beast { airborne: bool, max_cost: u8 } }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement { Here, WithinRegion, Anywhere }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchZone { Hand, Cemetery, SpellbookOnRequest, TopThenShuffle(u8) }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Search {
    pub zones: &'static [SearchZone],
    pub filter: Filter,
    pub summon: Placement,
    pub bound_to_source: bool,
}
impl Search {
    pub fn top(self) -> Option<u8> {
        self.zones.iter().find_map(|zone| match zone {
            SearchZone::TopThenShuffle(n) => Some(*n),
            _ => None,
        })
    }
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Participants { WeakerAllyInRegion, AdjacentMinion, OtherHere }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Travel { FlyTo, PullHere, AlreadyHere }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactEffect { GiveWard, Cocoon, CarryDisabled }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub select: Selection<Participants>,
    pub travel: Travel,
    pub optional: bool,
    pub then: ContactEffect,
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing { Start, End, StartAndEnd }
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnAction {
    PullAdjacentEnemies { require_submerged: bool },
    MayPushEachEnemyHere { allow_void: bool },
    MayTransferWard { reach: Reach, include_sites: bool },
    ChooseFlightOrMonument,
}
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    MayReturnAttackedAllyHere { weaker_only: bool, other: bool },
    MayPushHereAfterMagic { include_caster: bool, allow_void: bool },
    FromCollectionOnDeath { summon: Summoned, death_token: Summoned },
    RiseOnAllyDeath { mortal_only: bool, land_only: bool, tapped: bool },
    DeployAdjacent { top: u8, eligible: DeploymentFilter, also_on_death: bool },
    ReturnAtStart { underground: bool, banish_on_repeat: bool },
    OnTurn(Timing, TurnAction),
    Meet(Contact),
    ForwardStrike { steps: u8 },
    Select(Choice),
    Banish(BanishPlan),
    Order(&'static [DeckOp]),
    Find(Search),
    TapToFind(Search),
}
use super::selection::Selection::{self, *};
type DeploymentFilter = &'static [crate::cards::CardId];
use crate::cards::CardId as Summoned; use super::named::{Ghoul, Skeleton}; use self::{Timing::*, TurnAction::*, ContactEffect::*, Participants::*, Travel::*, DeckOp::*, Filter::*, Outcome::*, PickCount::*, PickFilter::*, PileAccess::*, Placement::*, Program::*, Reach::*, SearchZone::*, Subject::*};
impl crate::cards::CardId {
pub(crate) fn genesis_program(self) -> Option<&'static Program> { match self.0 {
    33 => Some(&Find(Search { zones: &[TopThenShuffle(7)], filter: Angel, summon: Anywhere, bound_to_source: true })), // Apostles of Thamariel
    139 => Some(&Meet(Contact { select: Target(OtherHere), travel: AlreadyHere, optional: false, then: CarryDisabled })), // Brobdingnag Bullfrog
    142 => Some(&Find(Search { zones: &[Hand, SpellbookOnRequest], filter: SameName, summon: Here, bound_to_source: false })), // Brother Knight
    380 => Some(&Meet(Contact { select: Choose(AdjacentMinion), travel: PullHere, optional: true, then: Cocoon })), // Gargantula
    426 => Some(&Meet(Contact { select: Choose(WeakerAllyInRegion), travel: FlyTo, optional: false, then: GiveWard })), // Guardian Angel
    452 => Some(&Select(Choice { reach: Adjacent, select: Choose(TappedAlly), outcome: Untap, heal_instead: None })), // Helpful Hob
    456 => Some(&Select(Choice { reach: Nearby, select: Choose(Warded), outcome: TransferWard, heal_instead: None })), // Heretics of Seth
    458 => Some(&Find(Search { zones: &[Hand, SpellbookOnRequest], filter: Beast { airborne: true, max_cost: 2 }, summon: Here, bound_to_source: false })), // Highland Falconer
    471 => Some(&ForwardStrike { steps: 2 }), // Hotwheel
    522 => Some(&Banish(BanishPlan { access: SearchSpellbook, count: UpTo(3), eligible: Beasts })), // Kingswood Poachers
    525 => Some(&Select(Choice { reach: Nearby, select: Choose(WoundedMinion), outcome: Ward, heal_instead: Some(2) })), // Kissers of Wounds
    544 => Some(&Banish(BanishPlan { access: LookAtCollection, count: Required(3), eligible: AnyCard })), // Legion of Gall
    569 => Some(&Select(Choice { reach: Nearby, select: Target(SpellcasterMinion), outcome: Kill, heal_instead: None })), // Mage Slayer
    596 => Some(&Select(Choice { reach: Adjacent, select: Target(EnemyMinion), outcome: TapAndPull, heal_instead: None })), // Mesmer Demon
    616 => Some(&Select(Choice { reach: Nearby, select: Choose(Monster), outcome: Kill, heal_instead: None })), // Monster Hunter
    748 => Some(&DeployAdjacent { top: 6, eligible: const { &[crate::cards::CardId(170), crate::cards::CardId(410), crate::cards::CardId(711), crate::cards::CardId(835)] }, also_on_death: true }), // Rat King
    775 => Some(&Order(&[MayBottom, OpponentMayExchange, Draw(1)])), // Riddle Sphinx
    1118 => Some(&Select(Choice { reach: Adjacent, select: Target(AnyUnit), outcome: Damage(2), heal_instead: None })), // Lava Elemental
    _ => None,
} }
pub(crate) fn activated_program(self) -> Option<&'static Program> { match self.0 {
    12 => Some(&TapToFind(Search { zones: &[Hand, Cemetery, SpellbookOnRequest], filter: SameName, summon: WithinRegion, bound_to_source: false })), // Adept Illusionist
    _ => None,
} }
pub(crate) fn start_program(self) -> Option<&'static Program> { match self.0 {
    614 => Some(&OnTurn(StartAndEnd, ChooseFlightOrMonument)), // Monastery Gargoyle
    1020 => Some(&OnTurn(Start, PullAdjacentEnemies { require_submerged: true })), // Unland Angler
    _ => None,
} }
pub(crate) fn end_program(self) -> Option<&'static Program> { match self.0 {
    614 => Some(&OnTurn(StartAndEnd, ChooseFlightOrMonument)), // Monastery Gargoyle
    645 => Some(&OnTurn(End, MayPushEachEnemyHere { allow_void: true })), // Nightmare
    832 => Some(&OnTurn(End, MayTransferWard { reach: Nearby, include_sites: true })), // Seraphim
    _ => None,
} }
pub(crate) fn death_program(self) -> Option<&'static Program> { match self.0 {
    651 => Some(&ReturnAtStart { underground: true, banish_on_repeat: true }), // Nosferatu
    748 => Some(&DeployAdjacent { top: 6, eligible: const { &[crate::cards::CardId(170), crate::cards::CardId(410), crate::cards::CardId(711), crate::cards::CardId(835)] }, also_on_death: true }), // Rat King
    986 => Some(&FromCollectionOnDeath { summon: Ghoul, death_token: Skeleton }), // Those Who Linger
    _ => None,
} }
pub(crate) fn ally_death_program(self) -> Option<&'static Program> { match self.0 {
    813 => Some(&RiseOnAllyDeath { mortal_only: true, land_only: true, tapped: true }), // Scourge Zombies
    _ => None,
} }
pub(crate) fn after_magic_program(self) -> Option<&'static Program> { match self.0 {
    1078 => Some(&MayPushHereAfterMagic { include_caster: true, allow_void: false }), // Wind Sylph
    _ => None,
} }
pub(crate) fn ally_attacked_program(self) -> Option<&'static Program> { match self.0 {
    1086 => Some(&MayReturnAttackedAllyHere { weaker_only: true, other: true }), // Witherwing Hero
    _ => None,
} }
}
}
impl crate::cards::CardId {
    pub(crate) fn attack_trigger(self, weaker: impl FnOnce() -> bool) -> Option<crate::combat::AttackTrigger> {
        use crate::combat::AttackTrigger;
        match self.0 {
            160 => Some(AttackTrigger::Plunder(3)), // Captain Baldassare
            869 => weaker().then_some(AttackTrigger::UntapAgainstWeaker), // Sir Kay
            _ => None,
        }
    }
    pub(crate) fn lance_grant(self) -> (Self, u8) {
        let count = match self.0 {
            958 => 3, // Thankless Squire
            _ => 1,
        };
        (named::Lance, count)
    }
    pub(crate) fn fire_site_spell(self) -> Option<Self> {
        matches!(self.0, 7 | 11 | 47 | 62 | 126 | 154 | 222 | 248 | 287 | 332 | 359 | 378 | 397 | 435 | 450 | 469 | 509 | 528 | 541 | 606 | 613 | 654 | 710 | 718 | 730 | 735 | 756 | 764 | 781 | 782 | 783 | 792 | 845 | 898 | 925 | 956 | 962 | 1037 | 1043 | 1046 | 1056 | 1064 | 1112 | 1127 | 1131 | 1132 | 1134).then_some(named::Fireball)
    }
    pub(crate) fn directional_area(self) -> Option<&'static crate::catalog::damage_allocation::Area> {
        use crate::catalog::damage_allocation::*;
        use crate::generated_cards::{BEAST_MINION_TYPE, DRAGON_MINION_TYPE, MORTAL_MINION_TYPE, SPIRIT_MINION_TYPE};
        match self.0 {
            151 => Some(const { &Area::grid(&[(0, 1, 2), (0, 2, 1)]).twice().casters(MORTAL_MINION_TYPE) }), // Burning Hands
            194 => Some(const { &Area::grid(&[(0, 1, 5), (-1, 2, 3), (0, 2, 3), (1, 2, 3), (-2, 3, 1), (-1, 3, 1), (0, 3, 1), (1, 3, 1), (2, 3, 1)]) }), // Cone of Flame
            339 => Some(const { &Area::grid(&[(0, 1, 4), (-1, 1, 1), (1, 1, 1), (0, 2, 1)]).casters(BEAST_MINION_TYPE | DRAGON_MINION_TYPE) }), // Firebreathing
            342 => Some(const { &Area::grid(&[(0, 1, 3), (-1, 2, 1), (0, 2, 1), (1, 2, 1)]) }), // Flame Strike
            343 => Some(const { &Area::edge(&[7, 5, 3, 1]) }), // Flame Wave
            539 => Some(const { &Area::grid(&[(0, 0, 5), (0, 1, 4), (0, 2, 2)]).other_at_sites() }), // Lava Flow
            1149 => Some(const { &Area::grid(&[(0, 1, 2), (-1, 1, 1), (1, 1, 1), (0, 2, 1)]).disable().casters(BEAST_MINION_TYPE | SPIRIT_MINION_TYPE) }), // Frost Breath
            _ => None,
        }
    }
    pub(crate) fn sequence(self) -> Option<crate::catalog::spell_sequences::ProgramId> {
        use crate::catalog::spell_sequences::ProgramId;
        match self.0 {
            72 => Some(ProgramId(0)), // Backstab
            201 => Some(ProgramId(1)), // Corpse Explosion
            269 => Some(ProgramId(15)), // Dozmary Pool
            348 => Some(ProgramId(2)), // Flanking Maneuver
            414 => Some(ProgramId(3)), // Grasping Ground
            440 => Some(ProgramId(4)), // Harpyon Urge
            488 => Some(ProgramId(16)), // Imperial Road
            508 => Some(ProgramId(5)), // Joust!
            527 => Some(ProgramId(6)), // Knighthood
            542 => Some(ProgramId(7)), // Leap Attack
            543 => Some(ProgramId(8)), // Led Astray
            565 => Some(ProgramId(9)), // Lure
            712 => Some(ProgramId(10)), // Plague of Frogs
            809 => Some(ProgramId(11)), // Scatter
            840 => Some(ProgramId(12)), // Shatter Strike
            948 => Some(ProgramId(13)), // Tactical Move
            1002 => Some(ProgramId(17)), // Trade Encampment
            1066 => Some(ProgramId(14)), // Whirling Blades
            _ => None,
        }
    }
    pub(crate) fn aura_behavior(self) -> Option<crate::turn::aura::Behavior> {
        use crate::turn::aura::{Behavior, EndEffect::*, AfterEffect::*};
        use crate::{aura_expiry::may_summon_from_hand, grid::Region::Surface, ongoing::{minions, units}};
        match self.0 {
            113 => Some(Behavior::CombatShield), // Blizzard
            301 => Some(Behavior::EntangleTerrain), // Entangle Terrain
            320 => Some(Behavior::OnExpiry(&const
{
    may_summon_from_hand(minions(),
    Surface).then_strike_at_landing(units().other())
})), // Falling Star
            499 => Some(Behavior::EndTurn(SummonAtEachEmptyEnemySite(named::FootSoldier), Finish)), // Invasion
            802 => Some(Behavior::CombatShield), // Sandstorm
            989 => Some(Behavior::EndTurn(DamageRandomUnitAtopSites(3), MayStep)), // Thunderstorm
            _ => None,
        }
    }
    pub(crate) fn site_aura_end_trigger(self) -> Option<crate::catalog::site_modifiers::AuraEndTrigger> {
        use crate::catalog::site_modifiers::{AuraEndEffect, AuraEndTiming, AuraEndTrigger, AuraDamage::*, AuraMove::*};
        match self.0 {
            961 => Some(AuraEndTrigger { timing: AuraEndTiming::ControllerTurn, effect: AuraEndEffect::KillWeakest }), // The Black Plague
            969 => Some(AuraEndTrigger { timing: AuraEndTiming::ControllerTurn, effect: AuraEndEffect::KillStrongest }), // The Great Famine
            1075 => Some(AuraEndTrigger { timing: AuraEndTiming::EveryTurn, effect: AuraEndEffect::DamageThenMove(UnitsHere(3), UnvisitedAdjacentOrDispel) }), // Wildfire
            1163 => Some(AuraEndTrigger { timing: AuraEndTiming::EveryTurn, effect: AuraEndEffect::DamageThenMove(SurfaceMinions { here: 20, elsewhere: 1 }, WestOrDispel) }), // None Survive the Sun
            _ => None,
        }
    }
    pub(crate) fn single_site_placement(self) -> Option<crate::sites::rules::SingleSitePlacement> {
        use crate::sites::rules::SingleSitePlacement;
        match self.0 {
            166 => Some(SingleSitePlacement::EliteOrUniqueSite), // Castle's Ablaze!
            436 => Some(SingleSitePlacement::OrdinaryOrExceptionalSite), // Hamlet's Ablaze!
            800 => Some(SingleSitePlacement::AnySite), // Salt the Earth
            905 => Some(SingleSitePlacement::EmptyVoid), // Sow the Earth
            1075 => Some(SingleSitePlacement::NearbySite), // Wildfire
            1137 => Some(SingleSitePlacement::AnySite), // Rite of Eruption
            _ => None,
        }
    }
    pub(crate) fn start_destroy_aura(self) -> Option<crate::sites::rules::StartDestroyAura> {
        use crate::sites::rules::StartDestroyAura;
        match self.0 {
            166 => Some(StartDestroyAura::SurfaceMinionsAndSites), // Castle's Ablaze!
            436 => Some(StartDestroyAura::SurfaceMinionsAndSites), // Hamlet's Ablaze!
            968 => Some(StartDestroyAura::DestroyFloodSubmerge), // The Great Drowning of Men
            1096 => Some(StartDestroyAura::AllAndArtifacts), // Year of the Blaze
            _ => None,
        }
    }
    pub(crate) fn aura_summon_rule(self) -> Option<crate::sites::rules::AuraFieldRule> {
        use crate::sites::rules::AuraFieldRule;
        match self.0 {
            220 => Some(AuraFieldRule::AlliedEarthBuff), // Crusade
            291 => Some(AuraFieldRule::AlliedEvilBuff), // Eclipse
            507 => Some(AuraFieldRule::AlliedFireBuff), // Jihad
            936 => Some(AuraFieldRule::SummonAnyMinion), // Summoning Sphere
            _ => None,
        }
    }
    pub(crate) fn aura_field_rule(self) -> Option<crate::sites::rules::AuraFieldRule> {
        use crate::sites::rules::AuraFieldRule;
        match self.0 {
            1 => Some(AuraFieldRule::MidsummerFaerieMortal), // A Midsummer Night's Dream
            220 => Some(AuraFieldRule::AlliedEarthBuff), // Crusade
            291 => Some(AuraFieldRule::AlliedEvilBuff), // Eclipse
            507 => Some(AuraFieldRule::AlliedFireBuff), // Jihad
            _ => None,
        }
    }
    pub(crate) fn site_static_rule(self) -> Option<crate::sites::rules::SiteStaticRule> {
        use crate::sites::rules::SiteStaticRule;
        match self.0 {
            197 => Some(SiteStaticRule::EvilNoPowerHere), // Consecrated Ground
            264 => Some(SiteStaticRule::CastMinionDiscountOne), // Donnybrook Inn
            781 => Some(SiteStaticRule::HalveHealing), // River of Blood
            819 => Some(SiteStaticRule::KillBelowNearby), // Sea of Ash
            999 => Some(SiteStaticRule::CastKnightNoThreshold), // Tournament Grounds
            1116 => Some(SiteStaticRule::EqualizeEarthFire), // Scoria
            1117 => Some(SiteStaticRule::EqualizeAirWater), // Tundra
            _ => None,
        }
    }
    pub(crate) fn site_genesis_rule(self) -> Option<crate::sites::rules::SiteGenesisRule> {
        use crate::sites::rules::SiteGenesisRule;
        match self.0 {
            463 => Some(SiteGenesisRule::HealNearbyAvatars3), // Holy Ground
            706 => Some(SiteGenesisRule::BanishDeadMinionsHeal), // Pillar of Zeiros
            710 => Some(SiteGenesisRule::BanishCemeteriesIfThreeDeadMinions), // Plague Pits
            _ => None,
        }
    }
    pub(crate) fn water_aura_rule(self) -> Option<crate::sites::rules::WaterAuraRule> {
        use crate::sites::rules::WaterAuraRule;
        match self.0 {
            56 => Some(WaterAuraRule::AtlanteanFate), // Atlantean Fate
            279 => Some(WaterAuraRule::Drought), // Drought
            350 => Some(WaterAuraRule::Flood), // Flood
            _ => None,
        }
    }
    pub(crate) fn site_board_rule(self) -> Option<crate::sites::rules::SiteBoardRule> {
        use crate::sites::rules::SiteBoardRule;
        match self.0 {
            134 => Some(SiteBoardRule::SummonOnAdjacentSitePlayed(named::Skeleton)), // Boulevard of Bones
            222 => Some(SiteBoardRule::DamageOnNearbySitePlayed), // Cursed Land
            333 => Some(SiteBoardRule::SilenceFrontSite), // Fields of Phyxis
            351 => Some(SiteBoardRule::FloodAdjacentOncePerTurn), // Floodplain
            898 => Some(SiteBoardRule::SilenceNearbyOtherSites), // Smokestacks of Gnaak
            1046 => Some(SiteBoardRule::PunishNearbyAllyChange), // Vindictive Nation
            _ => None,
        }
    }
    pub(crate) fn site_activation(self) -> Option<crate::sites::rules::SiteActivation> {
        use crate::sites::rules::{SiteActivation, SiteActivationEffect};
        match self.0 {
            31 => Some(SiteActivation { requires_control: true, once_per_turn: false, mana_cost: 1, fire_threshold: 0, air_threshold: 0, effect: SiteActivationEffect::AddTemporaryAffinity }), // Annual Fair
            70 => Some(SiteActivation { requires_control: true, once_per_turn: true, mana_cost: 0, fire_threshold: 0, air_threshold: 0, effect: SiteActivationEffect::SwapWithUnoccupiedBackRowSite }), // Baba Yaga's Hut
            956 => Some(SiteActivation { requires_control: false, once_per_turn: true, mana_cost: 0, fire_threshold: 0, air_threshold: 0, effect: SiteActivationEffect::SacrificeMinionHereForMana { mana: 2 } }), // Temple of Moloch
            976 => Some(SiteActivation { requires_control: true, once_per_turn: true, mana_cost: 0, fire_threshold: 0, air_threshold: 4, effect: SiteActivationEffect::DamageEnemyHereAndHeal { damage: 3, life: 3 } }), // The Manor at Daperyll Hill
            1043 => Some(SiteActivation { requires_control: true, once_per_turn: false, mana_cost: 0, fire_threshold: 3, air_threshold: 0, effect: SiteActivationEffect::DestroyAndDamageNearby { damage: 3 } }), // Vesuvius
            _ => None,
        }
    }
    pub(crate) fn site_modifier(self) -> Option<crate::sites::rules::SiteModifier> {
        use crate::cards::Element;
        use crate::sites::rules::{SiteDrawback, SiteModifier};
        match self.0 {
            180 => Some(SiteModifier::ThresholdBonusMana { element: Element::Air, bonus: 1, drawback: SiteDrawback::DestroyWhenDamaged }), // City of Glass
            182 => Some(SiteModifier::ThresholdBonusMana { element: Element::Earth, bonus: 1, drawback: SiteDrawback::RedirectDamageToUnit }), // City of Souls
            183 => Some(SiteModifier::ThresholdBonusMana { element: Element::Fire, bonus: 1, drawback: SiteDrawback::OpponentMayCastStealthedHere }), // City of Traitors
            227 => Some(SiteModifier::FirstEntryStealth), // Dark Alley
            450 => Some(SiteModifier::NearbyEvilBurrowing), // Hellmouth
            483 => Some(SiteModifier::BlockNearbySubmergeToggle), // Iceberg
            658 => Some(SiteModifier::KillEntryAndBounceAsRubble), // Old Mortimer's Den
            730 => Some(SiteModifier::ManaOnlyWhenEmpty), // Pristine Paradise
            787 => Some(SiteModifier::DestroyAllOnDeath), // Roots of Yggdrasil
            790 => Some(SiteModifier::NoPrintedMana), // Rubble
            1064 => Some(SiteModifier::NoPrintedMana), // Wedding Hall
            _ => None,
        }
    }
    pub(crate) fn site_modifier_genesis(self) -> Option<crate::sites::rules::SiteModifierGenesis> {
        use crate::sites::rules::{NearbySiteEffect, SiteModifierGenesis};
        match self.0 {
            71 => Some(SiteModifierGenesis::MarkNearbyUntilNextTurn { effect: NearbySiteEffect::DisableMinionsAtop }), // Babbling Brook
            85 => Some(SiteModifierGenesis::GainManaPerNearbyEnemySite { amount: 1 }), // Beacon
            120 => Some(SiteModifierGenesis::GrantAtopNearbyTargetUntilNextTurn { keywords: crate::cards::Keywords::IMMOBILE }), // Bog
            228 => Some(SiteModifierGenesis::GainManaIfUniqueControlled { amount: 1 }), // Dark Tower
            384 => Some(SiteModifierGenesis::GainMana { amount: 1 }), // Ghost Town
            408 => Some(SiteModifierGenesis::GainManaIfUniqueControlled { amount: 1 }), // Gothic Tower
            541 => Some(SiteModifierGenesis::MarkNearbyUntilNextTurn { effect: NearbySiteEffect::SilenceSites }), // Leadworks
            552 => Some(SiteModifierGenesis::GainManaIfUniqueControlled { amount: 1 }), // Lone Tower
            673 => Some(SiteModifierGenesis::EnterDeathsDoorAndSummonDead), // Orpheus' Crossing
            739 => Some(SiteModifierGenesis::MarkNearbyUntilNextTurn { effect: NearbySiteEffect::ImmobileUnits }), // Quagmire
            853 => Some(SiteModifierGenesis::MarkNearbyUntilNextTurn { effect: NearbySiteEffect::SilenceMinionsAtop }), // Silent Hills
            916 => Some(SiteModifierGenesis::AllowLowPowerCastAnySiteThisTurn { max_power: 2 }), // Spore Spouts
            949 => Some(SiteModifierGenesis::SummonHere { token: named::Frog, count: 3, water_threshold: 3, submerged: true }), // Tadpole Pool
            1112 => Some(SiteModifierGenesis::MarkNearbyDamageBonusThisTurn { bonus: 1 }), // Smoldering Hollow
            _ => None,
        }
    }
    pub(crate) fn site_trigger(self) -> Option<crate::sites::rules::SiteTrigger> {
        use crate::sites::rules::SiteTrigger;
        match self.0 {
            55 => Some(SiteTrigger::ConnectVoidAdjacency), // Astral Alcazar
            274 => Some(SiteTrigger::FirstAttackUndefendable), // Dread Thicket
            298 => Some(SiteTrigger::BlockVoidEntryOnLandSpan), // Endless Fence
            315 => Some(SiteTrigger::ActivateTapFaerieShoot { damage: 1 }), // Fae City
            417 => Some(SiteTrigger::BlockEnemyTopBorderGround), // Great Wall
            487 => Some(SiteTrigger::BlockIncomingProjectiles), // Impenetrable Copse
            494 => Some(SiteTrigger::ActivateLureAdjacentMinion), // Innsmouth Dock
            528 => Some(SiteTrigger::BanishCemeteryReplacement { fire_threshold: 4 }), // Kor Crematory
            608 => Some(SiteTrigger::SwapCemeteries), // Mismanaged Mortuary
            627 => Some(SiteTrigger::DeathsDoorFleeHereWithWard { earth_threshold: 4 }), // Mount Ussar Sanctuary
            629 => Some(SiteTrigger::BlockGroundEntryIfOccupied), // Mountain Pass
            634 => Some(SiteTrigger::StartOfTurnRevealNearbyMinions), // Mudflow
            705 => Some(SiteTrigger::Departure(Departure::TransferWard)), // Pilgrim's Shrine
            780 => Some(SiteTrigger::ActivatePushOnConnectedRivers), // River Rapids
            824 => Some(SiteTrigger::ConnectBurrowedAlliedSites), // Secret Tunnel
            847 => Some(SiteTrigger::OnSummonKillNearbyEnemyBeast { max_power: 2 }), // Shrike Orchard
            903 => Some(SiteTrigger::OnUndeadEntryPushAnotherOneStep), // Sold-out Cemetery
            1008 => Some(SiteTrigger::FirstLoneEnemyDiscardOrStrike { damage: 3 }), // Troll Bridge
            1025 => Some(SiteTrigger::FreeAirborneDeparture), // Updraft Ridge
            1058 => Some(SiteTrigger::SummonOnNearbyEnemyDrown(named::Skeleton)), // Watery Grave
            1089 => Some(SiteTrigger::ProtectCemetery { earth_threshold: 3 }), // Wormelow Tump
            1093 => Some(SiteTrigger::ActivateFlyMinionNearby), // Wuthering Heights
            1164 => Some(SiteTrigger::Departure(Departure::ExpireDisables)), // Permafrost
            _ => None,
        }
    }
    pub(crate) fn site_trigger_genesis(self) -> Option<crate::sites::rules::SiteTriggerGenesis> {
        use crate::sites::rules::SiteTriggerGenesis;
        match self.0 {
            126 => Some(SiteTriggerGenesis::MayDestroyNearbyEquipment), // Bonfire
            332 => Some(SiteTriggerGenesis::KeepOneMinionEach { fire_threshold: 3 }), // Fields of Camlann
            360 => Some(SiteTriggerGenesis::SearchTopDiscardMinion { look_count: 5 }), // Forgotten Tomb
            378 => Some(SiteTriggerGenesis::BanishFromOneCemetery { max_count: 3 }), // Funeral Pyre
            461 => Some(SiteTriggerGenesis::MayPayTapWardNearbyAlly { mana_cost: 1 }), // Hillside Chapel
            553 => Some(SiteTriggerGenesis::RevealOpponentsHand), // Lookout
            635 => Some(SiteTriggerGenesis::SlideColumnLandUnits), // Mudslide
            783 => Some(SiteTriggerGenesis::ModifyNearbyEvilPowerThisTurn), // Road to Perdition
            912 => Some(SiteTriggerGenesis::BanishIdenticalPairToDraw), // Sphinx Sarcophagus
            926 => Some(SiteTriggerGenesis::DamageMinionsAtWaterBodySite), // Stinging Kelp
            1018 => Some(SiteTriggerGenesis::MoveUnitInWaterBody), // Undertow
            _ => None,
        }
    }
    pub(crate) fn artifact_ability(self) -> Option<crate::sites::rules::ArtifactAbility> {
        use crate::sites::rules::ArtifactAbility;
        match self.0 {
            0 => Some(ArtifactAbility::PickupDrawAndTeleport), // 13 Treasures of Britain
            347 => Some(ArtifactAbility::SplashPowerWeapon), // Flaming Sword
            423 => Some(ArtifactAbility::DoubleUnitStrikeDamage), // Grim Guisarme
            455 => Some(ArtifactAbility::MirrorLifeLink), // Hemogolem
            502 => Some(ArtifactAbility::ImmuneToDisableAndForcedMove), // Iron Man Talus
            510 => Some(ArtifactAbility::CastOntoCarriedArtifactToBanish), // Just a Rock
            534 => Some(ArtifactAbility::BreakOnFirstStrike { damage: 1 }), // Lance
            993 => Some(ArtifactAbility::AnimateOnOpponentTurn), // Tombstone Wardens
            1072 => Some(ArtifactAbility::NonFireSpellcaster), // Wicker Manikin
            834 => Some(ArtifactAbility::BearerMovementBonus { bonus: 7 }),
            _ => None,
        }
    }
    pub(crate) fn minion_deathrite(self) -> Option<crate::sites::rules::MinionDeathrite> {
        use crate::sites::rules::MinionDeathrite;
        match self.0 {
            306 => Some(MinionDeathrite::MaySummonFromCollection(named::HorribleHybrids)), // Estranged Loner
            703 => Some(MinionDeathrite::RevealAndSummon { count: 5, target: named::GrandOldBoar }), // Pigs of the Sounder
            918 => Some(MinionDeathrite::RevealAndSummon { count: 5, target: named::PigsoftheSounder }), // Squeakers
            970 => Some(MinionDeathrite::DeathriteStrikeNearbyEnemy), // The Green Knight
            _ => None,
        }
    }
    pub(crate) fn movement_rules(self) -> &'static [crate::movement::MovementRule] {
        use crate::movement::{Displacement::*, MovementRule::*};
        match self.0 {
            13 => &[DamageOtherOnStop(3)], // Adtonitum
            278 => &[ProtectNearby(Submerge)], // Driftwood Marrows
            659 => &[ProtectNearby(EnemyMove)], // Old Salt Anchorman
            1021 => &[DragOnSubmerge], // Unland Eel
            _ => &[],
        }
    }
    pub(crate) fn conditional_keywords(self) -> &'static [(crate::catalog::minion_modifiers::KeywordCondition, u32)] {
        use crate::catalog::minion_modifiers::KeywordCondition::*;
        use crate::cards::Keywords;
        match self.0 {
            1113 => &[(Stealthed, Keywords::LETHAL)], // The White Death
            1162 => &[(BearOrSiteInCemetery, Keywords::CHARGE)], // Nanurluk
            _ => &[],
        }
    }
    pub(crate) fn entry_copy_rule(self) -> Option<crate::ecs::identity::CopySource> {
        use crate::ecs::identity::CopySource;
        match self.0 {
            309 => Some(CopySource::EnemyMinion), // Evil Twin
            602 => Some(CopySource::CarriableArtifact), // Mimic
            829 => Some(CopySource::NearbyMinion), // Selfsame Simulacrum
            _ => None,
        }
    }
    pub(crate) fn zero_unless_adjacent(self) -> Option<crate::catalog::minion_modifiers::AdjacentAlly> {
        use crate::catalog::minion_modifiers::AdjacentAlly;
        match self.0 {
            731 => Some(AdjacentAlly::Evil), // Profane Revenant
            771 => Some(AdjacentAlly::Ward), // Revered Revenant
            _ => None,
        }
    }
    pub(crate) fn minion_passive(self) -> Option<crate::sites::rules::MinionPassive> {
        use crate::sites::rules::MinionPassive;
        match self.0 {
            96 => Some(MinionPassive::LifeCompareCastDiscount { discount: 2, more_life: true }), // Black Knight
            223 => Some(MinionPassive::MoveForwardOnly), // Dalcean Phalanx
            290 => Some(MinionPassive::FreeSidewaysMovement), // East-West Dragon
            406 => Some(MinionPassive::ImmuneToImmobilizeAndDisable), // Gossamer Ghost
            411 => Some(MinionPassive::ChargeIfDead { target: named::Squeakers }), // Grand Old Boar
            484 => Some(MinionPassive::ActivateDiscardFireBlast { damage: 3 }), // Ignis Rex
            625 => Some(MinionPassive::LoseStealthOnMove), // Moss Troll
            674 => Some(MinionPassive::FreeUnoccupiedLandMovement), // Outback Strider
            698 => Some(MinionPassive::DestroyWhenStruck), // Phantasmal Shade
            700 => Some(MinionPassive::GainStealthOnVoidEntry), // Phase Assassin
            330 => Some(MinionPassive::SummonToAnySite), // Fey Changeling
            784 => Some(MinionPassive::SummonToAnySite), // Roaming Monster
            788 => Some(MinionPassive::UntapAfterStrikingUndead), // Rowdy Boys
            803 => Some(MinionPassive::CastAnySiteWithoutEnemies), // Saracen Raiders
            804 => Some(MinionPassive::CastAnySiteWithoutEnemies), // Saracen Scout
            807 => Some(MinionPassive::HealNearbyAlliesSurvivingDamage), // Sawbones
            825 => Some(MinionPassive::MoveSidewaysOnly), // Sedge Crabs
            868 => Some(MinionPassive::OpponentTurnPowerBonus { bonus: 3 }), // Sir Ironside
            871 => Some(MinionPassive::UntapOnFirstFightEachTurn), // Sir Lancelot
            873 => Some(MinionPassive::GenesisSummonAndBlockProjectiles), // Sir Morien
            874 => Some(MinionPassive::FreeWaterMovement), // Sir Pelleas
            929 => Some(MinionPassive::DisableAdjacentRestingMinions), // Stone-gaze Gorgons
            963 => Some(MinionPassive::ImmuneToBanishDestroyModify), // The Doom of Dilmun
            990 => Some(MinionPassive::FloodOccupiedSite), // Tide Naiads
            1035 => Some(MinionPassive::KillEnemiesOnVoidEntry), // Varistus the Evictor
            1061 => Some(MinionPassive::DrawOnFirstCornerEntry), // Wayfaring Pilgrim
            1063 => Some(MinionPassive::CastAlliedSiteWithEnemy), // Weathered Trunks
            1069 => Some(MinionPassive::LifeCompareCastDiscount { discount: 2, more_life: false }), // White Knight
            1088 => Some(MinionPassive::PowerPerDeadBeast { per_beast: 1 }), // Wolpertinger
            1104 => Some(MinionPassive::AirborneWhileWarded), // Zeppelin of Zealots
            1171 => Some(MinionPassive::AttackExcessDamageToSite), // Stomping Mammoth
            _ => None,
        }
    }
    pub(crate) fn is_knight_sir_or_dame(self) -> bool { matches!(self.0, 96 | 116 | 142 | 224 | 234 | 693 | 737 | 860 | 861 | 862 | 863 | 864 | 865 | 866 | 867 | 868 | 869 | 870 | 871 | 872 | 873 | 874 | 875 | 876 | 877 | 878 | 879 | 880 | 970 | 1032 | 1041 | 1069 | 1097) }
    pub(crate) fn has_river_name(self) -> bool { matches!(self.0, 60 | 780 | 781 | 782 | 917 | 935 | 1083) }
    pub(crate) fn has_combined_genesis_deathrite(self) -> bool { matches!(self.0, 454 | 748 | 872) }
    pub(crate) fn has_standalone_genesis(self) -> bool { matches!(self.0, 29 | 33 | 35 | 42 | 43 | 44 | 45 | 48 | 57 | 77 | 78 | 93 | 94 | 139 | 142 | 161 | 167 | 170 | 185 | 205 | 233 | 238 | 242 | 275 | 330 | 349 | 370 | 380 | 387 | 409 | 412 | 415 | 416 | 418 | 426 | 452 | 456 | 458 | 459 | 471 | 479 | 495 | 522 | 525 | 531 | 536 | 544 | 545 | 569 | 574 | 584 | 589 | 596 | 605 | 616 | 622 | 646 | 652 | 661 | 709 | 734 | 760 | 775 | 810 | 814 | 838 | 859 | 873 | 876 | 880 | 884 | 888 | 894 | 895 | 923 | 924 | 927 | 942 | 952 | 973 | 974 | 985 | 1001 | 1015 | 1031 | 1045 | 1047 | 1090 | 1100 | 1118 | 1119 | 1139 | 1150 | 1152 | 1158 | 1165 | 1167 | 1178 | 1179 | 1181) }
    pub(crate) fn unit_genesis(self) -> Option<crate::summon::unit_genesis::UnitGenesis> {
        use crate::summon::unit_genesis::{UnitArea, UnitFilter, UnitGenesis};
        match self.0 {
            219 => Some(UnitGenesis::BounceMinionsHere { filter: UnitFilter::Evil }), // Crucifix
            808 => Some(UnitGenesis::BounceMinionsHere { filter: UnitFilter::Airborne }), // Scarecrow
            848 => Some(UnitGenesis::TeleportAllDragonsHere), // Shrine of the Dragonlord
            45 => Some(UnitGenesis::LoseLifePerEvilMinion { include_cemetery: true, per_minion: 1 }), // Archangel Samael
            78 => Some(UnitGenesis::GainControlNearbyWardedMinions), // Bane of Aventis
            170 => Some(UnitGenesis::MillSpellbook { count: 2 }), // Cemetery Rats
            233 => Some(UnitGenesis::KillOtherMinions), // Death Dealer
            238 => Some(UnitGenesis::DrawBottomSpellbook), // Deep-Sea Mermaids
            349 => Some(UnitGenesis::DamageOtherUnits { area: UnitArea::Nearby, amount: 1 }), // Flayer
            584 => Some(UnitGenesis::SummonTokenEachAdjacentSite { token: named::Skeleton }), // Master Necromancer
            646 => Some(UnitGenesis::WardHereSite), // Nightwatchmen
            652 => Some(UnitGenesis::SummonTokenHere { token: named::Skeleton, count: 1 }), // Novice Necromancer
            873 => Some(UnitGenesis::SummonTokenHere { token: named::FootSoldier, count: 2 }), // Sir Morien
            895 => Some(UnitGenesis::FallAsleep), // Slumbering Giantess
            924 => Some(UnitGenesis::DamageOtherUnits { area: UnitArea::Here, amount: 1 }), // Static Servant
            1090 => Some(UnitGenesis::StrikeEachEnemyHere), // Wraetannis Titan
            1150 => Some(UnitGenesis::CoverNearbySitesWithSilencingSnow), // Full-tilt Goliaths
            _ => None,
        }
    }
    pub(crate) fn unit_activated(self) -> Option<crate::hooks::minions::activated::UnitActivatedSpec> {
        use crate::hooks::minions::activated::{UnitActivated, UnitActivatedSpec};
        match self.0 {
            65 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::FireSitesAreFireballsThisTurn }), // Avatar of Fire
            345 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapBanishDeadFireMinionsShootProjectile }), // Flamecaller
            1108 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::EncaseNearbyMinionInIce { mana_cost: 2, air_threshold: 2, water_threshold: 2 } }), // Frost Mage
            3 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::LureAdjacentEnemy { damage: 2, heal: 2 } }), // Abaddon Succubus
            127 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::BanishDocumentOrCemeteryMagic }), // Book Burners
            146 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapCardinalMoveAndStrikeUntapped { steps: 3 } }), // Bull Demons of Adum
            184 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::BanishDeadMinionPeekTopSpell }), // Clairvoyant
            206 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::PullNearbyEnemyAndTap }), // Coy Nixie
            270 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapTeleportToBurrowTappedMinion }), // Draco Corvus
            377 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::BreakStealthDisableNearby { other: true } }), // Frozen Horror
            398 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapDragAdjacent { may_strike: true } }), // Gloam Toads
            574 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::PayManaDrawSpell { mana_cost: 3, count: 1 } }), // Maiden, Mother, Crone
            647 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::DiscardSpellDamageRandomOtherHere { damage: 3 } }), // Nimbus Jinn
            741 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::UntapAlliedMinion }), // Queen Guinevere
            879 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::TapNearbyEnemySkipUntap }), // Sir Tristan
            908 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::AcquireArtifact(named::Lance) }), // Spearmarshal
            988 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::TeleportNearbyAndTapOthers }), // Thundering Giant
            1042 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::FlyToWoundedMinion }), // Vesper Swarm
            1049 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::PayManaGainTempPower { mana_cost: 1, bonus: 1 } }), // Vril Revenant
            1076 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::SacrificeUntapAdjacentEvilAlly }), // Willing Tribute
            1099 => Some(UnitActivatedSpec { once_per_turn: true, effect: UnitActivated::DiscardWaterSiteUntapSelf }), // Yokai Kappas
            1114 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::BreakStealthDestroyNearby { artifacts: true, disabled_minions: true } }), // Aria Wraith
            1122 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapFacingGrid { grid: Grid(&[(-1, 1, 3), (0, 1, 2), (1, 1, 1), (-1, 0, 4)]) } }), // Southpaw Dyrodor
            1138 => Some(UnitActivatedSpec { once_per_turn: false, effect: UnitActivated::TapBanishDeadMinionDamageLocation { range: 3, damage: 2 } }), // Stiff-pitch Witch
            _ => None,
        }
    }
    pub(crate) fn unit_rule_ability(self) -> Option<crate::hooks::units_artifacts::UnitRuleAbilitySpec> {
        use crate::hooks::units_artifacts::{TargetRange, UnitRuleAbility, UnitRuleAbilitySpec};
        match self.0 {
            26 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapLocationDamage { range: TargetRange::Nearby, amount: 4, exclude_self: true, token_per_death: None } }), // Ancient Dragon
            208 => Some(UnitRuleAbilitySpec { once_per_turn: true, effect: UnitRuleAbility::DamageAndUntapAdjacentOrdinary { amount: 1 } }), // Cranky Overseer
            252 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapSurfaceAndStrikeNearby }), // Diluvian Kraken
            261 => Some(UnitRuleAbilitySpec { once_per_turn: true, effect: UnitRuleAbility::WardAdjacentOtherMinion }), // Doctor Demetrius
            271 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapLocationDamage { range: TargetRange::Nearby, amount: 3, exclude_self: true, token_per_death: Some(Skeleton) } }), // Draconian Bonekite
            331 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapGainMana { amount: 2 } }), // Field Laborers
            405 => Some(UnitRuleAbilitySpec { once_per_turn: true, effect: UnitRuleAbility::BanishWeakMinionsAtAdjacent { max_power: 2 } }), // Golgor
            600 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapLocationDamage { range: TargetRange::Steps(3), amount: 4, exclude_self: false, token_per_death: None } }), // Midland Army
            1044 => Some(UnitRuleAbilitySpec { once_per_turn: false, effect: UnitRuleAbility::TapLocationDamage { range: TargetRange::Adjacent, amount: 2, exclude_self: false, token_per_death: None } }), // Vikings
            1173 => Some(UnitRuleAbilitySpec { once_per_turn: true, effect: UnitRuleAbility::MoveToAdjacentWaterSite }), // Swealand Longship
            _ => None,
        }
    }
    pub(crate) fn unit_rule_deathrite(self) -> Option<crate::hooks::units_artifacts::UnitRuleDeathrite> {
        use crate::hooks::units_artifacts::UnitRuleDeathrite;
        match self.0 {
            600 => Some(UnitRuleDeathrite::SummonTokenEachAdjacent { token: named::FootSoldier }), // Midland Army
            649 => Some(UnitRuleDeathrite::SummonTokenHere { token: named::Skeleton }), // Noisome Twosome
            _ => None,
        }
    }
    pub(crate) fn hook_deathrite(self) -> Option<crate::hooks::minions::deathrite::HookDeathrite> {
        use crate::hooks::minions::deathrite::HookDeathrite;
        match self.0 {
            186 => Some(HookDeathrite::PlayTopSiteToAdjacentVoidOrRubble), // Clay Golem
            93 => Some(HookDeathrite::SummonTokenHereForOpponent { token: named::Skeleton, count: 1 }), // Bitten
            159 => Some(HookDeathrite::ProceedToEndPhase), // Candlemas Monks
            217 => Some(HookDeathrite::ReturnSelfIfOtherMortal), // Crown Prince
            454 => Some(HookDeathrite::SetPlayersMaxLifeToCurrent), // Hemogoblin
            582 => Some(HookDeathrite::WardAlliedMinion), // Martyrs of Tomorrow
            795 => Some(HookDeathrite::DamageUnitsHere { amount: 3 }), // Sacred Scarabs
            796 => Some(HookDeathrite::WardHereSite), // Sacred Stag
            870 => Some(HookDeathrite::StrikeEachNearbyEnemy), // Sir Lamorak
            872 => Some(HookDeathrite::KillAdjacentEnemyMinion), // Sir Mordred
            878 => Some(HookDeathrite::ReturnSelfToHand), // Sir Tom Thumb
            977 => Some(HookDeathrite::ReturnSelfToHand), // The Ninth Legion
            _ => None,
        }
    }
    pub(crate) fn hook_end_of_turn(self) -> Option<HookEndOfTurn> {
        match self.0 {
            485 => Some(HookEndOfTurn::KillSelf), // Ignited
            740 => Some(HookEndOfTurn::StrikeSelfOrAdjacent), // Quarrelsome Kobolds
            743 => Some(HookEndOfTurn::MayStep), // Questing Beast
            934 => Some(HookEndOfTurn::UntapOtherAlly { scope: EndTurnScope::Nearby }), // Sugarplum Pixies
            1038 => Some(HookEndOfTurn::MaySubmerge { scope: EndTurnScope::Here }), // Vatn Draconis
            _ => None,
        }
    }
    pub(crate) fn combat_rule(self) -> Option<crate::catalog::minion_combat::CombatRule> {
        use crate::catalog::minion_combat::CombatRule;
        match self.0 {
            17 => Some(CombatRule::StrikeFirstWhileAttacking), // Albespine Pikemen
            133 => Some(CombatRule::OtherAlliesSiteAttackBonus { bonus: 3 }), // Boudicca
            211 => Some(CombatRule::ProjectilesFlyOver { adjacent_allies: false }), // Crawler
            212 => Some(CombatRule::ProjectilesFlyOver { adjacent_allies: true }), // Crawling Congregation
            305 => Some(CombatRule::NoDefensiveStrike), // Escyllion Cyclops
            341 => Some(CombatRule::HealControllerOnDamage { amount: 1 }), // Flagellant
            410 => Some(CombatRule::SuppressSiteThreshold), // Granary Rats
            498 => Some(CombatRule::LethalToEvil), // Intrepid Hero
            555 => Some(CombatRule::EnemiesCannotDefendAlone), // Lord of Fear
            558 => Some(CombatRule::OtherAlliesInWaterBodyBonus { bonus: 1 }), // Lord of Unland
            1147 => Some(CombatRule::NoDamageWhileAttacking), // Dust Devil
            _ => None,
        }
    }
    pub(crate) fn permanent_static_rule(self) -> Option<crate::catalog::artifacts_avatars::PermanentStaticRule> {
        use crate::catalog::artifacts_avatars::{EntryBlockFilter, PermanentStaticRule};
        match self.0 {
            40 => Some(PermanentStaticRule::UndeadRowPrivileges), // Arcade of Bones
            73 => Some(PermanentStaticRule::BlockEnemyGroundMovement), // Bailey
            189 => Some(PermanentStaticRule::DisableFaeriesHere), // Cold Iron Rod
            219 => Some(PermanentStaticRule::BlockEntry { filter: EntryBlockFilter::Evil }), // Crucifix
            682 => Some(PermanentStaticRule::RaiseNearbyDamageTo { minimum: 2 }), // Panpipes of Pnom
            808 => Some(PermanentStaticRule::BlockEntry { filter: EntryBlockFilter::Airborne }), // Scarecrow
            955 => Some(PermanentStaticRule::DiscountFirstKnight { discount: 1 }), // Templar
            _ => None,
        }
    }
    pub(crate) fn site_aura_static_rule(self) -> Option<crate::catalog::sites_auras::SiteAuraStaticRule> {
        use crate::catalog::sites_auras::SiteAuraStaticRule;
        match self.0 {
            221 => Some(SiteAuraStaticRule::PreventArtifactDropAndDamageBearer { damage: 1 }), // Cursed Iron
            911 => Some(SiteAuraStaticRule::RestrictAvatars), // Sphere of Animosity
            1160 => Some(SiteAuraStaticRule::DisableSurfacePermanents), // Man-made Ice Age
            263 => Some(SiteAuraStaticRule::PreventSiteAndMinionAttacks), // Dome of Osiros
            921 => Some(SiteAuraStaticRule::GrantSpellcasterHere), // Standing Stones
            _ => None,
        }
    }
    pub(crate) fn sentinel_trap_damage(self) -> Option<i16> {
        match self.0 {
            831 => Some(4), // Sentinel Trap
            _ => None,
        }
    }
    pub(crate) fn minion_entry_rule(self) -> Option<crate::catalog::minion_entry::MinionEntryRule> {
        use crate::catalog::minion_entry::MinionEntryRule;
        match self.0 {
            814 => Some(MinionEntryRule::GenesisTapAdjacentEnemyStepAway), // Screamer
            838 => Some(MinionEntryRule::GenesisTapNearbyEnemyDropAll), // Shameless Squire
            859 => Some(MinionEntryRule::GenesisSilenceAdjacentSite), // Sinterfee
            884 => Some(MinionEntryRule::GenesisDiscardSpellDrawSpell), // Sisters of Avalon
            892 => Some(MinionEntryRule::TransformAllyWithSubmerge { mana_cost: 3 }), // Slimy Mutants
            894 => Some(MinionEntryRule::GenesisSacrificeMinionOrDamage { damage: 4 }), // Slobbermaw
            933 => Some(MinionEntryRule::SummonOnKill(named::Skeleton)), // Stygian Archers
            952 => Some(MinionEntryRule::GenesisTaxOpponentSpells { amount: 1 }), // Tax Collector
            1001 => Some(MinionEntryRule::GenesisBounceAdjacentEvilMinion), // Town Priest
            1012 => Some(MinionEntryRule::UntapOnAttackKill), // Tvinnax Berserker
            1082 => Some(MinionEntryRule::TapNearbySummon), // Winter Nymph
            1100 => Some(MinionEntryRule::GenesisSummonProtected { minion: named::Ghoul, count: 2 }), // Young Master Damion
            1175 => Some(MinionEntryRule::EndTurnStrikeAdjacent), // Tusslin' Trolls
            _ => None,
        }
    }
    pub(crate) fn minion_trigger_rule(self) -> Option<crate::catalog::minion_triggers::MinionTriggerRule> {
        use crate::catalog::minion_triggers::MinionTriggerRule;
        match self.0 {
            42 => Some(MinionTriggerRule::GenesisPrivateSpell), // Archangel Gabriel
            43 => Some(MinionTriggerRule::GenesisStepThenStrikeEnemies), // Archangel Michael
            44 => Some(MinionTriggerRule::GenesisStrikeOrWardNearbyAvatar), // Archangel Raphael
            161 => Some(MinionTriggerRule::GenesisBanishFromOneCemetery { count: 3 }), // Carrion Beetles
            275 => Some(MinionTriggerRule::GenesisStrikeAvatarUnlessDiscard), // Dreadwing
            605 => Some(MinionTriggerRule::GenesisMayReturnMinionDiedThisTurn), // Miracle Workers
            760 => Some(MinionTriggerRule::GenesisBanishBecomeDemon { count: 3, power_bonus: 2 }), // Redmane Hyena
            866 => Some(MinionTriggerRule::RevealTransformAlliedMortal), // Sir Gareth
            970 => Some(MinionTriggerRule::CompelEnemyAttack), // The Green Knight
            1012 => Some(MinionTriggerRule::MustAttackUnit), // Tvinnax Berserker
            1045 => Some(MinionTriggerRule::GenesisMayDamageAdjacent { damage: 2 }), // Vile Imp
            1095 => Some(MinionTriggerRule::EndTurnBanishTwoReturnOneFromThree), // Xeraphine Konrul
            _ => None,
        }
    }
    pub(crate) fn unit_projectile_rule(self) -> Option<crate::catalog::unit_projectiles::UnitProjectileRule> {
        use crate::catalog::unit_projectiles::UnitProjectileRule;
        match self.0 {
            124 => Some(UnitProjectileRule::SacrificeUndeadShoot { damage: 3 }), // Bone Spear
            190 => Some(UnitProjectileRule::EndTurnShoot { damage: 1 }), // Colicky Dragonettes
            _ => None,
        }
    }
    pub(crate) fn turn_choice_rule(self) -> Option<crate::catalog::minion_turn_choices::TurnChoiceRule> {
        use crate::catalog::minion_turn_choices::TurnChoiceRule;
        match self.0 {
            551 => Some(TurnChoiceRule::EndTurnCopyNearby), // Locusts of Illyria
            631 => Some(TurnChoiceRule::SwapNearbyEmptySites), // Mover of Mountains
            761 => Some(TurnChoiceRule::EndTurnEatOrShoot), // Regurgitator
            1153 => Some(TurnChoiceRule::EndTurnFreezeHere), // Hibernal Legion
            1167 => Some(TurnChoiceRule::GenesisDrawPrivateSpell), // Runeling
            _ => None,
        }
    }
    pub(crate) fn genesis_zone_rule(self) -> Option<crate::catalog::genesis_zones::GenesisZoneRule> {
        use crate::catalog::genesis_zones::GenesisZoneRule;
        match self.0 {
            167 => Some(GenesisZoneRule::GenesisMaySacrificeOtherDraw { count: 1 }), // Cauldron Crones
            375 => Some(GenesisZoneRule::TapPlayTopSiteMoveLoseAbility), // Frontier Settlers
            1139 => Some(GenesisZoneRule::GenesisPlayTopSiteToAdjacentRubble), // Emberleaf Dryad
            1165 => Some(GenesisZoneRule::GenesisPlayOrDrawSite), // Reed Cord Measurer
            _ => None,
        }
    }
    pub(crate) fn search_rule(self) -> Option<crate::search::SearchRule> {
        use crate::search::SearchRule;
        match self.0 {
            54 => Some(SearchRule::DistinctBeastsUpToCostX), // Assorted Animals
            157 => Some(SearchRule::ExceptionalMortal), // Call to War
            459 => Some(SearchRule::CheapArtifact), // Highland Princess
            443 => Some(SearchRule::LimitOpponentSearchTop { count: 3 }), // Haystack
            _ => None,
        }
    }
    pub(crate) fn end_turn_policy(self) -> Option<crate::turn::end::EndTurnPolicy> {
        use crate::turn::end::EndTurnPolicy;
        match self.0 {
            998 => Some(EndTurnPolicy::ReturnToOwnerHand), // Torshammar Trinket
            1055 => Some(EndTurnPolicy::DelayedDestroyTarget), // Warp Spasm
            195 => Some(EndTurnPolicy::ClaimUnoccupiedSite), // Conqueror Worm
            400 => Some(EndTurnPolicy::MayBurrow), // Gneissgnath Gnomes
            681 => Some(EndTurnPolicy::UntapIfCastNonFireSpell), // Panorama Manticore
            _ => None,
        }
    }
    pub(crate) fn start_turn_policy(self) -> Option<crate::turn::start::StartTurnPolicy> {
        use crate::turn::start::StartTurnPolicy;
        match self.0 {
            210 => Some(StartTurnPolicy::AttackOrStepTowardClosestMinion), // Crave Golem
            1185 => Some(StartTurnPolicy::MaySacrificeSelfAndOtherArtifactDraw { count: 1 }), // Treasure
            827 => Some(StartTurnPolicy::PeekTopSiteOrSpellMayBottom), // Seer
            428 => Some(StartTurnPolicy::PullNearbyEnemyOneStep), // Guile Sirens
            826 => Some(StartTurnPolicy::EachPlayerDrawPerFaerie), // Seelie Court
            995 => Some(StartTurnPolicy::TapNearbyEnemy), // Tooth Faeries
            1024 => Some(StartTurnPolicy::EachPlayerDiscardPerFaerie), // Unseelie Court
            1064 => Some(StartTurnPolicy::WinWithGuests { guests: [named::KingArthur, named::QueenGuinevere] }), // Wedding Hall
            _ => None,
        }
    }
    pub(crate) fn carried_by_beast(self) -> bool {
        matches!(self.0,
            878
        )
    }
    pub(crate) fn kill_trigger_policy(self) -> Option<crate::catalog::warp::KillTriggerPolicy> {
        use crate::catalog::warp::KillTriggerPolicy;
        match self.0 {
            1055 => Some(KillTriggerPolicy::UntapAttacker), // Warp Spasm
            _ => None,
        }
    }
    pub(crate) fn immediate_magic_rule(self) -> Option<crate::catalog::immediate_magic::ImmediateMagicRule> {
        use crate::catalog::immediate_magic::ImmediateMagicRule;
        match self.0 {
            196 => Some(ImmediateMagicRule::WardAndTransformSite { form: named::ConsecratedGround }), // Consecrate
            213 => Some(ImmediateMagicRule::NextStrikeDamageBonus { stacks: 1 }), // Critical Strike
            245 => Some(ImmediateMagicRule::StrikeAndTransformSite { form: named::DesecratedGround }), // Desecrate
            325 => Some(ImmediateMagicRule::TriggerDeathriteStealthAndDraw { draw: 1 }), // Feign Death
            336 => Some(ImmediateMagicRule::DamagePullAndDraw { damage: 1, draw: 1 }), // Fire Harpoons!
            391 => Some(ImmediateMagicRule::NextStrikeHealsAndDraw { draw: 1 }), // Gift of the Raven
            474 => Some(ImmediateMagicRule::DealOuterVoidSpellsKeepVoidwalkOrMonster), // Howl from Beyond
            492 => Some(ImmediateMagicRule::StealMinionWhileStealthed), // Infiltrate
            497 => Some(ImmediateMagicRule::SubmergeOrPullToVoid), // Into the Abyss
            524 => Some(ImmediateMagicRule::AvatarUndefendableAndDrawOnAttack), // Kiss of Judas
            642 => Some(ImmediateMagicRule::DrawPerDistinctNearbyUndeadOrInstrument), // Necronomiconcert
            662 => Some(ImmediateMagicRule::EmpowerAlliesThisTurn { power: 1 }), // Onslaught
            821 => Some(ImmediateMagicRule::TargetDrawsAndTakesMaxCost { draw: 2 }), // Searing Truth
            844 => Some(ImmediateMagicRule::PreventPerNearbyAlly { reduction: 1 }), // Shield Wall
            913 => Some(ImmediateMagicRule::AllyStrikesEachEnemyHere), // Spin Attack
            953 => Some(ImmediateMagicRule::SnatchNearbyArtifact), // Telekinesis
            1006 => Some(ImmediateMagicRule::SubmergeTargetMinion), // Trial by Water
            1014 => Some(ImmediateMagicRule::ExchangeLifeTotals), // Twist of Fate
            1111 => Some(ImmediateMagicRule::StrikeSiteAndDamageNearby { damage: 2 }), // Ground Slam
            _ => None,
        }
    }
    pub(crate) fn deck_look_rule(self) -> Option<crate::sites::river_genesis::OrderRule> {
        use crate::sites::river_genesis::OrderRule;
        match self.0 {
            216 => Some(OrderRule::KeepTopSite), // Crossroads
            514 => Some(OrderRule::RaiseBottomSpell), // Kelp Cavern
            655 => Some(OrderRule::OrderTopSpells), // Observatory
            _ => None,
        }
    }
    pub(crate) fn water_flood_rule(self) -> Option<crate::catalog::water_avatar::WaterFloodRule> {
        use crate::catalog::water_avatar::WaterFloodRule;
        match self.0 {
            66 => Some(WaterFloodRule { diagonal_reach: false, teleport: true, tap_non_submerged: false }), // Avatar of Water
            1060 => Some(WaterFloodRule { diagonal_reach: true, teleport: false, tap_non_submerged: true }), // Waveshaper
            _ => None,
        }
    }
    pub(crate) fn egg_rule(self) -> Option<crate::artifact_life::Egg> {
        use crate::artifact_life::Egg;
        match self.0 {
            28 => Some(Egg { life_delta: 1 }), // Angel's Egg
            250 => Some(Egg { life_delta: -1 }), // Devil's Egg
            _ => None,
        }
    }
    pub(crate) fn death_life_rule(self) -> Option<crate::artifact_life::DeathLifeRule> {
        use crate::artifact_life::DeathLifeRule;
        match self.0 {
            16 => Some(DeathLifeRule { heal_controller: true, amount: 1 }), // Alabaster Box
            107 => Some(DeathLifeRule { heal_controller: false, amount: 1 }), // Bleeding Skull
            _ => None,
        }
    }
    pub(crate) fn unit_transport_ongoing(self) -> Option<crate::ecs::attachment::UnitTransport> {
        use crate::ecs::attachment::UnitTransport;
        match self.0 {
            139 => Some(UnitTransport::Belly), // Brobdingnag Bullfrog
            _ => None,
        }
    }
    pub(crate) fn unit_transport(self) -> Option<crate::ecs::attachment::UnitTransport> {
        use crate::ecs::attachment::UnitTransport;
        match self.0 {
            119 => Some(UnitTransport::AdjacentEnemies { weaker_only: true, disable: true }), // Bodach Bogeyman
            430 => Some(UnitTransport::OneWeakerAlliedMinion), // Haast Eagle
            478 => Some(UnitTransport::OneAnyMinion), // Hyperparasite
            699 => Some(UnitTransport::OneAlliedMinion), // Phantom Steed
            920 => Some(UnitTransport::AnyMinions), // Stagecoach
            1103 => Some(UnitTransport::AlliedMinions), // Zephyranne Airship
            _ => None,
        }
    }
    pub(crate) fn casts_top_dragon_discount(self) -> bool {
        match self.0 {
            207 => true, // Cradle of Etherrum
            _ => false,
        }
    }
    pub(crate) fn recasts_banished_dead_minion(self) -> bool {
        match self.0 {
            235 => true, // Deathspeaker
            _ => false,
        }
    }
    pub(crate) fn extends_surface_range(self) -> bool {
        match self.0 {
            1034 => true, // Vantage Hills
            _ => false,
        }
    }
    pub(crate) fn steps_after_ranged_strike(self) -> bool {
        match self.0 {
            526 => true, // Kite Archer
            _ => false,
        }
    }
    pub(crate) fn allies_wrap_vertical(self) -> bool {
        match self.0 {
            793 => true, // Ruler of Thul
            _ => false,
        }
    }
    pub(crate) fn avatar_site_action(self) -> Option<crate::sites::play::AvatarSiteAction> {
        use crate::sites::play::AvatarSiteAction;
        match self.0 {
            30 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Animist
            46 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Archimago
            63 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Avatar of Air
            64 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Avatar of Earth
            65 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Avatar of Fire
            66 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Avatar of Water
            84 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Battlemage
            102 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Bladedancer
            202 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Corruptor
            235 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Deathspeaker
            272 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Dragonlord
            282 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Druid
            285 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Duplicator
            295 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Elementalist
            297 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Enchantress
            345 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Flamecaller
            381 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Geomancer
            439 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Harbinger
            489 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Imposter
            496 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Interrogator
            504 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Ironclad
            572 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: false }), // Magician
            641 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Necromancer
            696 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Persecutor
            751 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Realm-Eater
            806 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Savior
            827 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Seer
            904 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Sorcerer
            906 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Sparkmage
            910 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Spellslinger
            955 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Templar
            1060 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Waveshaper
            1084 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Witch
            1108 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Frost Mage
            1109 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Lavamancer
            1180 => Some(AvatarSiteAction { play_from_hand: true, draw_from_atlas: true }), // Seeker
            _ => None,
        }
    }
    pub(crate) fn marked_cast_policy(self) -> Option<crate::casting::minion::MarkedCastPolicy> {
        use crate::casting::minion::MarkedCastPolicy;
        match self.0 {
            439 => Some(MarkedCastPolicy { setup_squares: 3, discount: 1 }), // Harbinger
            _ => None,
        }
    }
    pub(crate) fn replaces_avatar_on_cast(self) -> bool {
        match self.0 {
            592 => true, // Mephistopheles
            _ => false,
        }
    }
    pub(crate) fn summons_evil_from_hand(self) -> bool {
        match self.0 {
            592 => true, // Mephistopheles
            _ => false,
        }
    }
    pub(crate) fn cast_to_water_only(self) -> bool {
        match self.0 {
            563 => true, // Lugbog Cat
            _ => false,
        }
    }
    pub(crate) fn cast_without_nearby_allies(self) -> bool {
        match self.0 {
            1120 => true, // Lone Wolf
            _ => false,
        }
    }
    pub(crate) fn cast_to_outer_columns(self) -> bool {
        match self.0 {
            362 => true, // Forsaken
            _ => false,
        }
    }
    pub(crate) fn cast_to_corners(self) -> bool {
        match self.0 {
            268 => true, // Dormant Monstrosity
            977 => true, // The Ninth Legion
            _ => false,
        }
    }
    pub(crate) fn cast_in_void(self) -> bool {
        match self.0 {
            268 => true, // Dormant Monstrosity
            _ => false,
        }
    }
    pub(crate) fn cast_under_any_site(self) -> bool {
        match self.0 {
            835 => true, // Sewer Rats
            _ => false,
        }
    }
    pub(crate) fn location_reduction(self) -> Option<(crate::casting::minion::Population, u16)> {
        match self.0 {
            268 => Some((crate::casting::minion::Population::HereOrAdjacent, 2)), // Dormant Monstrosity
            445 => Some((crate::casting::minion::Population::EnemiesInWaterBody, 1)), // Hearkening Kraken
            _ => None,
        }
    }
    pub(crate) fn death_preventions(self) -> u8 {
        match self.0 {
            95 => 8, // Black Cat
            _ => 0,
        }
    }
    pub(crate) fn controls_all_random(self) -> bool {
        match self.0 {
            530 => true, // Kythera Mechanism
            _ => false,
        }
    }
    pub(crate) fn controls_opponent_random(self) -> bool {
        match self.0 {
            95 => true, // Black Cat
            _ => false,
        }
    }
    pub(crate) fn equipment_ranged_range(self) -> u8 {
        match self.0 {
            316 => 3, // Fail-not Bow
            686 => 1, // Peacemaker Arbalest
            1010 => 1, // Truesight Crossbow
            _ => 0,
        }
    }
    pub(crate) fn omphalos_elements(self) -> u8 {
        use crate::cards::Elements;
        match self.0 {
            19 => Elements::EARTH | Elements::WATER, // Algor Omphalos
            176 => Elements::AIR | Elements::FIRE, // Char Omphalos
            225 => Elements::AIR | Elements::WATER, // Dank Omphalos
            997 => Elements::EARTH | Elements::FIRE, // Torrid Omphalos
            _ => 0,
        }
    }
    pub(crate) fn minion_condition(self) -> Option<crate::sites::rules::MinionCondition> {
        use crate::sites::rules::MinionCondition;
        match self.0 {
            67 => Some(MinionCondition::ChargeAndLethalIfAllyDiedLastTurn), // Avenging Angel
            81 => Some(MinionCondition::SacrificeSkeletonToSummonFromCemetery { mana_cost: 2, use_skeleton_region: false }), // Barrow Wight
            122 => Some(MinionCondition::SacrificeSkeletonToSummonFromCemetery { mana_cost: 1, use_skeleton_region: true }), // Bone Jumble
            164 => Some(MinionCondition::CastEliteOrUniqueDiesIfLeaves), // Castle Haunt
            300 => Some(MinionCondition::PowerIfLostLifeThisTurn { bonus: 2 }), // Enraged Familiar
            326 => Some(MinionCondition::LeapOverAdjacentSites), // Felbog Frog Men
            367 => Some(MinionCondition::SacrificeSkeletonToSummonFromCemetery { mana_cost: 1, use_skeleton_region: true }), // Fowl Bones
            462 => Some(MinionCondition::DisabledUntilNearbyMortalOrBeastDies), // Hollow One
            513 => Some(MinionCondition::FreeCastIfAlliedMortalDiedThisTurn), // Keening Banshee
            1105 => Some(MinionCondition::SacrificeSkeletonToSummonFromCemetery { mana_cost: 4, use_skeleton_region: true }), // Zombie Bruiser
            _ => None,
        }
    }
    pub(crate) fn artifact_activation(self) -> Option<crate::artifact_activation::Ability> {
        use crate::artifact_activation::{Ability, Equipment, Relic};
        use crate::cards::Elements;
        match self.0 {
            82 => Some(Ability::Relic(Relic::DestroyStructure)), // Battering Ram
            147 => Some(Ability::Relic(Relic::Weapon(Weapon { cost: WeaponCost::OnceOnYourTurn, target: WeaponTarget::AdjacentMinion, damage: 1 }))), // Bull Whip
            200 => Some(Ability::Equipment(Equipment::LaunchDeadMinion)), // Corpse Catapult
            328 => Some(Ability::Relic(Relic::ManaOrBanish)), // Ferryman's Coin
            365 => Some(Ability::Relic(Relic::Discount { elements: Elements::AIR | Elements::EARTH | Elements::FIRE | Elements::WATER, amount: 4 })), // Four Waters of Paradise
            453 => Some(Ability::Equipment(Equipment::StoreSacrifice)), // Hemogoblet
            466 => Some(Ability::Equipment(Equipment::Purify)), // Holy Water
            560 => Some(Ability::Equipment(Equipment::ControlHere)), // Love Potion
            588 => Some(Ability::DragShot), // Meat Hook
            609 => Some(Ability::Relic(Relic::Discount { elements: Elements::AIR, amount: 3 })), // Mix Aer
            610 => Some(Ability::Relic(Relic::Discount { elements: Elements::WATER, amount: 3 })), // Mix Aqua
            611 => Some(Ability::Relic(Relic::Discount { elements: Elements::FIRE, amount: 3 })), // Mix Ignis
            612 => Some(Ability::Relic(Relic::Discount { elements: Elements::EARTH, amount: 3 })), // Mix Terra
            684 => Some(Ability::Equipment(Equipment::LaunchDiscard)), // Payload Trebuchet
            704 => Some(Ability::Equipment(Equipment::BanishToSummon(named::Skeleton))), // Pile of Skulls
            716 => Some(Ability::Relic(Relic::DrawAndTakeDamage)), // Pnakotic Manuscript
            773 => Some(Ability::Equipment(Equipment::PiercingThrow {damage:3, strike_first:true})), // Rhongomyniad
            850 => Some(Ability::Relic(Relic::Weapon(Weapon { cost: WeaponCost::TapBearerAndAlly, target: WeaponTarget::UnitWithinTwoSteps, damage: 3 }))), // Siege Ballista
            854 => Some(Ability::Collection { exceptional: true }), // Silver Bullet
            907 => Some(Ability::Equipment(Equipment::TeleportAndKill)), // Spear of Destiny
            994 => Some(Ability::Collection { exceptional: false }), // Toolbox
            1070 => Some(Ability::Relic(Relic::GrantSpellcaster)), // Wiccan Tools
            _ => None,
        }
    }
    pub(crate) fn site_transform(self) -> Option<crate::ecs::identity::SiteTransform> {
        use crate::cards::Thresholds;
        use crate::ecs::identity::SiteTransform;
        match self.0 {
            469 => Some(SiteTransform { threshold: Thresholds { air: 0, earth: 0, fire: 6, water: 0 }, tribe: crate::tribes::Demon, flooded_rubble: false }), // Horns of Behemoth
            505 => Some(SiteTransform { threshold: Thresholds { air: 0, earth: 0, fire: 0, water: 8 }, tribe: crate::tribes::Monster, flooded_rubble: true }), // Island Leviathan
            _ => None,
        }
    }
    pub(crate) fn site_income(self) -> crate::sites::rules::SiteIncome {
        use crate::sites::rules::SiteIncome;
        match self.0 {
            62 => SiteIncome::Shared,
            154 | 397 | 509 | 991 => SiteIncome::BackRow,
            181 => SiteIncome::SharedWithWater,
            638 => SiteIncome::UniqueEnemyDead,
            962 => SiteIncome::AdjacentVoid,
            _ => SiteIncome::Standard,
        }
    }
    pub(crate) fn is_seasonal_river(self) -> bool { matches!(self.0, 60 | 917 | 935 | 1083) }
    pub fn requires_unique_pairs(self) -> bool { matches!(self.0, 285) }
    pub fn requires_unique_atlas(self) -> bool { matches!(self.0, 683) }
    pub(crate) fn unlimited_spellbook_copies(self) -> bool { matches!(self.0, 419 | 763) }
    pub(crate) fn replaceable_as_rubble(self) -> bool { matches!(self.0, 790) }
    pub(crate) fn eligible_for_skeleton_sacrifice(self) -> bool { matches!(self.0, 887) }
    pub(crate) fn eligible_for_damion_protection(self) -> bool { matches!(self.0, 386) }
    pub(crate) fn erupts_at_turn_start(self) -> bool { matches!(self.0, 1137) }
    pub(crate) fn grants_evil_occupancy_life_loss(self) -> bool { matches!(self.0, 239) }
    pub(crate) fn submerges_minions_at_turn_end(self) -> bool { matches!(self.0, 984) }
    pub(crate) fn alternate_minion_cost(self) -> bool { matches!(self.0, 231) }
    pub(crate) fn protects_own_site(self) -> bool { matches!(self.0, 117) }
    pub(crate) fn immutable_site(self) -> bool { matches!(self.0, 87) }
    pub(crate) fn is_fire_spellcaster_site(self) -> bool { matches!(self.0, 782) }
    pub(crate) fn collection_genesis(self) -> Option<(&'static [Self], crate::cards::Thresholds)> {
        use crate::cards::Thresholds;
        Some(match self.0 {
            361 => (const { &[named::PenitentKnight] }, Thresholds { air: 0, earth: 2, fire: 0, water: 0 }), // Forlorn Keep
            363 => (const { &[named::Ghoul] }, Thresholds { air: 2, earth: 0, fire: 0, water: 0 }), // Forsaken Crypt
            613 => (const { &[named::Hellhounds] }, Thresholds { air: 0, earth: 0, fire: 2, water: 0 }), // Molten Maar
            689 => (const { &[named::HorribleHybrids] }, Thresholds { air: 0, earth: 0, fire: 0, water: 2 }), // Peculiar Port
            1009 => (const { &[named::ElthamTownsfolk, named::SeravaTownsfolk] }, Thresholds { air: 0, earth: 0, fire: 0, water: 0 }), // Troubled Town
            _ if matches!(self.collection_entry(),Some(CollectionEntry::CastAlphaBeastHere {..})) => (Self::ALPHA_BEASTS, Thresholds::default()),
            _ => return None,
        })
    }
    pub(crate) const ALPHA_BEASTS: &'static [Self] = &[crate::cards::CardId(6), crate::cards::CardId(51), crate::cards::CardId(61), crate::cards::CardId(69), crate::cards::CardId(77), crate::cards::CardId(86), crate::cards::CardId(115), crate::cards::CardId(139), crate::cards::CardId(195), crate::cards::CardId(198), crate::cards::CardId(326), crate::cards::CardId(388), crate::cards::CardId(419), crate::cards::CardId(429), crate::cards::CardId(430), crate::cards::CardId(460), crate::cards::CardId(472), crate::cards::CardId(512), crate::cards::CardId(540), crate::cards::CardId(591), crate::cards::CardId(614), crate::cards::CardId(632), crate::cards::CardId(680), crate::cards::CardId(681), crate::cards::CardId(699), crate::cards::CardId(708), crate::cards::CardId(715), crate::cards::CardId(720), crate::cards::CardId(725), crate::cards::CardId(744), crate::cards::CardId(786), crate::cards::CardId(795), crate::cards::CardId(801), crate::cards::CardId(811), crate::cards::CardId(817), crate::cards::CardId(825), crate::cards::CardId(882), crate::cards::CardId(901), crate::cards::CardId(919), crate::cards::CardId(939), crate::cards::CardId(1007), crate::cards::CardId(1011), crate::cards::CardId(1020), crate::cards::CardId(1021), crate::cards::CardId(1073), crate::cards::CardId(1099)];
    pub(crate) fn alpha_printing(self) -> Option<AlphaPrinting> {
        match self.0 {
            720 => Some(AlphaPrinting { cost: 2, power_delta: -1 }), // Polar Bears
            _ => None,
        }
    }
    pub(crate) fn is_bear(self) -> bool { matches!(self.0, 143 | 720 | 145) }
    pub(crate) fn is_cemetery_bear(self) -> bool { self.is_bear() || matches!(self.special_action(),Some(SpecialAction::TransformMortalOrBearFromHand{..})) }
    pub(crate) fn has_targeted_ability(self) -> bool { matches!(self.0, 26 | 29 | 47 | 48 | 77 | 82 | 93 | 120 | 139 | 185 | 200 | 242 | 270 | 271 | 322 | 370 | 387 | 398 | 415 | 484 | 488 | 495 | 531 | 560 | 569 | 596 | 600 | 672 | 684 | 756 | 764 | 783 | 814 | 838 | 850 | 872 | 900 | 906 | 926 | 970 | 973 | 1001 | 1007 | 1018 | 1037 | 1044 | 1045 | 1084 | 1108 | 1118 | 1119 | 1128 | 1131 | 1138 | 1152) }
}

pub(crate) struct AlphaPrinting {
    pub cost: u8,
    pub power_delta: i8,
}

impl crate::cards::CardId {
    pub const fn start_reveal(self) -> Option<crate::reveal::RevealTop> {
        use crate::reveal::*;
        match self.0 {
            626 => Some(reveal_top(Controller).minions(MaySummonHere)),
            _ => None,
        }
    }
}

impl crate::cards::CardId {
    pub const fn end_reveal(self) -> Option<crate::reveal::RevealTop> {
        use crate::reveal::*;
        match self.0 {
            550 => Some(reveal_top(Opponent).minions(SummonHere).rest(Bottom)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SitePlacement {
    Corner,
    VoidAdjacent,
    ReplaceEliteOrUnique,
    ReturnOwned,
    CopyNearby,
    OpenRift,
}
impl crate::cards::CardId {
    pub(crate) fn placement(self) -> Option<SitePlacement> {
        Some(match self.0 {
            199 => SitePlacement::Corner, // Cornerstone
            292 => SitePlacement::VoidAdjacent, // Edge of the World
            447 => SitePlacement::ReplaceEliteOrUnique, // Heirloom Lost
            606 => SitePlacement::ReturnOwned, // Mirage
            607 => SitePlacement::CopyNearby, // Mirror Realm
            776 => SitePlacement::OpenRift, // Rift Valley
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WallRule {
    BlockAir,
    Thorns,
    Burn,
    BlockGround,
}
impl crate::cards::CardId {
    pub(crate) fn wall_rule(self) -> Option<WallRule> {
        Some(match self.0 {
            1050 => WallRule::BlockAir, // Wall of Air
            1051 => WallRule::Thorns, // Wall of Brambles
            1052 => WallRule::Burn, // Wall of Fire
            1053 => WallRule::BlockGround, // Wall of Ice
            _ => return None,
        })
    }
}
