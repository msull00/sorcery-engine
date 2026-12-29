use super::*;

printings! { Artifact;
    /// When picked up, bearer's controller draws a card. Teleport the Treasures to the top of a random site or void.
    _13TreasuresOfBritain {
        artifact => ArtifactAbilitySpec::PickupDrawAndTeleport;
    },
    /// Whenever a minion dies nearby, you heal 1.
    AlabasterBox {
        death_life => DeathLifeSpec {
            heal_controller: true,
            amount: 1,
        };
    },
    /// Earth and Water Spellcaster
    ///
    /// At the end of your turn, this Omphalos draws a spell, which only it can cast. Minions it casts must be summoned here.
    AlgorOmphalos {
        keywords [ElementalSpellcaster(&[Earth, Water])];
        omphalos_elements => OmphalosElements([OmphalosElement::Earth, OmphalosElement::Water]);
    },
    /// Bearer has Burrowing, Submerge, and Voidwalk, if it's a minion.
    AllTerrainVestments {
        layers => MinionTravel;
    },
    /// Provides (A) and ① to its controller.
    AmethystCore {
        intrinsic [Provides(&[Air])];
        mana => Income::Controller(1);
    },
    /// Bearer can't be targeted or damaged by magic.
    AmuletOfNiniane {
        intrinsic [MagicProtected];
        layers => ProtectBearerFromMagic;
    },
    /// At the end of each turn, the controller of Angel's Egg's site heals 1 life.
    AngelsEgg {
        egg => 1;
    },
    /// Provides (W) and ① to its controller.
    AquamarineCore {
        intrinsic [Provides(&[Water])];
        mana => Income::Controller(1);
    },
    /// While in this row, Undead move freely and can't be targeted or damaged by magic.
    ArcadeOfBones {
        intrinsic [MagicProtected];
        permanent_static => PermanentStaticRuleSpec::UndeadRowPrivileges;
    },
    /// Enemies can't move to here on the ground.
    Bailey {
        permanent_static => PermanentStaticRuleSpec::BlockEnemyGroundMovement;
    },
    /// Units here have “Tap → Destroy target adjacent Wall or Monument.”
    BatteringRam {
        artifact_activations: named => ArtifactActivationSpec::DestroyStructure;
    },
    /// At the end of your turn, untap all nearby allies.
    Belfry = from_text,
    /// Black Obelisk's site has “At the start of your turn, lose 2 life and gain ② this turn.”
    BlackObelisk {
        site_upkeep => SiteUpkeep::LoseLifeGainMana { loss: 2, mana: 2 };
    },
    /// Bearer has +3 power, but it can't drop this Weapon and its controller loses 2 life at the end of their turn.
    BladeOfThorns {
        intrinsic [CantDrop];
        layers => Bearer(Fixed(3));
        artifact_liability.clauses(&["EndOfTurn/0"]) => Liability::ControllerLoss { life: 2 };
    },
    /// If a spell or non-basic ability can target—in order of precedence—Blasted Oak, its site or location, or anything else at its site or location, it must.
    BlastedOak {
        interaction.clauses(&["Static/0"]) => Interaction::TargetPriority {
            source: 3,
            site: 2,
            occupant: 1,
        };
    },
    /// Whenever a minion dies nearby, your opponent loses 1 life.
    BleedingSkull {
        death_life => DeathLifeSpec {
            heal_controller: false,
            amount: 1,
        };
    },
    /// This site is disabled.
    Blightstone {
        court_rule.clauses(&["Static/0"]) => CourtRule::DisableHostSite { surface_only: true };
    },
    /// Whenever bearer casts magic that chooses a single allied minion, Ward that ally.
    BookOfBlessings {
        cast_response.clauses(&["CastReaction/0"]) => CastResponse::WardSingleChosenAlliedMinion { bearer_only: true };
    },
    /// Once on your turn, Spellcaster bearer may cast a dead minion. It becomes Undead instead and is banished if it dies.
    BookOfTheDead {
        document_cast => DocumentCast::OnceCastDeadAsUndeadBanishOnDeath {
            spellcaster_bearer: true,
        };
    },
    /// Once on your turn, bearer may deal 1 damage to target adjacent minion.
    BullWhip {
        artifact_activations: named => ArtifactActivationSpec::Weapon(Weapon {
            cost: WeaponCost::OnceOnYourTurn,
            target: WeaponTarget::AdjacentMinion,
            damage: 1,
        });
    },
    /// If cast, conjure this under an allied land site of an opponent's choice.
    ///
    /// When Buried Treasure is carried to the surface, its controller sacrifices it and draws two cards.
    BuriedTreasure {
        permanent_rule => OpponentBuries {
            water: false,
            draw: 2,
        };
    },
    /// Genesis → Lock all minions with 2 or less power in this cage, tapped and disabled.
    CageOfSidrak {
        entry_choice => EntryChoice::CageMinions { max_power: 2 };
    },
    /// Whenever a player draws a card, that player taps their strongest untapped minion.
    ChainsOfPrometheus {
        draw_effect => DrawEffect::TapStrongest {
            untapped_only: true,
        };
    },
    /// Air and Fire Spellcaster
    ///
    /// At the end of your turn, this Omphalos draws a spell, which only it can cast. Minions it casts must be summoned here.
    CharOmphalos {
        keywords [ElementalSpellcaster(&[Air, Fire])];
        omphalos_elements => OmphalosElements([OmphalosElement::Air, OmphalosElement::Fire]);
    },
    /// Deathrite → Play your top site to an adjacent void or Rubble.
    ClayGolem {
        hook_deathrite => Deathrite(PlayTopSiteToAdjacentVoidOrRubble);
    },
    /// Faeries here are disabled.
    ColdIronRod {
        permanent_static => PermanentStaticRuleSpec::DisableFaeriesHere;
    },
    /// Tap bearer and another ally here, Banish a dead minion → Deal damage equal to the banished minion's power to each unit at target location up to three steps away.
    CorpseCatapult {
        artifact_activations: named => ArtifactActivationSpec::LaunchDeadMinion;
    },
    /// Any time during your turn, you may look at your next spell.
    ///
    /// You may cast Dragons from the top of your spellbook here for (1) less.
    CradleOfEtherrum {
        cradle_artifacts => true;
    },
    /// At the start of each player's turn, Crave Golem attacks a random minion within its range of motion, or takes a step toward the closest minion if it can't.
    CraveGolem {
        start_turn_policy: turn => StartTurnPolicySpec::AttackOrStepTowardClosestMinion;
    },
    /// Bearer has +3 power if they've ever killed a minion.
    CrownOfTheVictor {
        layers => Bearer(AfterKill(3));
    },
    /// Genesis → Return each Evil minion here to its owner’s hand.
    ///
    /// Evil minions can't enter this location.
    Crucifix {
        unit_genesis: paragraph => UnitGenesisSpec::BounceMinionsHere {
            filter: UnitFilterSpec::Evil,
        };
        permanent_static: paragraph => PermanentStaticRuleSpec::BlockEntry {
            filter: EntryBlockFilterSpec::Evil,
        };
    },
    /// Air and Water Spellcaster
    ///
    /// At the end of your turn, this Omphalos draws a spell, which only it can cast. Minions it casts must be summoned here.
    DankOmphalos {
        keywords [ElementalSpellcaster(&[Air, Water])];
        omphalos_elements => OmphalosElements([OmphalosElement::Air, OmphalosElement::Water]);
    },
    /// Spellcaster bearer may cast minion spells for (5), ignoring threshold.
    DeVermisMysteriis {
        rule_permissions: named => NamedPermission::AlternateMinionCost;
    },
    /// At the end of each turn, the controller of Devil's Egg's site loses 1 life.
    DevilsEgg {
        egg => -1;
    },
    /// Doomsday Device enters the realm with 6 counters. At the end of each player’s turn, remove a counter. When the last is removed, it detonates!
    ///
    /// Deals damage to each unit at affected locations:
    DoomsdayDevice {
        relic_event.clauses(&["EndOfTurn/0", "EndOfTurn/1", "Enter/0"]) => RelicEvent::EndTurnCountdown {
            counters: 6,
            quadrant: [[20, 8, 4], [8, 4, 2], [4, 2, 0]],
        };
    },
    /// Nearby allies can't be submerged.
    DriftwoodMarrows {
        movement => MovementRuleSpec::ProtectNearbySubmerge;
    },
    /// Damage dealt to minions nearby is lethal.
    DrumsOfDoom {
        prevent => LethalNearby;
    },
    /// Bearer has +1 power and is a Water Spellcaster.
    EerieCoral {
        layers => Caster(Water, 1);
    },
    /// Rip Erik's Curiosa to pieces → Draw a card from your collection.
    EriksCuriosa {
        collection_access.clauses(&["Activated/0"]) => CollectionAccessRule::RipToDraw {
            require_control: true,
        };
    },
    /// Provides (3) while in the void.
    EtherCore {
        artifact_income => ArtifactIncome::InVoid { mana: 3 };
    },
    /// Bearer has +1 power for each of their elements. If they have all four, they are also immune to damage.
    Excalibur {
        prevent: second_sentence => BearerAllElements;
        rules: first_sentence => Bearer(ElementCount);
    },
    /// Bearer has Ranged 3.
    FailNotBow {
        equipment_ranged_range => 3;
    },
    /// Whenever a nearby minion taps, its opponent draws a spell.
    FalseIdol {
        permanent_rule => OpponentDrawsOnNearbyTap { spells: 1 };
    },
    /// Banish this coin → Gain (1), or banish up to three cards from any cemetery.
    FerrymansCoin {
        artifact_activations: named => ArtifactActivationSpec::ManaOrBanish;
    },
    /// Whenever the flame stops at a new site, you heal 1 and your opponent loses 1 life.
    FlameOfTheFirstOnes {
        collection_access.clauses(&["Triggered/0", "Triggered/1"]) => CollectionAccessRule::NewSiteDrain { heal: 1, loss: 1 };
    },
    /// Bearer has +1 power, and its strikes splash full damage to each other enemy at a struck unit's location.
    FlamingSword {
        artifact => ArtifactAbilitySpec::SplashPowerWeapon;
        layers => Bearer(Fixed(1));
    },
    /// Sacrifice Four Waters → This turn, bearer's next elemental spell requires no threshold and costs (4) less to cast.
    FourWatersOfParadise = from_text,
    /// Bearer minion takes no damage from units with 4 or more power, and is also a Faerie.
    FourberieKnot {
        prevent => BearerAgainstPower(4);
    },
    /// If bearer is a minion and would die, instead fully heal it and banish Gilded Aegis.
    GildedAegis {
        mortality.clauses(&["DeathPrevented/0"]) => Mortality::HealBearerAndBanishSelf { minions_only: true };
    },
    /// Strike damage and life loss caused by nearby units is reduced to 2.
    GoldenHarp {
        equipment_rule => CapNearbyStrikes { amount: 2 };
    },
    /// If bearer would take strike damage, prevent it and return this helmet to hand.
    GoswhitHelmet {
        prevent => ReturnToPreventStrike;
    },
    /// Bearer takes and deals double strike damage against units.
    GrimGuisarme {
        artifact => ArtifactAbilitySpec::DoubleUnitStrikeDamage;
    },
    /// Bearer has +1 power and is a Fire Spellcaster.
    HandOfGlory {
        layers => Caster(Fire, 1);
    },
    /// Once on your turn, you may fill the goblet by sacrificing a minion here, or empty it if it's full. When you empty the goblet, you gain mana or heal life equal to that minion's power.
    Hemogoblet {
        artifact_activations: named => ArtifactActivationSpec::StoreSacrifice;
    },
    /// Damage dealt to units by Hemogolem's strikes heals you, but damage it takes is dealt to you as well.
    Hemogolem {
        artifact => ArtifactAbilitySpec::MirrorLifeLink;
    },
    /// Bearer has "Tap, Sacrifice this Holy Water → Throw a projectile. If it hits a minion, banish it if Evil, Ward it if not."
    HolyWater {
        artifact_activations: named => ArtifactActivationSpec::Purify;
    },
    /// Nearby minions have Charge.
    HornOfCaerleon {
        layers => Charge(NearbyMinions);
    },
    /// You may banish minions under your control, or from your hand or cemetery, to help cast the Colossus. It costs (1) less to cast for each.
    IAmColossus {
        printed => PrintedRule::AutomatonArtifactCost;
        payments.clauses(&["Cast/0"]) => Offer {
            zones: &[Realm, Hand, Cemetery],
            select: Minion,
            fate: Banish,
            less: 1,
            limit: u8::MAX,
            copy: false,
        };
    },
    /// Whenever a nearby Avatar draws a card, they lose life equal to the number of cards they've drawn this turn.
    IronMaiden {
        draw_effect => DrawEffect::NearbyLifeLoss { per_draw: 1 };
    },
    /// Can't be disabled or moved by force.
    IronManTalus {
        intrinsic [Immovable];
        artifact => ArtifactAbilitySpec::ImmuneToDisableAndForcedMove;
    },
    /// May be conjured to target enemy minion.
    ///
    /// Bearer is disabled.
    IronShackles {
        equipment_rule => DisableBearer {
            enemy_allowed: true,
        };
    },
    /// May be cast into the hands of any unit already carrying an artifact to banish that artifact.
    JustARock {
        artifact => ArtifactAbilitySpec::CastOntoCarriedArtifactToBanish;
    },
    /// Genesis → Archive the state of the realm.
    /// Deathrite → Return all archived cards to their recorded state. Then banish Kairos.
    KairosTheArchivist {
        archive_cycle.clauses(&["Deathrite/0", "Genesis/0"]) => ArchiveCycle::CaptureOnEntryRestoreOnDeath {
            banish_source: true,
        };
    },
    /// Provides (1).
    ///
    /// Bearer ignores site abilities.
    KeyToTheCity {
        mana => Income::Controller(1);
        equipment_rule: paragraph => BearerIgnoresSites;
    },
    /// Genesis → Avatar bearer hides its soul in Koschei's Egg, becoming immune to death blows. After three of your turns, or if the Egg leaves the realm, you lose.
    KoscheisEgg {
        permanent_rule => HideSoul { turns: 3 };
    },
    /// Bearer's controller determines all random outcomes.
    KytheraMechanism {
        instructions: instruction => Instruction::Determine(RandomRule::AllByBearerController);
    },
    /// Bearer's next strike against units deals +1 damage and strikes first, then Lance breaks.
    Lance with token() {
        artifact => ArtifactAbilitySpec::BreakOnFirstStrike { damage: 1 };
    },
    /// Bearer has “You control this site.”
    LandDeed {
        layers => ControlBearerSite;
    },
    /// Bearer has "Sacrifice Love Potion → Gain control of target enemy minion here until this unit leaves the realm."
    LovePotion {
        artifact_activations: named => ArtifactActivationSpec::ControlHere;
    },
    /// Bearer's controller has “Whenever you would determine an outcome at random, determine it an extra time and choose one.”
    LuckyCharm {
        random_event.clauses(&["Static/0"]) => RandomEvent::BearerExtraRolls { extra: 1 };
    },
    /// Spells cast by a nearby Spellcaster cost ② more to cast.
    MaddeningBells {
        court_rule.clauses(&["Static/0"]) => CourtRule::CasterSurcharge { nearby: 2 };
    },
    /// Opposite edges of the realm are connected.
    MagellanGlobe {
        edge_rule => EdgeRule::ConnectOpposite;
    },
    /// Bearer is silenced and can't drop Magnetic Muzzle.
    ///
    /// At the end of each player’s turn, if Magnetic Muzzle is abandoned, that player attaches it to a nearby minion.
    MagneticMuzzle {
        intrinsic [CantDrop];
        equipment_rule => SilenceAndReattach;
        layers => SilenceBearer;
        turn_event.clauses(&["EndOfTurn/0"]) => TurnEvent::EndAttachIfAbandoned { diagonal: true };
    },
    /// If one or more allies here would take damage, prevent it. If the damage was 3 or more, the barricade breaks.
    MakeshiftBarricade {
        equipment_rule => PreventAlliedDamage { break_at: 3 };
    },
    /// Bearer has +1 power and is an Earth Spellcaster.
    MandrakeJars {
        layers => Caster(Earth, 1);
    },
    /// Whenever a nearby minion can attack, it must.
    ///
    /// Nearby strikes against units deal double damage.
    MaskOfMayhem {
        equipment_rule => NearbyStrikes {
            mandatory: true,
            factor: 2,
        };
    },
    /// Bearer has "Tap → Shoot a projectile. If a unit is hit, drag it here, and bearer may fight it when it arrives."
    MeatHook {
        travel.clauses(&["Activated/0", "Activated/1", "Activated/2", "Static/0"]) => Travel::TapBearerToFire {
            move_shooter: false,
            arrival: OnArrival::Fight,
        };
    },
    /// Bearer has Spellcaster and +1 power for each magic spell they've cast this turn while holding Merlin's Staff.
    MerlinsStaff {
        equipment_rule => Spellcaster { power_per_cast: 1 };
    },
    /// Sacrifice Mix Aer → This turn, bearer's next Air spell requires no threshold and costs ③ less to cast.
    MixAer = from_text,
    /// Sacrifice Mix Aqua → This turn, bearer's next Water spell requires no threshold and costs ③ less to cast.
    MixAqua = from_text,
    /// Sacrifice Mix Ignis → This turn, bearer's next Fire spell requires no threshold and costs ③ less to cast.
    MixIgnis = from_text,
    /// Sacrifice Mix Terra → This turn, bearer's next Earth spell requires no threshold and costs ③ less to cast.
    MixTerra = from_text,
    /// At the end of their turn, this site's controller loses life equal to their unspent mana.
    NadirSeed {
        artifact_liability => Liability::SiteControllerUnspent { loss_per_mana: 1 };
    },
    /// Provides (E) and ① to its controller.
    OnyxCore {
        intrinsic [Provides(&[Earth])];
        mana => Income::Controller(1);
    },
    /// The first time each turn a Magic spell is cast nearby, Orb of Ba'al Berith creates a copy. The spell's controller may choose new targets.
    OrbOfBaalBerith {
        cast_response.clauses(&["Trigger/0"]) => CastResponse::CopyNearbyMagic {
            once_per_turn: true,
            diagonal: true,
        };
    },
    /// Damage caused by nearby units is increased to 2.
    PanpipesOfPnom {
        permanent_static => PermanentStaticRuleSpec::RaiseNearbyDamageTo { minimum: 2 };
    },
    /// Tap bearer and another ally here, Discard a card → Deal damage equal to the discarded card's mana cost to each unit at target location up to three steps away.
    PayloadTrebuchet {
        artifact_activations: named => ArtifactActivationSpec::LaunchDiscard;
    },
    /// Bearer has Ranged and its strikes deal 1 more damage to units for each of the following they are: Evil, artifact bearers, spellcasters, voidwalkers, submergers, burrowers, and Frogs.
    PeacemakerArbalest {
        equipment_ranged_range => 1;
        strike_rider.clauses(&["Static/1"]) => StrikeRider::BonusPerTrait {
            amount: 1,
            evil: true,
            bearer: true,
            caster: true,
            voidwalk: true,
            submerge: true,
            burrowing: true,
            frog: true,
        };
    },
    /// Nearby allies have +1 power while there are no enemies here.
    PendragonBanner {
        layers => Static(UncontestedNearbyAllies);
    },
    /// At the end of each player's turn, Pendulum of Peril kills all minions at its current location and another adjacent location of that player's choice.
    PendulumOfPeril {
        permanent_rule => KillHereAndAdjacent;
    },
    /// The first spell of each element cast by the bearer each turn costs ① less.
    PhilosophersStone {
        court_rule.clauses(&["Static/0"]) => CourtRule::FirstNewElementDiscount { amount: 1 };
    },
    /// Once on your turn, you may banish a card from a cemetery to summon a Skeleton token here.
    PileOfSkulls {
        artifact_activations: named => ArtifactActivationSpec::BanishForSkeleton;
    },
    /// Bearer is immobile if it has less than 3 power. If it has more than 3 power, prevent the first instance of damage it would take each turn.
    PlateOfTheWhale {
        prevent: second_sentence => FirstAbove(3);
        rules: first_sentence => ImmobileBelow(3);
    },
    /// Bearer has “Tap → Reveal your topmost spell and draw it. Bearer takes damage equal to that card's cost.”
    PnakoticManuscript {
        artifact_activations: named => ArtifactActivationSpec::DrawAndTakeDamage;
    },
    /// Bearer has Lethal.
    PoisonousDagger {
        layers => BearerLethal;
    },
    /// At the start of your turn, Purge Juggernaut taps and moves to an adjacent location. Kill all other minions there.
    PurgeJuggernaut {
        turn_event.clauses(&["StartOfTurn/0"]) => TurnEvent::StartMoveKillOtherMinions {
            tap: true,
            diagonal: false,
        };
    },
    /// Artifacts can't be carried here.
    ///
    /// At the end of each turn, pull each artifact one step towards this site, along with its bearer.
    RedRockOfRavannis {
        intrinsic [BlocksCarryingHere];
        artifact_pull.clauses(&["EndOfTurn/0"]) => ArtifactPull::StepTowardSource {
            include_bearer: true,
            same_region: true,
        };
    },
    /// Bearer strikes first and has "Tap → Throw Rhongomyniad as a piercing projectile. Deal 3 damage to each hit unit."
    Rhongomyniad {
        artifact_activations: named => ArtifactActivationSpec::PiercingThrow { damage: 3, strike_first: true };
    },
    /// Bearer has "Whenever this unit casts a spell, they may deal 1 damage to target nearby unit to have you gain 1 life."
    RingOfMorrigan {
        cast_reaction.clauses(&["SpellCast/0"]) => CastReaction::BearerMayDamageNearby { damage: 1, heal: 1 };
    },
    /// Units here have “Tap → Give Rolling Boulder a push. It rolls as far as possible and deals 4 damage to each other unit along its path.”
    RollingBoulder {
        relic_event.clauses(&["Activated/0"]) => RelicEvent::TapHereToRoll { damage: 4 };
    },
    /// Provides (F) and ① to its controller.
    RubyCore {
        intrinsic [Provides(&[Fire])];
        mana => Income::Controller(1);
    },
    /// Genesis → Return each Airborne minion here to its owner’s hand.
    ///
    ///  Airborne minions can't enter this location.
    Scarecrow {
        unit_genesis: paragraph => UnitGenesisSpec::BounceMinionsHere {
            filter: UnitFilterSpec::Airborne,
        };
        permanent_static: paragraph.trimmed() => PermanentStaticRuleSpec::BlockEntry {
            filter: EntryBlockFilterSpec::Airborne,
        };
    },
    /// Whenever bearer attacks and kills an enemy, it untaps.
    ScreamingSkull {
        attack_kill => AttackKill::UntapBearer { enemy_only: true };
    },
    /// Bearer has +1 power and is an Air Spellcaster.
    SensuOfTheFang {
        layers => Caster(Air, 1);
    },
    /// At the end of each turn, Sentinel Trap deals 4 damage to each unit at the adjacent location it's facing, then rotates 90 degrees clockwise.
    SentinelTrap {
        sentinel_trap => 4;
    },
    /// Bearer has Movement +7.
    SevenLeagueBoots {
        intrinsic [BearerMovement(7)];
    },
    /// Genesis → Teleport all Dragons here.
    ///
    /// This site provides an additional (1) and (E)(F)(W)(A).
    ShrineOfTheDragonlord {
        intrinsic [Provides(&[Air, Earth, Fire, Water])];
        unit_genesis: paragraph => UnitGenesisSpec::TeleportAllDragonsHere;
        mana => Income::Controller(1);
    },
    /// Tap bearer and another ally here → Deal 3 damage to target unit up to two steps away.
    SiegeBallista {
        artifact_activations: named => ArtifactActivationSpec::Weapon(Weapon {
            cost: WeaponCost::TapBearerAndAlly,
            target: WeaponTarget::UnitWithinTwoSteps,
            damage: 3,
        });
    },
    /// Bearer has "Tap, Sacrifice Silver Bullet -> This unit may cast an Exceptional spell from your collection."
    SilverBullet {
        artifact_activations: named => ArtifactActivationSpec::Collection { exceptional: true };
    },
    /// Bearer has “Tap → Throw Spear of Destiny at any minion anywhere. It teleports to that minion’s location and kills it.”
    SpearOfDestiny {
        artifact_activations: named => ArtifactActivationSpec::TeleportAndKill;
    },
    /// If cast, conjure this under an allied water site of an opponent's choice.
    ///
    /// When Sunken Treasure is carried to the surface, its controller sacrifices it and draws two cards.
    SunkenTreasure {
        permanent_rule => OpponentBuries {
            water: true,
            draw: 2,
        };
    },
    /// Bearer has +2 power.
    SwordAndShield {
        layers => Bearer(Fixed(2));
    },
    /// May be cast to any minion.
    ///
    /// Bearer is silenced, can't be modified otherwise, and can't drop Tabula Rasa.
    TabulaRasa {
        intrinsic [CantDrop];
        equipment_permission.clauses(&["Cast/0"]) => EquipmentPermission::CastOnAnyUnit {
            include_avatar: false,
        };
        layers: paragraph => SilenceAndLockBearer;
    },
    /// Whenever anyone plays a card with cost equal to the number of level counters on The Immortal Throne, they draw a card and add a level counter.
    ///
    /// At level 8 or more, an Avatar here alone wins the game.
    TheImmortalThrone {
        equipment_rule => LevelOnMatchingCost { draw: 1, win_at: 8 };
    },
    /// Once on your turn, bearer may cast a magic from your collection that targets an enemy Spellcaster, or their location or site.
    TheMalleusMaleficarum {
        document_cast => DocumentCast::OnceCastCollectionMagicAtEnemyCaster {
            location: true,
            site: true,
        };
    },
    /// Genesis → Banish a dead minion.
    ///
    /// Minion bearer has the banished minion's printed types and abilities.
    ThePallidBust {
        borrowing => BanishDeadMinion { grant_types: true };
    },
    /// Whenever the bearer strikes an Avatar, stretch them so that they also occupy another adjacent location. Then they lose 1 life for each location they occupy.
    TheRack {
        relic_event.clauses(&["Strike/0", "Strike/1"]) => RelicEvent::StretchStruckAvatar {
            life_per_location: 1,
        };
    },
    /// Must be cast to your back row.
    ///
    /// Whenever you summon King Arthur, or a Knight, Sir, or Dame to The Round Table, draw a card.
    TheRoundTable {
        equipment_rule => BackRowCourt { draw: 1 };
    },
    /// Whenever a nearby Avatar casts a spell, they lose life equal to the number of spells they've cast this turn.
    ThumbScrews {
        cast_reaction.clauses(&["CastReaction/0"]) => CastReaction::NearbyAvatarLoss { per_spell: 1 };
    },
    /// During your opponent's turn, this is a 5 power Angel Automaton with Airborne.
    TombstoneWardens {
        artifact => ArtifactAbilitySpec::AnimateOnOpponentTurn;
    },
    /// Sacrifice → Bearer may cast an Ordinary spell from your collection.
    Toolbox {
        artifact_activations: named => ArtifactActivationSpec::Collection { exceptional: false };
    },
    /// Ordinary bearer has "Nearby Ordinary allies have +1 power."
    TorchAndPitchfork {
        layers => Static(NearbyOrdinaryAlliesOfOrdinaryBearer);
    },
    /// Earth and Fire Spellcaster
    ///
    /// At the end of your turn, this Omphalos draws a spell, which only it can cast. Minions it casts must be summoned here.
    TorridOmphalos {
        keywords [ElementalSpellcaster(&[Earth, Fire])];
        omphalos_elements => OmphalosElements([OmphalosElement::Earth, OmphalosElement::Fire]);
    },
    /// Bearer has +1 power. After each turn, return this to its owner’s hand.
    TorshammarTrinket {
        end_turn_policy: turn.occurrence("EndOfTurn/0") => EndTurnPolicySpec::ReturnToOwnerHand;
    },
    /// Bearer has Ranged and can see stealthed enemies.
    TruesightCrossbow {
        intrinsic [BearerTruesight];
        equipment_ranged_range => 1;
    },
    /// At the end of your turn, you may burrow and/or unburrow any combination of artifacts and minions at this site.
    UndertakerEngine {
        permanent_rule => ToggleBurialHere;
    },
    /// Sacrifice → Draw a spell. This turn, bearer gains Spellcaster and their spells require no threshold.
    WiccanTools {
        artifact_activations: named => ArtifactActivationSpec::GrantSpellcaster;
    },
    /// Non-fire Spellcaster
    WickerManikin {
        artifact => ArtifactAbilitySpec::NonFireSpellcaster;
    },
    /// Bearer has Airborne and Movement +1, if it's a minion.
    WingsOfInvention {
        intrinsic [BearerMovement(1)];
        layers => FlyingMinion(1);
    },
    /// Before setup, mark a square on this Map in the East or West.
    ///
    /// Banish at the spot marked X → Conjure five Treasure tokens here.
    TreasureMap {
        marked_reward.clauses(&["Activated/0"]) => MarkedReward::BanishAtMarkForTreasure {
            count: 5,
            exclude_center: true,
        };
    },
    /// At the start of your turn, bearer may sacrifice this and another artifact they carry to draw a spell.
    Treasure {
        start_turn_policy: turn => StartTurnPolicySpec::MaySacrificeSelfAndOtherArtifactDraw { count: 1 };
    },
}
