use super::*;

printings! { Site;
    /// Genesis → Break nearby Wards.
    AccursedDesert {
        genesis_simple: pattern => SimpleGenesis::BreakWards;
    },
    /// Genesis → Break nearby Wards.
    AccursedTower = shared(AccursedDesert),
    ActiveVolcano = vanilla,
    /// Genesis → Provides (A)(E)(F) this turn.
    AlgaeBloom {
        temporary_affinity: instruction => [1, 1, 1, 0];
    },
    /// Once per game, if you would die, you may sacrifice a minion atop this Altar instead.
    AltarOfMalachai {
        permanent_rule => SacrificeAtSiteInsteadOfDeathOnce;
    },
    /// (1) → Gain (A), (E), (F), or (W) this turn.
    AnnualFair {
        site_activation => AddTemporaryAffinity.activated().mana(1);
    },
    Aqueduct = vanilla,
    /// Genesis → Deal 1 damage to each minion atop target nearby site.
    AridDesert {
        genesis_simple: pattern => SimpleGenesis::Scorch;
    },
    /// Units can move between this site and any void as if they were adjacent.
    AstralAlcazar {
        site_trigger => ConnectVoidAdjacency;
    },
    /// Genesis → Provides (A)(F)(W) this turn.
    AutumnBloom {
        temporary_affinity: instruction => [1, 0, 1, 1];
    },
    /// Genesis → Look at your next spell. You may put it on the bottom of your spellbook.
    AutumnRiver {
        seasonal_river_clause: text => ();
    },
    /// Provides mana and threshold for everyone.
    Avalon {
        income: pattern => SiteIncome::Shared;
    },
    /// Once on your turn, this may swap positions with an empty site in your back row.
    BabaYagasHut {
        site_activation => SwapWithUnoccupiedBackRowSite.activated().once_per_turn();
    },
    /// Genesis → Until your next turn, minions are disabled while atop nearby sites.
    BabblingBrook {
        site_modifier_genesis => MarkNearbyUntilNextTurn {
            effect: NearbySiteEffectSpec::DisableMinionsAtop,
        };
    },
    /// Genesis → Conjure a broken Weapon or Armor here.
    Battlefield {
        permanent_rule => ConjureBrokenArms;
    },
    /// Genesis → Gain (1) for each nearby site with an enemy atop it.
    Beacon {
        site_modifier_genesis => GainManaPerNearbyEnemySite { amount: 1 };
    },
    /// Can't be moved, destroyed, or modified.
    Bedrock {
        rule_permissions: named => NamedPermission::ImmutableSite;
    },
    /// Ward
    BlessedVillage {
        keywords [Ward];
    },
    /// Ward
    BlessedWell {
        keywords [Ward];
    },
    /// Genesis → Until your next turn, units are Immobile while atop target nearby site.
    Bog {
        site_modifier_genesis => GrantAtopNearbyTargetUntilNextTurn {
            keyword: Keyword::Immobile,
        };
    },
    /// Genesis → Each player may summon a minion from their cemetery here.
    Boneyard {
        resurrection => Resurrection::EachMaySummonHere {
            nonactive_first: true,
        };
    },
    /// Genesis → You may destroy all Weapons and Armor nearby.
    Bonfire {
        site_trigger_genesis => MayDestroyNearbyEquipment;
    },
    /// Whenever a non-Airborne minion enters this site, kill it.
    BottomlessPit {
        site_contact => SiteContact::KillEnteringMinion {
            spare_airborne: true,
        };
    },
    /// Whenever another site is played to an adjacent square, summon a Skeleton token there.
    BoulevardOfBones {
        site_board => SummonSkeletonOnAdjacentSitePlayed;
    },
    /// Mortals in the realm become Beasts and are silenced.
    BowerOfBliss {
        terrain_rule => SilenceMortalsAsBeasts;
    },
    /// Whenever an enemy unit enters or leaves this site, it takes 1 damage.
    BriarPatch {
        site_contact => SiteContact::crossing_damage(EnemiesOnly, 1);
    },
    /// Genesis → Untap nearby Faeries. Tap nearby Mortals. Give nearby Beasts Stealth.
    Brocéliande {
        genesis: hook.at(Genesis) => &[
            UntapUnit(Faeries),
            TapUnit(Mortals),
            GrantKeyword(GrantedKeyword::Stealth, Permanent, Beasts),
        ];
    },
    /// Players must pay (2) to access a collection or cemetery.
    BureauOfOccultControl {
        collection_access => Tax { mana: 2 };
    },
    /// Only provides mana and threshold while in your back row.
    CaerleonUponUsk {
        income: pattern => SiteIncome::BackRow;
    },
    /// Unique minions cost (1) less to cast to nearby sites.
    Camelot {
        destination_price => DestinationPrice::discount(PriceRarity::Unique, Nearby, 1);
    },
    /// (A) — Provides (2) instead but is destroyed when damaged.
    CityOfGlass {
        site_modifier => ThresholdBonusMana { element: SiteElem::Air, bonus: 1, drawback: SiteDrawbackSpec::DestroyWhenDamaged };
    },
    /// (W) — Provides (2) instead but also provides (1) for your opponent.
    CityOfPlenty {
        income: pattern => SiteIncome::SharedWithWater;
    },
    /// (E) — Provides (2) instead but enemies can redirect damage dealt to this site to any unit.
    CityOfSouls {
        site_modifier => ThresholdBonusMana { element: SiteElem::Earth, bonus: 1, drawback: SiteDrawbackSpec::RedirectDamageToUnit };
    },
    /// (F) — Provides (2) instead but your opponent can cast minions to this site Stealthed.
    CityOfTraitors {
        site_modifier => ThresholdBonusMana { element: SiteElem::Fire, bonus: 1, drawback: SiteDrawbackSpec::OpponentMayCastStealthedHere };
    },
    /// (A)(A)(A) — Once on your turn, this site may fly to a nearby void.
    CloudCity {
        site_flight => SiteFlight::to_vacancy(3, Nearby).once_per_turn();
    },
    /// Genesis → You may pay (1) to summon a Foot Soldier token here.
    CommonVillage {
        paid_token: instruction => PaidToken::FootSoldier;
    },
    /// Evil has no power here.
    ConsecratedGround {
        site_static => EvilNoPowerHere;
    },
    /// You may play this site to any corner.
    Cornerstone {
        site_placements => Corner;
    },
    /// Genesis → You may pay (1) to summon a Frog token here.
    CroakingSwamp {
        paid_token: instruction => PaidToken::Frog;
    },
    /// Genesis → Look at your next four sites. Put three on the bottom of your atlas.
    Crossroads {
        deck_look => KeepTopSite;
    },
    /// Whenever another site is played nearby, its controller loses 2 life.
    CursedLand {
        site_board => DamageOnNearbySitePlayed;
    },
    /// The first minion that enters here gains Stealth.
    DarkAlley {
        site_modifier => FirstEntryStealth;
    },
    /// Genesis → If this is the only Dark Tower you control, gain ① this turn.
    DarkTower {
        site_modifier_genesis => GainManaIfUniqueControlled { amount: 1 };
    },
    /// Genesis → The next time an ally strikes an Avatar this turn, drag both here if able.
    DarkestDungeon {
        change_control => ChangeControl::NextAvatarStrikePullBothHere { allied_only: true };
    },
    DeepSea = vanilla,
    /// Sites occupied by Evil have "At the end of your turn, you lose 1 life."
    DefilerSpire {
        printed => PrintedRule::EvilOccupancyLifeLoss;
    },
    /// Genesis → This turn, the next Evil cast to this site costs (1) less, ignoring threshold.
    DenOfEvil {
        next_cast: instruction => SiteFilter::Evil;
    },
    /// Evil units here have +1 power.
    DesecratedGround {
        layers => Static(EvilHere);
    },
    /// Genesis → Provides (A)(E)(W) this turn.
    DesertBloom {
        temporary_affinity: instruction => [1, 1, 0, 1];
    },
    /// This site and minions here can't be attacked.
    DomeOfOsiros {
        site_aura_static => PreventSiteAndMinionAttacks;
    },
    /// Anyone may cast minions here and they may do so for ① less.
    DonnybrookInn {
        site_static => CastMinionDiscountOne;
    },
    /// (W)(W)(W) – Genesis → You may submerge an artifact from your hand here.
    DozmaryPool {
        on_genesis => steps!({
            let relic = may_choose_from_hand(SubmersibleArtifact(3));
            relic.submerge_here();
        });
    },
    /// Dragons cast to this site require no threshold and cost (1) less.
    DragonlordsLair {
        destination_price => DestinationPrice::Dragon {
            less: 1,
            waive_threshold: true,
        };
    },
    /// The first attack out of this site each turn can't be defended.
    DreadThicket {
        site_trigger => FirstAttackUndefendable;
    },
    /// Anyone may conjure Weapons and Armor here, and for ① less.
    DwarvenForge {
        permanent_rule => OpenArmsMarket { discount: 1 };
    },
    /// Must always be adjacent to the void.
    EdgeOfTheWorld {
        site_placements => VoidAdjacent;
    },
    /// Sacrifice a minion here → Cast a Shoggoth submerged here from your collection.
    ElderRuins {
        collection_access => SacrificeHereCast { minion: OutputCard::Shoggoth, submerged: true };
    },
    /// Minions can't enter this span of land from the void.
    EndlessFence {
        site_trigger => BlockVoidEntryOnLandSpan;
    },
    /// You can play an Exceptional site from your collection here, banishing this site.
    ErsatzPlatz {
        site_stack => SiteStack::BanishForCollectionSite {
            rarity: PriceRarity::Exceptional,
        };
    },
    /// Tap an allied Faerie here → Shoot a projectile. It deals 1 damage.
    FaeCity {
        site_trigger => ActivateTapFaerieShoot { damage: 1 };
    },
    FertileEarth = vanilla,
    /// (F)(F)(F) – Genesis → Each player chooses one of their minions. Kill the rest.
    FieldsOfCamlann {
        site_trigger_genesis => KeepOneMinionEach { fire_threshold: 3 };
    },
    /// The site directly in front is silenced.
    FieldsOfPhyxis {
        site_board => SilenceFrontSite;
    },
    /// Once on your turn, you may flood an adjacent site this turn.
    Floodplain {
        site_board => FloodAdjacentOncePerTurn;
    },
    /// Genesis → You may pay (1) to conjure a Lance token here.
    Forge {
        paid_token: instruction => PaidToken::Lance;
    },
    /// Genesis → Search your top five spells for a minion to discard. Bottom the rest.
    ForgottenTomb {
        site_trigger_genesis => SearchTopDiscardMinion { look_count: 5 };
    },
    /// (E)(E) — Genesis → You may cast a Penitent Knight from your collection to this site.
    ForlornKeep {
        collection_genesis: instruction => &[book::PenitentKnight::NAME];
    },
    /// (A)(A) — Genesis → You may cast a Ghoul from your collection to this site.
    ForsakenCrypt {
        collection_genesis: instruction => &[book::Ghoul::NAME];
    },
    /// Once per turn, may attack or defend against enemy units here.
    FreeCity {
        site_engagement => SiteEngagement::FightHere {
            attack: true,
            defend: true,
            once: true,
        };
    },
    /// Genesis → Banish up to three cards from one cemetery.
    FuneralPyre {
        site_trigger_genesis => BanishFromOneCemetery { max_count: 3 };
    },
    /// Players can't draw more than one spell each turn.
    GardenOfEden {
        terrain_rule => SpellDrawLimit(1);
    },
    /// Genesis → Gain (1) this turn.
    GhostTown {
        site_modifier_genesis => GainMana { amount: 1 };
    },
    /// (W)(W)(W)(W) → Transform a minion here into a Horrible Hybrids from your collection.
    GilmanHouse {
        zone_plan => CollectionForm { form: OutputCard::HorribleHybrids, water: 4 };
    },
    /// Only provides mana and threshold while in your back row.
    GlastonburyTor = shared(CaerleonUponUsk),
    /// Units with 3 or more power can’t enter this site.
    GnomeHollows {
        terrain_policy => TerrainPolicy::ForbidEntry { min_power: 3 };
    },
    /// Genesis → If this is the only Gothic Tower you control, gain ① this turn.
    GothicTower {
        site_modifier_genesis => GainManaIfUniqueControlled { amount: 1 };
    },
    /// Enemy units can’t move through this site’s top border on the ground.
    GreatWall {
        site_trigger => BlockEnemyTopBorderGround;
    },
    /// Ordinary minions cost (1) less to cast to this site.
    Hamlet {
        destination_price => DestinationPrice::discount(PriceRarity::Ordinary, Adjacent, 1);
    },
    /// Ordinary minions cost an additional (1) to summon.
    MockCourt {
        summon_modifier => SummonModifier::Surcharge {
            rarity: PriceRarity::Ordinary,
            mana: 1,
        };
    },
    /// Genesis → Other Courts are disabled until your next turn.
    OverflowingCourt {
        court_rule => DisableCourtsUntilNextStart {
            exclude_source: true,
        };
    },
    /// Elite spells cost an additional (1) to cast, and Uniques (2).
    CourtOfEquity {
        court_rule => SurchargeByRarity {
            elite: 1,
            unique: 2,
        };
    },
    /// Players lose 1 life whenever they cast an Elite spell, and 2 for Uniques.
    MobbedCourt {
        cast_reaction => CastReaction::CasterLoses {
            elite: 1,
            unique: 2,
        };
    },
    /// If an opponent would search a deck, they search the top three cards instead.
    Haystack {
        search => LimitOpponentSearchTop { count: 3 };
    },
    /// You may play this to replace any player's Elite or Unique site, under their control.
    HeirloomLost {
        site_placements => ReplaceEliteOrUnique;
    },
    /// Evil minions nearby or being summoned nearby have Burrowing.
    Hellmouth {
        site_modifier => NearbyEvilBurrowing;
    },
    /// Genesis → You may pay (1) to tap and Ward a nearby allied minion.
    HillsideChapel {
        site_trigger_genesis => MayPayTapWardNearbyAlly { mana_cost: 1 };
    },
    /// Genesis → Each nearby Avatar heals 3 life.
    HolyGround {
        site_genesis => HealNearbyAvatars3;
    },
    /// (F)(F)(F)(F)(F)(F) — May transform into a Demon. Place Rubble underneath.
    HornsOfBehemoth = from_text,
    /// Genesis → You may pay ① to summon a Foot Soldier token here.
    HumbleVillage {
        paid_token: instruction => PaidToken::FootSoldier;
    },
    /// Genesis → Enemies lose Stealth.
    HuntersLodge {
        genesis: hook.at(Genesis) => &[RemoveStealth(AllEnemyUnits)];
    },
    /// Minions occupying nearby sites can't submerge or surface.
    Iceberg {
        site_modifier => BlockNearbySubmergeToggle;
    },
    /// Projectiles can't enter this site from the outside.
    ImpenetrableCopse {
        site_trigger => BlockIncomingProjectiles;
    },
    /// Genesis → Target opponent, then you, may play a site adjacent to this one.
    ImperialRoad {
        on_genesis => steps!({
            may_play_adjacent([Opponent, Controller]);
        });
    },
    /// Adjacent artifacts are Automatons with 2 power and their own bearer abilities.
    InfusionFactory {
        animation_rule => AnimateAdjacentArtifacts { power: 2 };
    },
    /// Once on your turn, you may lure an adjacent minion to step here.
    InnsmouthDock {
        site_trigger => Here.lure_adjacent(Minion).once_on_your_turn();
    },
    /// (W)(W)(W)(W)(W)(W)(W)(W) — May transform into a Monster. Place flooded Rubble underneath.
    IslandLeviathan = from_text,
    /// Only provides mana and threshold while in your back row.
    JoyousGarde = shared(CaerleonUponUsk),
    /// Genesis → Look at your bottom three spells. Put one on top of your spellbook.
    KelpCavern {
        deck_look => RaiseBottomSpell;
    },
    /// (E)(E)(E) — All minions have Burrowing.
    KingdomOfAgartha {
        digging_grant => DiggingGrant::AllMinions { earth: 3 };
    },
    /// (F)(F)(F)(F) — If a card would be placed in a cemetery, banish it instead.
    KorCrematory {
        site_trigger => BanishCemeteryReplacement { fire_threshold: 4 };
    },
    /// Genesis → Until your next turn, sites are silenced while nearby.
    Leadworks {
        site_modifier_genesis => MarkNearbyUntilNextTurn {
            effect: NearbySiteEffectSpec::SilenceSites,
        };
    },
    /// Genesis → Draw a spell for each other adjacent Leyline Henge.
    LeylineHenge {
        genesis_counted_draw => Draw::SpellPerAdjacentSiteCopy;
    },
    Lighthouse = vanilla,
    /// Genesis → If this is the only Lone Tower you control, gain ① this turn.
    LoneTower {
        site_modifier_genesis => GainManaIfUniqueControlled { amount: 1 };
    },
    /// Genesis → Look at each opponent's hand.
    Lookout {
        site_trigger_genesis => RevealOpponentsHand;
    },
    /// At the start of your turn, you may pull in each minion in this body of water one step.
    Maelström {
        site_event => SiteEvent::pull_water_body_one_step().minions_only();
    },
    /// Elite minions cost (1) less to cast to this site.
    MajorCity {
        destination_price => DestinationPrice::discount(PriceRarity::Elite, Adjacent, 1);
    },
    /// (A)(A)(A) – Genesis → This turn, gains Spellcaster and its next magic costs (3) less.
    MerlinsTower {
        site_caster_grant => SiteCasterGrant::ThisTurn {
            air: 3,
            next_magic_discount: 3,
        };
    },
    /// When played, you may return a site in play you own to your hand to play this site in its place.
    Mirage {
        site_placements => ReturnOwned;
    },
    /// This site enters the realm as a copy of another nearby site.
    MirrorRealm {
        site_placements => CopyNearby;
    },
    /// Flooded. Treat your opponent's cemetery as yours, and vice versa.
    MismanagedMortuary {
        site_trigger => SwapCemeteries;
    },
    /// (F)(F) — Genesis → You may cast a Hellhounds from your collection to this site.
    MoltenMaar {
        collection_genesis: instruction => &[book::Hellhounds::NAME];
    },
    /// (E)(E)(E)(E) — When your Avatar arrives at Death's Door, they flee here and gain Ward.
    MountUssarSanctuary {
        site_trigger => DeathsDoorFleeHereWithWard { earth_threshold: 4 };
    },
    /// Minions can't enter this site on the ground if there's already a minion atop.
    MountainPass {
        site_trigger => BlockGroundEntryIfOccupied;
    },
    MountainPeaks = vanilla,
    /// At the start of your turn, surface or unburrow each minion occupying target site nearby.
    Mudflow {
        site_trigger => StartOfTurnRevealNearbyMinions;
    },
    /// Genesis → Slide all units at land sites in this column one step left or right.
    Mudslide {
        site_trigger_genesis => SlideColumnLandUnits;
    },
    /// Provides an additional (1) for each Unique minion in an opponent's cemetery.
    MyrrhsTrophyRoom {
        income: pattern => SiteIncome::UniqueEnemyDead;
    },
    /// Players can't summon minions to this site or to the one directly in front of it.
    NoMansLand {
        terrain_policy => TerrainPolicy::BlockSummons {
            here: true,
            front: true,
        };
    },
    Oasis = vanilla,
    /// Genesis → Look at your next three spells. Put them back in any order.
    Observatory {
        deck_look => OrderTopSpells;
    },
    /// When a minion enters here, kill it, then return this site to hand, leaving Rubble behind.
    OldMortimersDen {
        site_modifier => KillEntryAndBounceAsRubble;
    },
    /// Genesis → You may pay (1) to summon a Skeleton token here.
    OpenGrave {
        paid_token: instruction => PaidToken::Skeleton;
    },
    /// Genesis → You may pay (1) to summon a Skeleton token here.
    OpenMausoleum {
        paid_token: instruction => PaidToken::Skeleton;
    },
    /// Genesis → You're on Death's Door until your next turn. Summon a dead minion here.
    OrpheusCrossing {
        site_modifier_genesis => EnterDeathsDoorAndSummonDead;
    },
    /// Minions atop nearby sites lose Charge.
    PebbledPaths {
        layers => Charge(SuppressOnNearbySites);
    },
    /// (W)(W) — Genesis → You may cast a Horrible Hybrids from your collection to this site.
    PeculiarPort {
        collection_genesis: instruction => &[book::HorribleHybrids::NAME];
    },
    /// Units can’t traverse this site’s top border on the ground.
    PerilousBridge {
        terrain_policy => TerrainPolicy::BlockGroundBorder { top: true };
    },
    /// Ward. When a minion leaves here, transfer this site's Ward to it.
    PilgrimsShrine {
        keywords [Ward];
        site_trigger => Departure(departure::Departure::TransferWard);
    },
    /// Genesis → Banish all dead minions, and you heal 1 life for each.
    PillarOfZeiros {
        site_genesis => BanishDeadMinionsHeal;
    },
    /// Genesis → If there are three or more dead minions, banish all cemeteries.
    PlaguePits {
        site_genesis => BanishCemeteriesIfThreeDeadMinions;
    },
    /// Minions here can traverse the void, gaining Voidwalk until leaving it.
    PlanarGate {
        terrain_rule => GrantVoidTraversal;
    },
    /// Genesis → Enemy Avatars lose 1 life for each nearby site they control.
    PoisonedWell {
        site_arrival => SiteArrival::EnemyLifePerNearbySite { loss: 1 };
    },
    /// Genesis → This turn, the next Beast cast to this site costs (1) less, ignoring threshold.
    Pond {
        next_cast: instruction => SiteFilter::Beast;
    },
    /// Enters the realm under an opponent's control.
    PosternGate {
        terrain_policy => TerrainPolicy::EnterUnderOpponent;
    },
    /// Genesis → If you control fewer sites than any opponent, draw three sites.
    PrimordialSpring {
        genesis_counted_draw => Draw::SitesWhenBehind(3);
    },
    /// Provides no mana or threshold unless completely empty.
    PristineParadise {
        site_modifier => ManaOnlyWhenEmpty;
    },
    /// Whenever an Evil minion dies nearby, its controller loses 1 life.
    Purgatory {
        mortality => Mortality::OnNearbyEvilDeath { life: 1 };
    },
    /// Genesis → Until your next turn, units are Immobile while they occupy nearby sites.
    Quagmire {
        site_modifier_genesis => MarkNearbyUntilNextTurn {
            effect: NearbySiteEffectSpec::ImmobileUnits,
        };
    },
    /// Genesis → Deal 1 damage to each minion atop target nearby site.
    RedDesert = shared(AridDesert),
    /// Genesis → Deal 1 damage to each minion atop target nearby site.
    RemoteDesert = shared(AridDesert),
    /// You may pull apart a partial row or column to make a void in which to play this.
    RiftValley {
        site_placements => OpenRift;
    },
    /// Once on your turn, you may push a minion on connected Rivers one step.
    RiverRapids {
        site_trigger => ForceStep(SiteStep::OnConnectedRivers);
    },
    /// All healing is halved, rounded down.
    RiverOfBlood {
        site_static => HalveHealing;
    },
    /// Fire Spellcaster
    RiverOfFlame {
        keywords [ElementalSpellcaster(&[Fire])];
        rule_permissions: named => NamedPermission::FireSpellcasterSite;
    },
    /// Genesis → Target nearby Evil gains or loses 1 power this turn.
    RoadToPerdition {
        site_trigger_genesis => ModifyNearbyEvilPowerThisTurn;
    },
    /// When the Roots of Yggdrasil are destroyed, destroy everything.
    RootsOfYggdrasil {
        site_modifier => DestroyAllOnDeath;
    },
    /// Provides no mana.
    Rubble {
        site_modifier => NoPrintedMana;
    },
    Ruins = vanilla,
    /// Genesis → You may pay ① to summon a Foot Soldier token here.
    RusticVillage {
        paid_token: instruction => PaidToken::FootSoldier;
    },
    /// Deathrite abilities here are also Genesis abilities.
    Saintweald {
        borrowing => RepeatDeathrite { surface_only: false };
    },
    /// Minions below nearby sites die.
    SeaOfAsh {
        site_static => KillBelowNearby;
    },
    /// Burrowed allies can move as if this were adjacent to your other sites.
    SecretTunnel {
        site_trigger => ConnectBurrowedAlliedSites;
    },
    /// Genesis → Discard your top two spells.
    ShallowGrave {
        mill.scenario(
            "site_affinity::shallow_grave_transfers_spells_in_top_order_without_a_draw"
        ) => 2;
    },
    /// Genesis → Reactivate the Genesis abilities of your nearby Deserts.
    ShiftingSands {
        reactivate_desert_genesis_text: text => ();
    },
    /// Whenever you summon a minion here, kill target nearby enemy Beast with 2 or less power.
    ShrikeOrchard {
        site_trigger => OnSummonKillNearbyEnemyBeast { max_power: 2 };
    },
    /// Genesis → Until your next turn, minions are silenced while atop nearby sites.
    SilentHills {
        site_modifier_genesis => MarkNearbyUntilNextTurn {
            effect: NearbySiteEffectSpec::SilenceMinionsAtop,
        };
    },
    /// Genesis → You may pay ① to summon a Foot Soldier token here.
    SimpleVillage {
        paid_token: instruction => PaidToken::FootSoldier;
    },
    /// Mortals here may transform into Evil from hand by paying the difference in cost.
    SinisterPond {
        zone_plan => MortalToEvilFromHand;
    },
    /// Sacrifice Sinkhole → Destroy a nearby site.
    Sinkhole {
        site_sacrifice => SiteSacrifice::destroy_site(Nearby);
    },
    /// Other nearby sites lose their abilities.
    SmokestacksOfGnaak {
        site_board => SilenceNearbyOtherSites;
    },
    /// Whenever Undead enter this site, push another Undead here away one step.
    SoldOutCemetery {
        site_trigger => OnUndeadEntryPushAnotherOneStep;
    },
    /// Genesis → Banish two identical spells from cemeteries to draw a spell.
    SphinxSarcophagus {
        site_trigger_genesis => BanishIdenticalPairToDraw;
    },
    Spire = vanilla,
    /// Genesis → You can cast minions with 2 or less power to any site this turn.
    SporeSpouts {
        site_modifier_genesis => AllowLowPowerCastAnySiteThisTurn { max_power: 2 };
    },
    /// Genesis → Look at your next spell. You may put it on the bottom of your spellbook.
    SpringRiver = shared(AutumnRiver),
    /// Minions here are Spellcasters.
    StandingStones {
        site_aura_static => GrantSpellcasterHere;
    },
    Steppe = vanilla,
    /// Genesis → Deal 1 damage to each minion at target site in this body of water.
    StingingKelp {
        site_trigger_genesis => DamageMinionsAtWaterBodySite;
    },
    Stream = vanilla,
    /// Genesis → Look at your next spell. You may put it on the bottom of your spellbook.
    SummerRiver = shared(AutumnRiver),
    /// (W)(W)(W) — Genesis → Summon three submerged Frog tokens here.
    TadpolePool {
        site_modifier_genesis => SummonFrogsHere {
            count: 3,
            water_threshold: 3,
            submerged: true,
        };
    },
    /// Once on each player's turn, they may sacrifice a minion here to gain (2).
    TempleOfMoloch {
        site_activation => SacrificeMinionHereForMana { mana: 2 }.any_player().once_per_turn();
    },
    /// When the Tower of Babel is built, draw a spell, then you may cast a spell for free.
    TheApexOfBabel {
        site_stack => SiteStack::Crown {
            group: 1,
            draw: 1,
            may_cast_free: true,
        };
    },
    /// You may build The Tower of Babel by playing The Apex of Babel atop this.
    TheBaseOfBabel {
        site_stack => SiteStack::Foundation { group: 1 };
    },
    /// Provides no mana or threshold if not adjacent to the void.
    TheColourOutOfSpace {
        income: pattern => SiteIncome::AdjacentVoid;
    },
    /// Provides (A)(E)(F)(W) if you control a nearby Angel or Ward.
    TheEmpyrean {
        site_event => SiteEvent::NearbyAngelOrWardAffinity {
            air: 1,
            earth: 1,
            fire: 1,
            water: 1,
        };
    },
    /// Genesis abilities here are also Deathrite abilities.
    TheGeistwood {
        mortality => Mortality::GenesisAlsoDeathrite {
            include_depths: true,
        };
    },
    /// (A)(A)(A)(A) — Once on your turn, this may deal 3 damage to target enemy here to heal you 3.
    TheManorAtDaperyllHill {
        site_activation => DamageEnemyHereAndHeal { damage: 3, life: 3 }.activated().once_per_turn().air(4);
    },
    /// This site is also void.
    TheVoid {
        site_overlap => SiteOverlap::AdditionalVoid;
    },
    /// At the end of your turn, if minions atop this site total 5 or more power, submerge them.
    ThinIce {
        printed => PrintedRule::SubmergeAtTurnEnd;
    },
    /// Only provides mana and threshold while in your back row.
    Tintagel = shared(CaerleonUponUsk),
    /// Anyone may cast Knights, Sirs, or Dames to this site and may do so for no threshold.
    TournamentGrounds {
        site_static => CastKnightNoThreshold;
    },
    /// Exceptional minions cost (1) less to cast to this site.
    Town {
        destination_price => DestinationPrice::discount(PriceRarity::Exceptional, Adjacent, 1);
    },
    /// Genesis → You may trade an artifact in your hand with one of equal rarity from your collection
    TradeEncampment {
        on_genesis => steps!({
            let artifact = may_choose_from_hand(TradableArtifact);
            artifact.trade_for_equal_rarity();
        });
    },
    /// Genesis → You may give Stealth to a nearby allied minion.
    TreetopHideout {
        entry_choice => EntryChoice::StealthNearbyAlly {
            optional: true,
            other_only: false,
        };
    },
    /// The first time a lone enemy enters here each turn, strike it unless they discard a card.
    TrollBridge {
        site_trigger => FirstLoneEnemyDiscardOrStrike { damage: 3 };
    },
    /// Genesis → You may cast a Townsfolk from your collection to this site.
    TroubledTown {
        collection_genesis: instruction => &[book::ElthamTownsfolk::NAME, book::SeravaTownsfolk::NAME];
    },
    /// Genesis → Provides (E)(F)(W) this turn.
    TwilightBloom {
        temporary_affinity: instruction => [0, 1, 1, 1];
    },
    /// Genesis → Staying within this body of water, move target unit one step.
    Undertow {
        site_trigger_genesis => MoveUnitInWaterBody;
    },
    /// Airborne minions atop Updraft Ridge move freely away.
    UpdraftRidge {
        site_trigger => FreeAirborneDeparture;
    },
    Valley = vanilla,
    /// Genesis → Choose one: (A), (E), (F), (W). This site provides that permanently.
    ValleyOfDelight {
        site_arrival => SiteArrival::ChoosePermanentAffinity { elements: 0b1111 };
    },
    /// Ranged units atop this site have +1 range.
    VantageHills {
        surface_range_sites => true;
    },
    /// Beasts here can't be targeted by enemies.
    VarmintWarrens {
        terrain_rule => ShieldBeastsFromEnemyTargets;
    },
    /// Genesis → Deal 1 damage to each minion atop target nearby site.
    VastDesert = shared(AridDesert),
    /// The first time an Avatar stops here, they draw three cards and skip their next turn.
    VaultsOfZul {
        site_event => SiteEvent::FirstAvatarStopDrawAndSkip { draw: 3 };
    },
    /// (F)(F)(F) — Sacrifice Vesuvius → Each unit occupying nearby sites takes 3 damage.
    Vesuvius {
        site_activation => DestroyAndDamageNearby { damage: 3 }.activated().fire(3);
    },
    /// Opponent loses 1, 3, or 7 life respectively if they modify, move, or destroy a nearby allied site.
    VindictiveNation {
        site_board => PunishNearbyAllyChange;
    },
    Wasteland = vanilla,
    /// Enemy units atop nearby sites permanently lose Stealth.
    Watchtower {
        layers => Loss(EnemyStealthAtopNearbySites);
    },
    /// Whenever an enemy drowns nearby, summon a Skeleton token atop that site.
    WateryGrave {
        site_trigger => SummonSkeletonOnNearbyEnemyDrown;
    },
    /// Provides no mana, but if Arthur and Guinevere start your turn here, you win.
    WeddingHall {
        start_turn_policy: turn.occurrence("StartTrigger/0") => WinWithGuests;
        site_modifier => NoPrintedMana;
    },
    Windmill = vanilla,
    /// Genesis → Look at your next spell. You may put it on the bottom of your spellbook.
    WinterRiver = shared(AutumnRiver),
    /// Genesis → Draw a spell. Discard a spell when this site is first attacked successfully.
    WizardsDen {
        site_engagement => SiteEngagement::DiscardSpellOnSuccess { first_only: true };
    },
    /// (E)(E)(E) – Opponents can't affect cards in your cemetery.
    WormelowTump {
        site_trigger => ProtectCemetery { earth_threshold: 3 };
    },
    /// Once on your turn, you may fly a minion atop here onto a nearby site.
    WutheringHeights {
        site_trigger => ActivateFlyMinionNearby;
    },
    /// Genesis → Damage dealt to nearby units is increased by 1 this turn.
    SmolderingHollow {
        site_modifier_genesis => MarkNearbyDamageBonusThisTurn { bonus: 1 };
    },
    /// Your (E) and (F) are equal to the higher of the two.
    Scoria {
        site_static => EqualizeEarthFire;
    },
    /// Your (A) and (W) are equal to the higher of the two.
    Tundra {
        site_static => EqualizeAirWater;
    },
    /// Trap (1) → Deal 3 damage to a unit here.
    SpikeTrap {
        damage_traps => DamageTrap {
            mana: 1,
            fire: 0,
            group: HitGroup::UnitHere,
            amount: 3,
        };
    },
    /// Trap (2) → Shoot three 1-damage projectiles in different cardinal directions.
    VolcanicEruption {
        shot_trigger => DistinctDirections {
            mana: 2,
            shots: 3,
            damage: 1,
        };
    },
    /// Trap (1) → Destroy target adjacent disabled or immobile minion.
    IcicleDome {
        trap_rule => DestroyAdjacentMinion {
            mana: 1,
            disabled: true,
            immobile: true,
        };
    },
    /// Trap (1) → Fling a unit atop this site onto a nearby site.
    SpringstemMeadow {
        movement_trap => MovementTrap::fling_atop_unit(1, Nearby);
    },
    /// Trap (1) → Tap minions at one adjacent site. They don't untap the next time they would.
    DeepSnow {
        trap_rule => TapMinionsAtAdjacentSite {
            mana: 1,
            skip_untap: true,
        };
    },
    /// Trap (4) → Deal 3 damage to each unit at another target adjacent location.
    CombustingBusts {
        damage_traps => DamageTrap {
            mana: 4,
            fire: 0,
            group: HitGroup::OtherAdjacentLocation,
            amount: 3,
        };
    },
    /// Trap (1) → Deal 1 damage to each adjacent minion.
    SulfurVents {
        damage_traps => DamageTrap {
            mana: 1,
            fire: 0,
            group: HitGroup::AdjacentMinions,
            amount: 1,
        };
    },
    /// Trap (2) → Snow flows forward, carrying and disabling surface units until your next turn.
    Avalanche {
        movement_trap => MovementTrap::SweepSurface {
            mana: 2,
            forward: true,
        };
    },
    /// (F)(F)(F) — Trap (7) → All minions on the surface take 20 damage.
    Supervolcano {
        damage_traps => DamageTrap {
            mana: 7,
            fire: 3,
            group: HitGroup::SurfaceMinions,
            amount: 20,
        };
    },
    /// Genesis → You may reactivate an adjacent Trap for (1) less.
    TrappersRest {
        site_event => SiteEvent::ReactivateAdjacentTrap { discount: 1 };
    },
    /// Trap (6) → Roll a Rolling Boulder in your collection from here.
    Bouldermaw {
        trap_rule => RollBoulderFromCollection { mana: 6 };
    },
    /// Genesis → Cast an @ Beast from your collection here, disabled until your next turn.
    AncientThaw {
        collection_entry => CollectionEntry::CastAlphaBeastHere {
            disable_until_next_start: true,
        };
    },
    /// Genesis → Until your next turn, nearby allies are Protected from all but units.
    HummingHummocks {
        genesis_simple: pattern => SimpleGenesis::ProtectNearby;
    },
    /// Trap (2) → Swap this site with another adjacent site.
    Landslide {
        movement_trap => MovementTrap::exchange_sites(2, Adjacent);
    },
    /// Disable effects on minions here are permanent, but are removed if they leave.
    Permafrost {
        site_trigger => Departure(departure::Departure::ExpireDisables);
    },
}
