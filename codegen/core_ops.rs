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
