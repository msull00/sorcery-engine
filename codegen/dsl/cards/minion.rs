use super::*;

printings! { Minion;
    /// Submerge, Voidwalk
    ///
    /// Has +1 power for each void in their row.
    AajKegonGhostCrabs {
        keywords [Submerge, Voidwalk];
        layers: paragraph => Terrain(VoidInRow);
    },
    /// Once on your turn, may lure target adjacent enemy minion to take a step closer. When it arrives, it takes 2 damage and you heal 2.
    AbaddonSuccubus {
        unit_activated => LureAdjacentEnemy { damage: 2, heal: 2 }.once_per_turn();
    },
    /// Airborne
    ///
    /// When a unit kills Accursed Albatross, kill that unit's other allied minions it's nearby.
    AccursedAlbatross {
        keywords [Airborne];
        minion_rule => KillKillersOtherAllies { nearby: true };
    },
    /// Spellcaster
    ///
    /// Tap → Search your hand, cemetery, or spellbook for another Adept Illusionist and summon it nearby. Shuffle if needed.
    AdeptIllusionist {
        keywords [Spellcaster];
        resolutions: instruction(paragraph) => TapToFind(
            find(SameName, &[Hand, Cemetery, SpellbookOnRequest]).summon(WithinRegion)
        );
    },
    /// Airborne, Movement +1
    ///
    /// Whenever Adtonitum stops, she may deal 3 damage to another random unit there.
    Adtonitum {
        keywords [Airborne, Movement(1)];
        movement: paragraph => DamageOtherOnStop(3);
    },
    /// Voidwalk
    ///
    /// Moves by expanding from any part of itself. It occupies all locations it has ever occupied, and has +1 power for each one that is void.
    Aethermoeba {
        keywords [Voidwalk];
        body_shape => BodyShape::Expand {
            void_only: true,
            power_per_location: 1,
        };
    },
    /// At the end of your turn, Aino may take a step between the top and bottom edges of the realm to gain Stealth.
    Aino {
        end_movement => EndMovement::MayCrossTopBottom { gain_stealth: true };
    },
    /// Strikes first while attacking.
    AlbespinePikemen {
        combat => StrikeFirstWhileAttacking;
    },
    AmazonWarriors = vanilla,
    /// Airborne
    ///
    /// Tap → Deal 4 damage to each other unit at target location nearby.
    AncientDragon {
        keywords [Airborne];
        unit_rule_abilities: paragraph => UnitRuleAbilitySpec::tap_location_damage(TargetRangeSpec::Nearby, 4).exclude_self();
    },
    /// Has Airborne and +1 power while Warded.
    AngelAscendant {
        layers => Ward(AirborneAndPower(1));
    },
    /// Genesis → Kill target adjacent Unique or Elite minion.
    AngryMob {
        prompted_genesis => select(Adjacent, Target(Rare), Kill);
    },
    /// Submerge
    ///
    /// Anui Undine has +1 power for each site in her body of water.
    AnuiUndine {
        keywords [Submerge];
        layers: paragraph => Terrain(BodyOfWater);
    },
    /// Genesis → Search your top seven spells. You may summon an Angel from among them, then shuffle. The Angel is banished if the Apostles ever leave the realm.
    ApostlesOfThamariel {
        resolutions: instruction => Find(
            find(Angel, &[TopThenShuffle(7)])
                .summon(Anywhere)
                .banish_when_source_leaves()
        );
    },
    /// Spellcaster
    /// Genesis → Draw a spell.
    ApprenticeWizard {
        keywords [Spellcaster];
        from_text;
    },
    /// You may discard a random card rather than pay this spell's mana cost.
    AramosMercenaries {
        payments => RandomDiscardInsteadOfMana;
    },
    /// Airborne, Ward
    ///
    /// Genesis -> Choose another allied minion. They draw a spell, which only they can cast.
    ArchangelGabriel {
        keywords [Airborne, Ward];
        minion_trigger: paragraph => GenesisPrivateSpell;
    },
    /// Airborne, Ward
    ///
    /// Genesis → Michael takes a step, then strikes all enemies at his location.
    ArchangelMichael {
        keywords [Airborne, Ward];
        minion_trigger: paragraph => GenesisStepThenStrikeEnemies;
    },
    /// Airborne, Ward
    ///
    /// Genesis → Strike or Ward a nearby Avatar.
    ArchangelRaphael {
        keywords [Airborne, Ward];
        minion_trigger: paragraph => GenesisStrikeOrWardNearbyAvatar;
    },
    /// Airborne, Ward
    ///
    /// Genesis → Players lose 1 life for each Evil minion they control or in their cemetery.
    ArchangelSamael {
        keywords [Airborne, Ward];
        unit_genesis: paragraph => LoseLifePerEvilMinion {
            include_cemetery: true,
            per_minion: 1,
        };
    },
    /// Spellcaster
    ///
    /// Genesis → Banish target adjacent Demon, Spirit, or aura.
    ArjaroExorcist {
        keywords [Spellcaster];
        encounter_genesis => EncounterGenesis::banish(Adjacent).demons().spirits().auras();
    },
    /// Whenever this Army moves or takes damage, it leaves a Skeleton token behind.
    ArmyOfTheDead = from_text,
    /// Airborne
    ///
    /// If Askelon Phoenix would take fire damage, it gains +1 power this turn instead.
    AskelonPhoenix {
        keywords [Airborne];
        prevent: paragraph => FireToTurnPower(1);
    },
    /// Stealth
    ///
    /// Break Stealth → Destroy everything else here, including this site.
    Asmodeus {
        keywords [Stealth];
        unit_action => UnitAction::BreakStealthDestroyOthers {
            site: true,
            artifacts: true,
        };
    },
    /// Once on your turn, you may banish a dead minion. Assimilator Snail becomes a copy of that minion until your next turn.
    AssimilatorSnail {
        change_control => ChangeControl::BanishDeadCopyUntilNextStart {
            both_cemeteries: true,
        };
    },
    /// Genesis → This site and an adjacent site change places, carrying along everything of normal size.
    AtlasWanderers {
        site_exchange => SiteExchange::on_entry(Adjacent);
    },
    AutumnUnicorn = vanilla,
    /// Airborne
    ///
    /// Has Charge and Lethal if an ally died on your opponent's last turn.
    AvengingAngel {
        keywords [Airborne];
        minion_condition => ChargeAndLethalIfAllyDiedLastTurn;
    },
    /// Summon Awakened Mummies burrowed safely. When an enemy unit moves onto the ground above them, they unburrow and fight.
    AwakenedMummies {
        intrinsic [SummonUnderground];
        summon_modifier => SummonModifier::UndergroundAmbush {
            safe: true,
            enemy_only: true,
        };
    },
    /// Has all elements and minion types.
    AzuridgeCaravan with no_printed_tribes() {
        unit_trait => UnitTrait::AllTypesAndElements {
            suppressed_elements: 0b0100,
        };
    },
    /// Once on your turn, Balor may deal 2 damage to one unit at each other location in a cardinal direction.
    BalorOfTheEvilEye {
        aim => OncePerTurn.volley(2);
    },
    /// Stealth
    BandOfThieves {
        keywords [Stealth];
    },
    /// Genesis → May kill target minion here.
    BaneWidow {
        prompted_genesis => select(Here, Target(Minion), Kill).optional();
    },
    /// Genesis → Gain control of nearby Warded minions.
    BaneOfAventis {
        unit_genesis => GainControlNearbyWardedMinions;
    },
    /// Movement +1, Voidwalk
    BargingBarghest {
        keywords [Movement(1), Voidwalk];
    },
    /// Burrowing
    ///
    /// (2), Sacrifice a Skeleton token → Summon this minion from your cemetery to that site.
    BarrowWight {
        keywords [Burrowing];
        minion_condition => SacrificeSkeletonToSummonFromCemetery { mana_cost: 2, use_skeleton_region: false };
    },
    /// May carry any number of allied minions.
    BeastOfBurden = from_text,
    /// Ranged
    BelmotteLongbowmen {
        keywords [Ranged(1)];
    },
    /// Genesis → Strike target nearby Evil minion.
    ///
    /// Deathrite → Summon a Skeleton token here under your opponent's control.
    Bitten {
        prompted_genesis: paragraph => select(Nearby, Target(Evil), Strike);
        hook_deathrite: paragraph => Deathrite(SummonTokenHereForOpponent { count: 1 });
    },
    /// Genesis → If an ally died last turn, may teleport to the killer to strike it.
    BitterDeparted {
        prompted_genesis => MayTeleportToLastKillerAndStrike;
    },
    /// Has nine lives.
    ///
    /// Determine opponent's random outcomes.
    BlackCat {
        instructions: instruction(paragraph) => Instruction::Lives(9);
        random_instruction: instruction(paragraph) => Instruction::Determine(RandomRule::OpposingByUnitController);
    },
    /// Costs (2) less to cast if you have more life than each opponent.
    BlackKnight {
        minion_passive => LifeCompareCastDiscount { discount: 2, more_life: true };
    },
    /// Provides (F)
    BlacksmithFamily with frame(Fire) {
        intrinsic [Provides(&[Fire])];
    },
    /// Airborne
    ///
    /// Deathrite → Players lose 1 life for each nearby site they control.
    Bladderblimp {
        keywords [Airborne];
        mortality => Mortality::LifeLossPerNearbySite { amount: 1 };
    },
    /// Airborne
    ///
    /// Blood Ravens' strike damage against units heals you.
    BloodRavens {
        keywords [Airborne];
        strike: instruction(paragraph) => StrikePolicy::HealControllerByDealtDamage;
    },
    /// Lance
    BlueKnight {
        keywords [Lance(1)];
    },
    /// Burrowing
    ///
    /// Bluecap Knockers’ site can't be moved, destroyed, or modified.
    BluecapKnockers {
        keywords [Burrowing];
        rule_permissions: named => NamedPermission::ProtectOwnSite;
    },
    /// Allied Giants banish the minions they kill to permanently gain +1 power.
    Blunderbore {
        minion_rule => GiantsBanishKills { power: 1 };
    },
    /// Can pick up adjacent weaker enemy minions. They're disables while carried.
    BodachBogeyman {
        special_action => SpecialAction::PickupAdjacentEnemies {
            weaker_only: true,
            disable: true,
        };
    },
    /// Charge
    ///
    /// (1), Sacrifice a Skeleton token → Summon Bone Jumble from your cemetery there.
    BoneJumble {
        keywords [Charge];
        minion_condition => SacrificeSkeletonToSummonFromCemetery { mana_cost: 1, use_skeleton_region: true };
    },
    /// Whenever you play an earth site, you may summon Bone Rabble from your cemetery to that site.
    BoneRabble {
        resurrection => Resurrection::may_return_here_on_site_play(Element::Earth);
    },
    /// Once on your turn, Book Burners may banish a Document from the realm or a magic from a cemetery.
    BookBurners {
        unit_activated => BanishDocumentOrCemeteryMagic.once_per_turn();
    },
    BoskTroll = vanilla,
    /// Other allies have +3 power while successfully attacking sites.
    Boudicca {
        combat => OtherAlliesSiteAttackBonus { bonus: 3 };
    },
    /// Disabled unless adjacent to an allied Spellcaster.
    BoundSpirit {
        layers => RequireAdjacentCaster;
    },
    /// Whenever an enemy attacks Bridge Troll, they must spend all of their remaining mana to give to you on your next turn.
    BridgeTroll {
        unit_response => UnitResponse::OnAttackBankRemainingMana { enemy_only: true };
    },
    /// Genesis → Brobdingnag Bullfrog swallows another target minion here. He carries it disabled in his belly until he leaves the realm.
    BrobdingnagBullfrog {
        resolutions: instruction => Meet(Contact {
            select: Target(OtherHere),
            travel: AlreadyHere,
            optional: false,
            then: CarryDisabled,
        });
        unit_transport_ongoing => OngoingTransport::Belly;
    },
    /// Airborne, Spellcaster
    BroomstickWitch {
        keywords [Airborne, Spellcaster];
    },
    /// Genesis → You may search your spellbook or hand for another Brother Knight and summon it here. Shuffle if needed.
    BrotherKnight {
        resolutions: instruction => Find(
            find(SameName, &[Hand, SpellbookOnRequest]).summon(Here)
        );
    },
    BrownBears = vanilla,
    /// While near your Avatar, Bruin takes damage for them.
    Bruin with token().frame(Earth) {
        redirections => Redirect::to(Protected::Avatar, Reach::Nearby);
    },
    /// Tap → Move three steps in a cardinal direction. When Bull Demons of Adum enter each location, they strike each untapped unit there.
    BullDemonsOfAdum {
        unit_activated => TapCardinalMoveAndStrikeUntapped { steps: 3 }.activated();
    },
    /// Airborne, Voidwalk
    ///
    /// Tap → The next Dragon you cast to this location costs (0) this turn.
    Caelestis {
        keywords [Airborne, Voidwalk];
        interaction => Interaction::TapNextFreeCastHere { dragon_only: true };
    },
    /// Deathrite → Proceed to the end phase.
    CandlemasMonks {
        hook_deathrite => Deathrite(ProceedToEndPhase);
    },
    /// Whenever Captain Baldassare attacks a unit or site, the defending player discards their topmost three spells. You may cast each of those spells once this turn, ignoring threshold requirements.
    CaptainBaldassare {
        plunder_rule => OnAttack { spells: 3 };
    },
    /// Burrowing
    ///
    /// Genesis → Banish three cards from one cemetery.
    CarrionBeetles {
        keywords [Burrowing];
        minion_trigger: paragraph => GenesisBanishFromOneCemetery { count: 3 };
    },
    /// May be cast to any Elite or Unique site.
    ///
    /// Dies if it leaves its summoning site.
    CastleHaunt {
        minion_condition => CastEliteOrUniqueDiesIfLeaves;
    },
    /// Provides (A)
    CastleServants with frame(Air) {
        intrinsic [Provides(&[Air])];
    },
    /// Spellcaster
    ///
    /// Genesis → You may sacrifice another minion here to draw a spell.
    CauldronCrones {
        keywords [Spellcaster];
        genesis_zone: paragraph => GenesisMaySacrificeOtherDraw { count: 1 };
    },
    /// Burrowing
    CaveTrolls {
        keywords [Burrowing];
    },
    /// Burrowing
    ///
    /// Genesis → Discard your top two spells.
    CemeteryRats {
        keywords [Burrowing];
        unit_genesis: paragraph => MillSpellbook { count: 2 };
    },
    /// Must be summoned to your location.
    ///
    /// Cerberus in Chains automatically follows you and can't move itself away.
    CerberusInChains {
        tether => Tether::FollowAvatar {
            summon_here: true,
            prevent_separation: true,
        };
    },
    /// Airborne, Ward
    ///
    /// Tap → Shoot a projectile that deals 4 damage.
    Cherubim {
        keywords [Airborne, Ward];
        aim: paragraph => Tap.projectile(4);
    },
    /// Ward
    ///
    /// Once on your turn, you may banish a dead minion to look at your top spell. You may put it at the bottom.
    Clairvoyant {
        keywords [Ward];
        unit_activated: paragraph => BanishDeadMinionPeekTopSpell.once_per_turn();
    },
    /// Airborne
    ///
    /// Genesis → Teleport target weaker minion to this location. Clamor of Harpies may strike it.
    ClamorOfHarpies {
        keywords [Airborne];
        prompted_genesis: paragraph => MoveWeakerHere {
            adjacent_site: false,
            ignore_regions: false,
            may_strike: true,
        };
    },
    /// Airborne, Movement +2
    CloudSpirit {
        keywords [Airborne, Movement(2)];
    },
    /// At the end of your turn, Colicky Dragonettes shoot a projectile. It deals 1 damage.
    ColickyDragonettes {
        unit_projectile => EndTurnShoot { damage: 1 };
    },
    /// Provides (E)
    CommonCottagers with frame(Earth) {
        intrinsic [Provides(&[Earth])];
    },
    /// At the end of your turn, if no enemy units occupy this site, permanently gain control of it.
    ConquerorWorm {
        end_turn_policy: turn => ClaimUnoccupiedSite;
    },
    /// Submerge
    CoralReefKelpie {
        keywords [Submerge];
    },
    /// At the end of your turn, deal 2 damage to this site.
    CorruptorFreak {
        damage_site.scenario(
            "printed_damage::printed_site_damage_uses_site_control_and_ward_without_a_death_blow"
        ) => 2;
    },
    /// At the end of your turn, each nearby Avatar discards a random card.
    CourtJester {
        random_event => RandomEvent::EndDiscardNearbyAvatars { include_self: true };
    },
    /// Genesis → During their next turn, each player is controlled by the previous one.
    CourtesanThaïs {
        entry_hand_or_control => EntryCommand::PreviousPlayerControlsNextTurn { include_self: true };
    },
    /// Submerge
    ///
    /// Once on your turn, Coy Nixie may force target nearby enemy to take a step towards her. Tap that enemy if it is untapped.
    CoyNixie {
        keywords [Submerge];
        unit_activated: paragraph => PullNearbyEnemyAndTap.once_per_turn();
    },
    /// Once on your turn, the Overseer may deal 1 damage to target adjacent Ordinary minion to untap it.
    CrankyOverseer {
        unit_rule_abilities => DamageAndUntapAdjacentOrdinary { amount: 1 }.once_per_turn();
    },
    /// Projectiles fly over Crawler.
    Crawler {
        combat => ProjectilesFlyOver {
            adjacent_allies: false,
        };
    },
    /// Projectiles fly over this and other adjacent allies.
    CrawlingCongregation {
        combat => ProjectilesFlyOver {
            adjacent_allies: true,
        };
    },
    /// Burrowing, Voidwalk
    CrollMorlocks {
        keywords [Burrowing, Voidwalk];
    },
    /// Deathrite → If you control another Mortal, return Crown Prince to its owner's hand.
    CrownPrince {
        hook_deathrite => Deathrite(ReturnSelfIfOtherMortal);
    },
    /// Can only move themselves forward.
    DalceanPhalanx {
        minion_passive => RestrictSelf(Direction::Forward);
    },
    /// Lance
    ///
    /// If Dame Britomart would successfully attack an enemy site, she may summon a Mortal from your cemetery to her location instead.
    DameBritomart {
        keywords [Lance(1)];
        interaction => Interaction::ReplaceAttackWithRescue { mortals_only: true };
    },
    /// Airborne
    ///
    /// Daperyll Vampire's strike damage against units heals you.
    DaperyllVampire {
        keywords [Airborne];
        strike: instruction(paragraph) => StrikePolicy::HealControllerByDealtDamage;
    },
    /// Stealth
    DeadOfNightDemon {
        keywords [Stealth];
    },
    /// Genesis → Kill all other minions.
    DeathDealer {
        unit_genesis => KillOtherMinions;
    },
    /// Other nearby Undead allies have +1 power.
    DeathKnight {
        grant: instruction => nearby().other().allies().filtered(Filter::Any(Undead)).gain_power(1);
    },
    /// Submerge
    ///
    /// Genesis → Draw your bottommost spell.
    DeepSeaMermaids {
        keywords [Submerge];
        unit_genesis: paragraph => DrawBottomSpellbook;
    },
    /// Genesis → Kill target adjacent Demon.
    DemonHunter {
        prompted_genesis => select(Adjacent, Target(Demon), Kill);
    },
    /// Airborne
    ///
    /// At the end of your turn, deal 1 damage to this site.
    DesecratorKite {
        keywords [Airborne];
        damage_site.scenario(
            "printed_damage::printed_site_damage_uses_site_control_and_ward_without_a_death_blow"
        ) => 1;
    },
    /// Submerge
    ///
    /// Tap → Surface to strike each other unit nearby.
    DiluvianKraken {
        keywords [Submerge];
        unit_rule_abilities: paragraph => TapSurfaceAndStrikeNearby.activated();
    },
    /// Burrowing, Submerge
    DiriumFomorians {
        keywords [Burrowing, Submerge];
    },
    /// Once on your turn, Demetrius may Ward another adjacent minion.
    DoctorDemetrius {
        unit_rule_abilities => WardAdjacentOtherMinion.once_per_turn();
    },
    /// Players play with the top card of their spellbook revealed.
    ///
    /// Players may cast Evil from the top of their spellbook here.
    DoomsdayCult {
        top_access => TopAccess::RevealMinionsHere { evil_only: true };
    },
    /// Nearby units take double damage, except from strikes.
    DoomsdayProphet {
        minion_rule => NearbyNonStrikeDamage { factor: 2 };
    },
    /// Voidwalk
    ///
    /// Must be cast to a corner void, costing (2) less for each unit in an adjacent square.
    DormantMonstrosity {
        keywords [Voidwalk];
        cast_rules: paragraph => corner().in_void().discount(HereOrAdjacent, 2);
    },
    /// Airborne, Stealth
    ///
    /// Tap → Teleport to target tapped minion to burrow it.
    DracoCorvus {
        keywords [Airborne, Stealth];
        unit_activated: paragraph => TapTeleportToBurrowTappedMinion.activated();
    },
    /// Airborne
    ///
    /// Tap → Deal 3 damage to each other unit at target nearby location. Summon a Skeleton token there for each unit that died.
    DraconianBonekite {
        keywords [Airborne];
        unit_rule_abilities: paragraph => UnitRuleAbilitySpec::tap_location_damage(TargetRangeSpec::Nearby, 3).exclude_self().token_per_death(OutputCard::Skeleton);
    },
    /// Airborne
    ///
    /// Genesis → Strikes your Avatar unless you discard a card.
    Dreadwing {
        keywords [Airborne];
        minion_trigger: paragraph => GenesisStrikeAvatarUnlessDiscard;
    },
    /// Submerge
    /// Must be cast submerged.
    Drowned {
        intrinsic [SummonUnderwater];
        keywords [Submerge];
    },
    /// Burrowing
    ///
    /// Allied minions occupying nearby sites have Burrowing.
    DwarvenDiggingTeam {
        keywords [Burrowing];
        digging_grant => DiggingGrant::allied_on_sites(Nearby);
    },
    /// Non-Ordinary Spellcaster
    ///
    /// Can't be targeted or damaged by the Ordinary.
    EarlOfTheIvoryTowers {
        keywords [NonOrdinarySpellcaster];
        minion_rule => ProtectionFromOrdinary;
    },
    /// Airborne
    ///
    /// Moves freely sideways.
    EastWestDragon {
        keywords [Airborne];
        minion_passive => FreeSidewaysMovement;
    },
    ElthamTownsfolk = vanilla,
    /// Has +2 power if you've lost life this turn.
    EnragedFamiliar {
        minion_condition => PowerIfLostLifeThisTurn { bonus: 2 };
    },
    /// Burrowing
    ///
    /// Must be cast burrowed.
    Entombed {
        intrinsic [SummonUnderground];
        keywords [Burrowing];
    },
    /// Doesn’t strike back while defending.
    EscyllionCyclops {
        combat => NoDefensiveStrike;
    },
    /// Deathrite → You may summon a Horrible Hybrids from your collection to this location.
    EstrangedLoner {
        minion_deathrite => DeathriteMaySummonFromCollection;
    },
    /// Enters the realm as an Evil copy of an enemy minion, and strikes first if they fight.
    EvilTwin {
        entry_copy => EnemyMinion;
    },
    /// Can't be targeted or damaged by magic.
    FailedMutation {
        intrinsic [MagicProtected];
    },
    /// Has +2 power for each Ward in the realm.
    FaithIncarnate {
        layers => Ward(RealmPower(2));
    },
    /// Airborne
    ///
    /// Nearby allied Demons have +1 power.
    FallenAngel {
        keywords [Airborne];
        grant: instruction(paragraph) => nearby().allies().filtered(Filter::Any(Demon)).gain_power(1);
    },
    /// Stealth
    ///
    /// Tap → Far East Assassin throws an artifact he carries at target adjacent unit. It takes damage equal to the artifact's mana cost.
    FarEastAssassin {
        keywords [Stealth];
        unit_action => UnitAction::tap_throw_for_cost(Adjacent);
    },
    /// Can leap entirely over adjacent sites in one step.
    FelbogFrogMen {
        minion_condition => LeapOverAdjacentSites;
    },
    /// Spellcaster
    ///
    /// Whenever Fenvale Muse casts a spell, you may trigger the Genesis of a nearby River.
    FenvaleMuse {
        keywords [Spellcaster];
        cast_reaction => CastReaction::may_repeat_river_genesis(Nearby);
    },
    /// May be summoned to any site.
    ///
    /// Genesis → You may return a minion here to its owner’s hand.
    FeyChangeling {
        prompted_genesis: closing => select(Here, Choose(Minion), ReturnToHand).optional();
    },
    /// Tap → Gain (2) this turn.
    FieldLaborers {
        unit_rule_abilities => TapGainMana { amount: 2 }.activated();
    },
    /// Charge, Movement +1
    ///
    /// May carry an ally.
    FineCourser {
        keywords [Charge, Movement(1)];
        from_text;
    },
    /// Submerge
    ///
    /// Provides (2) for each nearby enemy Avatar.
    Finwife {
        keywords [Submerge];
        minion_rule => ManaPerNearbyEnemyAvatar { amount: 2 };
    },
    /// Provides (W)
    FishermansFamily with frame(Water) {
        intrinsic [Provides(&[Water])];
    },
    /// Whenever Flagellant takes damage, you heal 1.
    Flagellant {
        combat => HealControllerOnDamage { amount: 1 };
    },
    /// Airborne, Fire Spellcaster
    FlamingSkull {
        keywords [Airborne, ElementalSpellcaster(&[Fire])];
    },
    /// Genesis → Deal 1 damage to each other nearby unit.
    Flayer {
        unit_genesis => DamageOtherUnits {
            area: UnitAreaSpec::Nearby,
            amount: 1,
        };
    },
    FootSoldierEnglish with token() = vanilla,
    FootSoldierSaracen with token() = vanilla,
    FootSoldier1 with token() = vanilla,
    FootSoldier2 with token() = vanilla,
    FootSoldier3 with token() = vanilla,
    FootSoldiers with token() = vanilla,
    /// Voidwalk
    ///
    /// Must be cast to an outer column.
    Forsaken {
        keywords [Voidwalk];
        cast_rules: paragraph => outer_column();
    },
    /// Airborne
    ///
    /// (1), Sacrifice a Skeleton token → Summon Fowl Bones from your cemetery there.
    FowlBones {
        keywords [Airborne];
        minion_condition => SacrificeSkeletonToSummonFromCemetery { mana_cost: 1, use_skeleton_region: true };
    },
    /// Genesis → Take target nearby artifact that can be carried and hide it beneath this site.
    FriskyRedSquirrel {
        reveal_genesis => RevealGenesis::hide_carriable_under_site(Nearby);
    },
    /// Submerge
    Frog with frog().frame(Water).tribe("Beast") {
        keywords [Submerge];
    },
    /// Submerge
    FrogBlue with frog().frame(Water) {
        keywords [Submerge];
    },
    /// Submerge
    FrogGreen with frog().frame(Water) {
        keywords [Submerge];
    },
    /// Submerge
    FrogRed with frog().frame(Water) {
        keywords [Submerge];
    },
    /// Tap → Reveal and play your topmost site to an adjacent void or Rubble. Frontier Settlers move there and lose this ability.
    FrontierSettlers {
        genesis_zone => TapPlayTopSiteMoveLoseAbility;
    },
    /// Stealth
    ///
    /// Break Stealth → Disable other nearby minions until your next turn.
    FrozenHorror {
        keywords [Stealth];
        unit_activated: paragraph => BreakStealthDisableNearby { other: true }.activated();
    },
    /// Genesis → Gargantula may drag an adjacent minion here, disabling it in a cocoon until a unit at its location taps to free it.
    Gargantula {
        resolutions: instruction => Meet(Contact {
            select: Choose(AdjacentMinion),
            travel: PullHere,
            optional: true,
            then: Cocoon,
        });
    },
    /// Voidwalk
    ///
    /// Whenever Ghost Ship enters a site from the void, you may summon a Spirit from any cemetery to its location.
    GhostShip {
        keywords [Voidwalk];
        unit_response => UnitResponse::FromVoidMaySummonSpirit {
            either_cemetery: true,
        };
    },
    Ghoul = vanilla,
    /// Genesis → Kill target nearby Giant.
    GiantKiller {
        prompted_genesis => select(Nearby, Target(Giant), Kill);
    },
    /// Submerge, Waterbound
    ///
    /// Whenever another unit enters or moves between sites in this body of water, Giant Shark moves to that unit to fight it.
    GiantShark {
        keywords [Submerge, Waterbound];
        water_pursuit => WaterPursuit::fight_on_arrival(AnyUnit);
    },
    /// Airborne, Voidwalk
    GibbousNightgaunts {
        keywords [Airborne, Voidwalk];
    },
    /// Immobile
    ///
    /// Tap → Drags in target adjacent unit and may strike it when it arrives.
    GloamToads {
        keywords [Immobile];
        unit_activated: paragraph => TapDragAdjacent { may_strike: true }.activated();
    },
    /// This costs (2) less to cast for each minion you sacrifice at its summoning location.
    GnarledWendigo {
        payments => offer(&[Realm], AtDestination, Sacrifice).less(2).limit(u8::MAX);
    },
    /// Burrowing
    ///
    /// At the end of your turn, Gneissgnath Gnomes may burrow.
    GneissgnathGnomes {
        keywords [Burrowing];
        end_turn_policy: turn(paragraph) => MayBurrow;
    },
    /// Takes damage for other allies.
    GoatForAzazel {
        redirections => Redirect::to(Protected::Ally, Reach::Anywhere);
    },
    /// Once on your turn, you may banish minions with 2 or less power at target adjacent location.
    Golgor {
        unit_rule_abilities => BanishWeakMinionsAtAdjacent { max_power: 2 }.once_per_turn();
    },
    /// Stealth
    ///
    /// Can't be immobilized or disabled.
    GossamerGhost {
        keywords [Stealth];
        minion_passive => ImmuneToImmobilizeAndDisable;
    },
    /// Airborne
    ///
    /// Genesis → Gain 2 life.
    GrainSparrow {
        keywords [Airborne];
        genesis: hook(paragraph).at(Genesis) => &[GainLife(2, Controller)];
    },
    /// This site doesn't provide threshold.
    GranaryRats {
        combat => SuppressSiteThreshold;
    },
    /// Has Charge if there are dead Squeakers.
    GrandOldBoar {
        minion_passive => ChargeIfDeadSqueakers;
    },
    /// Spellcaster
    /// Genesis → Draw three spells.
    GrandmasterWizard {
        keywords [Spellcaster];
        genesis: hook(paragraph).at(Genesis) => &[DrawSpellbook(3)];
    },
    /// Genesis → Burrow target adjacent Undead.
    Gravedigger {
        prompted_genesis => select(Adjacent, Target(Undead), Burrow);
    },
    /// Submerge
    ///
    /// Genesis → Permanently flood the entire realm, including voids.
    GreatOldOne {
        keywords [Submerge];
        genesis_operand => &Operand::RealmFlood;
    },
    /// Genesis → You lose 4 life.
    GreaterBloodDemon {
        genesis: hook.at(Genesis) => &[LoseLife(4, Controller)];
    },
    /// Your spellbook may include any number of Grey Wolves.
    ///
    /// Has +1 power for each other Grey Wolves nearby.
    GreyWolves {
        unlimited_spells: paragraph => ();
        layers: paragraph => NearbyCopies(this::NAME, false);
    },
    /// Burrowing
    ///
    /// At the end of your turn, deal 1 damage to this site.
    GriefLarvae {
        keywords [Burrowing];
        damage_site.scenario(
            "printed_damage::printed_site_damage_uses_site_control_and_ward_without_a_death_blow"
        ) => 1;
    },
    /// Spellcaster
    ///
    /// Banish an Evil ally → Cast Rasputin from your cemetery to there. He adds their power and abilities to his own until he dies again.
    GrigoriRasputin {
        keywords [Spellcaster];
        inheritance => Inheritance::BanishAllyToCastHereWithPowerAndAbilities { evil_only: true };
    },
    /// Lethal
    ///
    /// Whenever Grim Reaper kills a minion, banish that minion and all copies. Search its owner's cemetery, hand, and spellbook and banish any copies. They shuffle.
    GrimReaper {
        keywords [Lethal];
        mortality => Mortality::BanishKilledMinionAndCopies { search_owner: true };
    },
    /// Tap → Until Grosse Poltergeist leaves the realm, gain control of a nearby artifact and animate it. It's an Automaton with power equal to its cost, and has its own bearer abilities.
    GrössePoltergeist {
        animation_rule => AnimationRule::tap_to_control_and_animate_at_cost(Nearby);
    },
    /// Airborne
    ///
    /// Genesis → Fly to a weaker allied minion to Ward it.
    GuardianAngel {
        keywords [Airborne];
        resolutions: instruction(paragraph) => Meet(Contact {
            select: Choose(WeakerAllyInRegion),
            travel: FlyTo,
            optional: false,
            then: GiveWard,
        });
    },
    /// Submerge
    ///
    /// At the start of your turn, force target nearby enemy minion to take a step toward Guile Sirens.
    GuileSirens {
        keywords [Submerge];
        start_turn_policy: turn(paragraph).occurrence("StartOfTurn/0") => PullNearbyEnemyOneStep;
    },
    /// Airborne, Charge
    GyreHippogriffs {
        keywords [Airborne, Charge];
    },
    /// Airborne
    ///
    /// May carry a weaker allied minion.
    HaastEagle {
        keywords [Airborne];
        unit_transports => OneWeakerAlliedMinion;
    },
    /// Units attacked by Harrassing Ruffians can't be defended.
    HarassingRuffians {
        intrinsic [CantBeDefended];
    },
    /// Spellcaster, Voidwalk
    ///
    /// At the start of your turn, Hauntless Head teleports to the top of a random site or void.
    HauntlessHead {
        keywords [Spellcaster, Voidwalk];
        random_event => RandomEvent::StartTeleport { include_void: true };
    },
    /// Voidwalk
    ///
    /// At the start of your turn, Headless Haunt teleports to the top of a random site or void.
    HeadlessHaunt {
        keywords [Voidwalk];
        random_event => RandomEvent::StartTeleport { include_void: true };
    },
    /// Submerge
    ///
    /// Must be cast submerged, and costs (1) less for each enemy in its body of water.
    HearkeningKraken {
        intrinsic [SummonUnderwater];
        keywords [Submerge];
        cast_rules: paragraph => discount(EnemiesInWaterBody, 1);
    },
    Hellhounds = vanilla,
    /// Airborne, can't attack or defend. At the start of your turn, each other unit at affected locations takes damage:
    Hellstar {
        intrinsic [CantAttackSites, CantDefendEver];
        keywords [Airborne];
        battle_rule => ForbidAttackAndDefense;
        burst => Burst::StartDamageOthers {
            grid: grid! {
                3  5  3;
                5 [7] 5;
                3  5  3;
            },
        };
    },
    /// Genesis → Untap an adjacent ally.
    HelpfulHob {
        resolutions: instruction => choose(Adjacent, TappedAlly, Untap);
    },
    /// Genesis & Deathrite → Set players' maximum life to their current life.
    Hemogoblin {
        hook_deathrite => GenesisAndDeathrite(SetPlayersMaxLifeToCurrent);
    },
    /// Genesis → Steal a nearby Ward.
    HereticsOfSeth {
        resolutions: instruction => choose(Nearby, Warded, TransferWard);
    },
    /// Charge
    HighlandClansmen {
        keywords [Charge];
    },
    /// Genesis → You may search your hand and spellbook for a Beast with Airborne and mana cost ② or less and summon it here. Shuffle if needed.
    HighlandFalconer {
        resolutions: instruction => Find(
            find(Beast { airborne: true, max_cost: 2 }, &[Hand, SpellbookOnRequest]).summon(Here)
        );
    },
    /// Genesis → Search your spellbook for an artifact that costs ① or less, reveal it, and put it into your hand. Shuffle.
    HighlandPrincess {
        search => CheapArtifact;
    },
    /// Other minions at rest here or one step in front of Hillock Basilisk are disabled.
    HillockBasilisk {
        interaction => Interaction::RestingDisable {
            here: true,
            forward: true,
        };
    },
    /// Disabled until a Mortal or Beast dies nearby.
    HollowOne {
        minion_condition => DisabledUntilNearbyMortalOrBeastDies;
    },
    /// Ward
    HolyWarrior {
        keywords [Ward];
    },
    HorribleHybrids = vanilla,
    /// Genesis → Rolls forward two steps, striking another unit at each location it enters.
    Hotwheel {
        resolutions: instruction => ForwardStrike { steps: 2 };
    },
    /// Airborne, Burrowing, Submerge, Voidwalk
    ///
    /// Nearby enemies permanently lose Stealth.
    HoundsOfOndaros {
        keywords [Airborne, Burrowing, Submerge, Voidwalk];
        shared(ScentHounds);
    },
    /// Other nearby allies have +1 power.
    HouseArnBannerman {
        grant: instruction => nearby().other().allies().gain_power(1);
    },
    /// Ranged
    ///
    /// Nearby enemies lose Stealth.
    HuntingParty {
        keywords [Ranged(1)];
        layers: paragraph => Loss(NearbyEnemyStealth);
    },
    /// Can pick up a single minion, disabling them, but can't move while carrying them.
    Hyperparasite {
        unit_transports => OneAnyMinion;
    },
    /// Genesis → Name a spell. Spells with that name can’t be cast until your next turn.
    HyterSprites {
        entry_choice => EntryChoice::ProhibitSpellUntilNextTurn {
            include_minions: true,
        };
    },
    /// Airborne, Immune to fire damage
    ///
    /// Once on your turn, discard a fire card → Deal 3 damage to units at target adjacent location.
    IgnisRex {
        keywords [Airborne];
        prevent: opening.after_comma() => Unit(ImmuneToFireDamage);
        minion_passive: closing => ActivateDiscardFireBlast { damage: 3 };
    },
    /// Charge
    ///
    /// Dies at the end of your turn.
    Ignited {
        keywords [Charge];
        hook_end_of_turn: paragraph => HookEndOfTurn::KillSelf;
    },
    /// At the end of your turn, deal 3 damage to each other adjacent unit.
    InfernalLegion {
        end_turn_area.scenario(
            "printed_damage::infernal_legion_waits_for_damage_choices_before_the_next_end_trigger"
        ).to(Subject::OtherAdjacentUnits) => 3;
    },
    /// Genesis → Make two enemy minions at target nearby location fight each other.
    InstigatorImp {
        encounter_genesis => EncounterGenesis::fight_two_enemy_minions(Nearby);
    },
    /// Lethal to Evil.
    IntrepidHero {
        combat => LethalToEvil;
    },
    /// Stealth
    ///
    /// May be cast to any Mortal, silencing then killing them, without breaking Stealth.
    JackTheRipper {
        keywords [Stealth];
        ambush => Ambush::KillMortal {
            silence_first: true,
        };
    },
    /// Can simultaneously attack up to three units at the same location.
    KarkemishChimera {
        battle_rule => AttackUnits { limit: 3 };
    },
    /// May be cast for (0) if an allied Mortal died this turn.
    KeeningBanshee {
        minion_condition => FreeCastIfAlliedMortalDiedThisTurn;
    },
    /// Deathrite → Draw a site.
    KettletopLeprechaun = from_text,
    /// Burrowing
    ///
    /// Whenever this unburrows, you may trigger the Genesis of a nearby Desert.
    KhamaseenMummy {
        keywords [Burrowing];
        on_unburrow => Unburrow::may_repeat_desert_genesis(Nearby);
    },
    /// Players can't control cards owned by other players.
    KingArthur {
        minion_rule => EnforceOwnerControl;
    },
    /// Other Mortals have +1 power.
    ///
    /// You control all Mortals.
    KingOfTheRealm {
        grant: instruction(paragraph) => minions().other().filtered(Filter::Any(Mortal)).gain_power(1);
        control_grant: instruction(paragraph) => minions().filtered(Filter::Any(Mortal)).control();
    },
    /// Stealth
    ///
    /// Genesis → Search a spellbook for up to three Beasts, banish them, then shuffle.
    KingswoodPoachers {
        keywords [Stealth];
        resolutions: instruction(paragraph) => SearchSpellbook.banish(UpTo(3), Beasts);
    },
    /// Genesis → Ward a wounded minion nearby, or you heal 2.
    KissersOfWounds {
        resolutions: instruction => Select(Choice {
            heal_instead: Some(2),
            ..selection(Nearby, WoundedMinion, Ward)
        });
    },
    /// Ranged
    ///
    /// Immediately after performing a ranged strike, Kite Archer may take a step.
    KiteArcher {
        keywords [Ranged(1)];
        strike: instruction(paragraph) => StrikePolicy::MayStepAfterRanged;
    },
    /// Submerge, Voidwalk
    ///
    /// Genesis → Drag target weaker minion from an adjacent site to here, ignoring regions.
    LacunaEntity {
        keywords [Submerge, Voidwalk];
        prompted_genesis: paragraph => MoveWeakerHere {
            adjacent_site: true,
            ignore_regions: true,
            may_strike: false,
        };
    },
    /// If another nearby allied minion would die, return it to hand.
    LadyIseult {
        mortality => Mortality::return_other_ally_instead(Nearby);
    },
    /// Lethal, Submerge
    LakeAfanc {
        keywords [Lethal, Submerge];
    },
    /// Genesis → Draw a site.
    LandSurveyor = from_text,
    /// Fire Spellcaster
    ///
    /// Takes no damage from fire spells.
    LavaSalamander {
        keywords [ElementalSpellcaster(&[Fire])];
        prevent: paragraph => Unit(ImmuneToFireMagic);
    },
    /// Airborne
    ///
    /// Genesis → Look at a collection and banish three cards from it.
    LegionOfGall {
        keywords [Airborne];
        resolutions: instruction(paragraph) => LookAtCollection.banish(Required(3), AnyCard);
    },
    /// Genesis → Lose 2 life.
    LesserBloodDemon {
        genesis: hook.at(Genesis) => &[LoseLife(2, Controller)];
    },
    /// At the end of your turn, reveal opponent’s top spell. If it’s a minion, summon it here. Otherwise, put it at the bottom of the deck.
    Lilith = from_text,
    /// Airborne
    ///
    /// At the end of your turn, if no new Locusts have been summoned this turn, summon a tapped copy of this nearby.
    LocustsOfIllyria {
        keywords [Airborne];
        turn_choice: paragraph => EndTurnCopyNearby;
    },
    /// Destroys sites it strikes and other minions there.
    LordOfDestruction {
        unit_response => UnitResponse::DestroyStruckSite {
            other_minions: true,
        };
    },
    /// Enemies can't defend alone.
    LordOfFear {
        combat => EnemiesCannotDefendAlone;
    },
    /// Can't drop artifacts.
    ///
    /// At the end of your turn, Lord of Greed snatches an artifact from elsewhere into his hands.
    LordOfGreed {
        intrinsic [UnitCantDrop];
        end_movement => EndMovement::TakeArtifact { loose_only: false };
    },
    /// Once on your turn, you may have two other target units at a nearby location fight.
    LordOfLies {
        borrowing => FightOtherUnits {
            adjacent_only: false,
        };
    },
    /// Submerge
    ///
    /// Other allies occupying Lord of Unland's body of water have +1 power.
    LordOfUnland {
        keywords [Submerge];
        combat: paragraph => OtherAlliesInWaterBodyBonus { bonus: 1 };
    },
    /// Voidwalk
    ///
    /// At the end of your turn, Lord of the Void may banish an adjacent site, unless there's an Avatar there.
    LordOfTheVoid {
        keywords [Voidwalk];
        end_site_removal => EndSiteRemoval::MayBanishAdjacent {
            except_avatar: true,
        };
    },
    /// Voidwalk
    ///
    /// You may cast minions to this void, granting them Voidwalk until they're no longer in the void.
    LucidDreamers {
        keywords [Voidwalk];
        special_action => SpecialAction::CastMinionsToThisVoid {
            grant_voidwalk: true,
        };
    },
    /// Can and must be cast to any water site.
    LugbogCat {
        cast_rules => water_site();
    },
    /// Can't defend or intercept.
    LumberingGiant {
        intrinsic [CantDefendEver, CantIntercept];
    },
    /// Genesis → Kill target Spellcaster minion nearby.
    MageSlayer {
        resolutions: instruction => target(Nearby, SpellcasterMinion, Kill);
    },
    /// Genesis → Heal 3.
    ///
    /// (3) → Draw a spell.
    ///
    /// Deathrite → Opponent loses 3 life.
    MaidenMotherCrone {
        genesis: hook(paragraph).at(Genesis) => &[GainLife(3, Controller)];
        unit_activated: paragraph => PayManaDrawSpell { mana_cost: 3, count: 1 }.activated();
        deathrite: hook(paragraph).at(Deathrite) => &[LoseLife(3, Opponent)];
    },
    /// Airborne, Ward
    ///
    /// At the end of your turn, untap Malakhim.
    Malakhim {
        keywords [Airborne, Ward];
        from_text;
    },
    /// Deathrite → Ward an allied minion.
    MartyrsOfTomorrow {
        hook_deathrite => Deathrite(WardAlliedMinion);
    },
    /// Spellcaster
    ///
    /// Genesis → Summon a Skeleton token to each other adjacent site.
    MasterNecromancer {
        keywords [Spellcaster];
        unit_genesis: paragraph => SummonTokenEachAdjacentSite {
            token: GenesisTokenSpec::Skeleton,
        };
    },
    /// All enemies permanently lose Stealth.
    MasterTracker {
        layers => Loss(RealmEnemyStealth);
    },
    /// Other nearby Mortals have +1 power.
    MayorOfMilborne {
        grant: instruction => nearby().other().filtered(Filter::Any(Mortal)).gain_power(1);
    },
    /// Enemy minions can’t move themselves out of a maze of nine locations nearby Maze Minotaur.
    MazeMinotaur {
        encounter_rule => ConfineNearbyEnemies;
    },
    /// Burrowing
    ///
    /// Genesis → If an ally died last turn, Megalurker may drag the killer from an adjacent site to here.
    Megalurker {
        keywords [Burrowing];
        encounter_rule => PullAdjacentKiller;
    },
    /// Megamoeba moves by extending a single pseudopod from any part of itself. It occupies all locations it has ever occupied, and has +1 power for each.
    Megamoeba {
        body_shape => BodyShape::Expand {
            void_only: false,
            power_per_location: 1,
        };
    },
    /// Whenever Men of Leng strike an Avatar, that Avatar discards a random card.
    MenOfLeng {
        minion_rule => DiscardOnAvatarStrike { count: 1 };
    },
    /// Must be cast to your Avatar's location, taking their life and replacing them as your Avatar.
    ///
    /// Once on your turn, you may summon an Evil minion from your hand to an adjacent site.
    Mephistopheles {
        cast_rules: paragraph => replace_avatar();
        summon_rules: paragraph => summon_evil();
    },
    /// Spellcaster
    ///
    /// Any time during your turn, Merlin may look at your next spell and may cast it if it's a magic spell.
    Merlin {
        keywords [Spellcaster];
        top_access => TopAccess::ReadOwnMagic {
            include_start: true,
        };
    },
    /// Genesis → Tap target adjacent enemy minion and make it step closer.
    MesmerDemon {
        resolutions: instruction => target(Adjacent, EnemyMinion, TapAndPull);
    },
    /// Submerge, Waterbound
    ///
    /// Tap → Choose a direction from Mester Stoor Worm. Deal Lethal damage to each unit at a location in the area of effect:
    MesterStoorWorm {
        keywords [Submerge, Waterbound];
        aim: paragraph => Tap.lethal_area(grid! {
            . 1 .;
            1 1 1;
            . @ .;
        });
    },
    /// Tap → Target a location up to three steps away. Deal 4 damage to each unit there.
    ///
    /// Deathrite → Summon a Foot Soldier token to each adjacent location.
    MidlandArmy {
        unit_rule_abilities: paragraph => TapLocationDamage { range: Steps(3), amount: 4, exclude_self: false, token_per_death: None }.activated();
        unit_rule_deathrites: paragraph => SummonTokenEachAdjacent {
            token: DeathriteTokenSpec::FootSoldier,
        };
    },
    /// Ranged, Stealth
    MidnightRogue {
        keywords [Ranged(1), Stealth];
    },
    /// As you summon this Mimic, you may transform a carriable artifact into it, under your control.
    Mimic {
        entry_copy => CarriableArtifact;
    },
    /// Genesis → You may return a minion that died this turn from your cemetery to your hand.
    MiracleWorkers {
        minion_trigger => GenesisMayReturnMinionDiedThisTurn;
    },
    /// At the start and end of your turn, choose whether Monastery Gargoyle has Airborne or is a Monument.
    MonasteryGargoyle {
        resolutions: instruction => OnTurn(StartAndEnd, ChooseFlightOrMonument);
    },
    /// Can't be modified, except by Wards.
    MonksOfKobalsa {
        layers => UnmodifiableExceptWards;
    },
    /// Genesis → Kill a nearby Monster.
    MonsterHunter {
        resolutions: instruction => choose(Nearby, Monster, Kill);
    },
    /// Charge, Can't attack sites
    MonstrousLion {
        intrinsic [CantAttackSites];
        keywords [Charge];
    },
    /// Sacrifice an allied Mortal → Summon Moon Clan Werewolf from your hand to the Mortal's location.
    MoonClanWerewolf {
        encounter_rule => SacrificeMortalToSummonFromHand;
    },
    /// Airborne
    ///
    /// Counts as a Grey Wolves and has +1 power for each other Grey Wolves nearby.
    MoonsongTalagelum {
        keywords [Airborne];
        layers: paragraph => NearbyCopies(book::GreyWolves::NAME, true);
    },
    /// Spellcaster
    ///
    /// Whenever you lose life due to an undefended attack nearby, the attacker's controller also loses that much life.
    MordricDruids {
        keywords [Spellcaster];
        encounter_rule => MirrorUndefendedLoss;
    },
    /// Spellcaster, Stealth
    ///
    /// Genesis → Morgana draws her own hand of three spells, which only she can cast.
    MorganaLeFay {
        keywords [Spellcaster, Stealth];
        entry_hand_or_control => EntryCommand::PrivateHand { spells: 3 };
    },
    /// Stealth
    ///
    /// Loses Stealth if it moves.
    MossTroll {
        keywords [Stealth];
        minion_passive => LoseStealthOnMove;
    },
    /// At the start of your turn, reveal your topmost spell. If it's a minion, you may summon it here.
    MotherNature = from_text,
    /// Occupies four locations.
    MountainGiant {
        body_shape => BodyShape::SquareTwoByTwo;
    },
    /// Spellcaster
    ///
    /// Once on your turn, you may swap two nearby empty sites.
    MoverOfMountains {
        keywords [Spellcaster];
        turn_choice: paragraph => SwapNearbyEmptySites;
    },
    /// Burrowing, Submerge
    MuckLampreys {
        keywords [Burrowing, Submerge];
    },
    /// Deathrite → You heal 3.
    MuddyPigs {
        deathrite: hook.at(Deathrite) => &[GainLife(3, Controller)];
    },
    /// Burrowing, Submerge
    MuiridFomorians {
        keywords [Burrowing, Submerge];
    },
    /// Airborne
    ///
    /// At the start of your turn, you lose 2 life.
    MàzujIfrit {
        keywords [Airborne];
        start: hook(paragraph).at(Start) => &[LoseLife(2, Controller)];
    },
    /// Submerge
    ///
    /// Tap → Shoot a projectile. If it hits a unit, drag it here. Nelly may submerge it.
    NellyLongarms {
        keywords [Submerge];
        shot_trigger => DragOnHit {
            arrival: Submerge,
        };
    },
    /// At the end of your turn, for each enemy minion here, you may push it to an adjacent location or void.
    Nightmare {
        resolutions: instruction => OnTurn(End, MayPushEachEnemyHere { allow_void: true });
    },
    /// Genesis → Ward this site.
    Nightwatchmen {
        unit_genesis => WardHereSite;
    },
    /// Airborne
    ///
    /// Discard a spell → Deal 3 damage to another random unit here.
    NimbusJinn {
        keywords [Airborne];
        unit_activated: paragraph => DiscardSpellDamageRandomOtherHere { damage: 3 }.activated();
    },
    /// Deathrite → Summon a Skeleton token here.
    NoisomeTwosome {
        unit_rule_deathrites => SummonTokenHere {
            token: DeathriteTokenSpec::Skeleton,
        };
    },
    /// Submerge, Voidwalk
    NommoMonitor {
        keywords [Submerge, Voidwalk];
    },
    /// Airborne, Burrowing
    ///
    /// Deathrite → Resummon Nosferatu beneath your starting square. If he dies again this turn, banish him instead.
    Nosferatu {
        keywords [Airborne, Burrowing];
        resolutions: instruction(paragraph) => ReturnAtStart { underground: true, banish_on_repeat: true };
    },
    /// Spellcaster
    ///
    /// Genesis → Summon a Skeleton token here.
    NoviceNecromancer {
        keywords [Spellcaster];
        unit_genesis: paragraph => SummonTokenHere {
            token: GenesisTokenSpec::Skeleton,
            count: 1,
        };
    },
    /// Lethal
    NoxiousCorpse {
        keywords [Lethal];
    },
    OgreGoons = vanilla,
    /// Nearby allies can't be moved by enemy spells and abilities.
    OldSaltAnchorman {
        movement => ProtectNearbyEnemyMove;
    },
    /// Airborne
    ///
    /// You may cast minions to this site.
    OminousOwl {
        keywords [Airborne];
        minion_rule => CastMinionsHere;
    },
    /// Genesis → Shoot a projectile that deals 1 damage, or gain Spellcaster this turn.
    OneShotWizard {
        encounter_rule => ShootOrGainSpellcaster { damage: 1 };
    },
    /// Airborne, Movement +1, Voidwalk, Ward
    Ophanim {
        keywords [Airborne, Movement(1), Voidwalk, Ward];
    },
    /// Nearby sites and units lose Ward
    OrderOfThePaleWorm {
        layers => Loss(NearbyWard);
    },
    /// Ward
    ///
    /// Your opponent can't destroy nearby sites.
    OrderOfTheSacredOak {
        keywords [Ward];
        site_defence => SiteDefence::prevent_enemy_destruction(Nearby);
    },
    /// Ward
    ///
    /// If a minion would be summoned nearby and it wasn't cast from hand, banish it.
    OrderOfTheWhiteWing {
        keywords [Ward];
        summon_modifier => SummonModifier::banish_unless_hand_cast(Nearby);
    },
    /// Burrowing, Submerge
    ///
    /// At the end of your turn, deal 1 damage to this site and you heal 1.
    OrmInfestor {
        keywords [Burrowing, Submerge];
        site_drain => &[
            Operand::DamageSite(1),
            Operand::GainLife(1, Recipient::Controller),
        ];
    },
    /// Tap → Deal 1 damage to target minion above or below an adjacent water site and pull that minion to this location.
    OrmundHarpooneers {
        encounter_rule => PullAcrossWater { damage: 1 };
    },
    /// Moves freely between land sites not occupied by other units.
    OutbackStrider {
        minion_passive => FreeUnoccupiedLandMovement;
    },
    /// Has +7 power while in your back row and no royalty is nearby.
    OverbearingBailiff {
        layers => Position(BackRowWithoutRoyalty(7));
    },
    /// Spellcaster, Ward
    PaladinsOfBazia {
        keywords [Spellcaster, Ward];
    },
    /// Airborne, Burrowing
    PalliburrieBats {
        keywords [Airborne, Burrowing];
    },
    /// Airborne, Lethal
    ///
    /// At the end of your turn, if you cast a non-fire spell this turn, untap Panorama Manticore.
    PanoramaManticore {
        keywords [Airborne, Lethal];
        end_turn_policy: turn(paragraph) => UntapIfCastNonFireSpell;
    },
    /// Airborne
    ///
    /// Whenever this enters another player's site, you may give them the Peace Offering. If you do, their units can't attack you on their next turn.
    PeaceOffering {
        keywords [Airborne];
        change_control => ChangeControl::MayGiveToHostForNextTurnTruce {
            other_controller: true,
        };
    },
    PenitentKnight = vanilla,
    /// Airborne, Movement +3, Voidwalk
    PeregrineApparition {
        keywords [Airborne, Movement(3), Voidwalk];
    },
    /// Charge
    PetrosianCavalry {
        keywords [Charge];
    },
    /// When Phantasmal Shade is struck, destroy it.
    PhantasmalShade {
        minion_passive => DestroyWhenStruck;
    },
    /// Movement +2, Voidwalk
    ///
    /// May carry an allied minion.
    PhantomSteed {
        keywords [Movement(2), Voidwalk];
        unit_transports => OneAlliedMinion;
    },
    /// Voidwalk
    ///
    /// Whenever Phase Assassin enters the void, he gains Stealth.
    PhaseAssassin {
        keywords [Voidwalk];
        minion_passive => GainStealthOnVoidEntry;
    },
    /// You control all minions with 1 or less power.
    PiedPiperOfHameln {
        grant: instruction => minions().power_at_most(1).control();
    },
    /// Deathrite → Reveal your next five spells, then summon all Grand Old Boars from among them to this site. Put the rest on the bottom in a random order.
    PigsOfTheSounder = from_text,
    /// Waterbound
    PirateShip {
        keywords [Waterbound];
    },
    /// Burrowing, Lethal
    PitVipers {
        keywords [Burrowing, Lethal];
    },
    /// Airborne
    ///
    /// Genesis → Steals a random spell from your opponent's hand until it leaves the realm.
    PithImp {
        keywords [Airborne];
        entry_choice => EntryChoice::StealRandomSpellUntilDeparture { opponent: true };
    },
    /// Lethal
    PlagueRat {
        keywords [Lethal];
    },
    /// Airborne
    PlumedPegasus {
        keywords [Airborne];
    },
    /// Can move as if the top and bottom edges of the realm were connected.
    PolarBears {
        minion_rule => WrapMovement {
            horizontal: false,
            allies_here: false,
        };
    },
    /// Allied units here can move as if the top and bottom edges of the realm were connected.
    PolarExplorers {
        minion_rule => WrapMovement {
            horizontal: false,
            allies_here: true,
        };
    },
    /// Deathrite → Each opponent discards a random card.
    Pookas {
        random_event => RandomEvent::DeathDiscard { opponent: true };
    },
    /// Lethal, Submerge
    PorcupinePufferfish {
        keywords [Lethal, Submerge];
    },
    /// Has 0 power unless adjacent to an Evil ally.
    ProfaneRevenant {
        zero_unless_adjacent: instruction => Adjacent::Evil;
    },
    /// Immobile
    ///
    /// Tap → Shoot a projectile. If it hits a unit, drag it to this location. Pudge may fight it when it arrives.
    PudgeButcher {
        keywords [Immobile];
        shot_trigger => DragOnHit { arrival: Fight };
    },
    /// Airborne
    ///
    /// Genesis → Gain control of all tapped minions here until Puppet Master leaves the realm.
    PuppetMaster {
        keywords [Airborne];
        change_control => ChangeControl::ControlHereWhilePresent { tapped_only: true };
    },
    /// Lance
    PurpleKnight {
        keywords [Lance(1)];
    },
    /// Submerge, Burrowing
    ///
    /// The subsurface of nearby sites can be attacked.
    PutridPresence {
        keywords [Submerge, Burrowing];
        minion_rule => AttackSubsurfaceNearby;
    },
    /// At the end of your turn, Quarrelsome Kobolds strike themselves or another target adjacent unit.
    QuarrelsomeKobolds {
        hook_end_of_turn => HookEndOfTurn::StrikeSelfOrAdjacent;
    },
    /// Once on your turn, Queen Guinevere may untap target allied minion.
    QueenGuinevere {
        unit_activated => UntapAlliedMinion.once_per_turn();
    },
    /// After an opponent draws a card, if they have more cards than you, you may draw a card.
    QueenOfMidland {
        encounter_rule => MayDrawWhenBehind;
    },
    /// Lethal, Stealth
    ///
    /// At the end of your turn, Questing Beast may take a step.
    QuestingBeast {
        keywords [Lethal, Stealth];
        hook_end_of_turn: paragraph => HookEndOfTurn::MayStep;
    },
    RaalDromedary = vanilla,
    /// Genesis & Deathrite → Search your top six spells. You may summon an Ordinary rat from among them to each other adjacent site. Put the rest at the bottom of your spellbook.
    RatKing {
        resolutions: instruction => DeployAdjacent {
            top: 6,
            eligible: ordinary_named(&["Rat", "Rats"]),
            also_on_death: true,
        };
    },
    /// Charge, Movement +1
    RavenousWerewolf {
        keywords [Charge, Movement(1)];
    },
    /// Nearby allied Giants have Charge.
    Rebecks {
        layers => Charge(NearbyAlliedGiants);
    },
    /// Charge, Lance
    RecklessSquire {
        keywords [Charge, Lance(1)];
    },
    /// Can't defend.
    ///
    /// May be cast from your cemetery.
    RecurringSpecter {
        intrinsic [CastFromCemetery, CantDefendEver];
    },
    /// Airborne
    ///
    /// At the end of your turn, each other unit here takes 1 damage.
    RedbreastRobin {
        keywords [Airborne];
        end_turn_area.scenario(
            "printed_damage::redbreast_robin_hits_other_units_at_its_location_through_shared_prevention"
        ).to(Subject::OtherUnitsHere) => 1;
    },
    /// Charge
    ///
    /// If Redcap Powries haven't attacked by the end of your turn, they die.
    RedcapPowries {
        keywords [Charge];
        turn_event => TurnEvent::EndDieUnlessAttacked {
            unless_fought: false,
        };
    },
    /// Genesis → Banish up to three cards from cemeteries. If any are Demons, this becomes one and gains +2 power permanently.
    RedmaneHyena {
        minion_trigger => GenesisBanishBecomeDemon { count: 3, power_bonus: 2 };
    },
    /// At the end of your turn, Regurgitator must either fill its empty belly by banishing a dead minion, or empty its full belly by shooting a projectile that deals damage equal to the eaten minion's power.
    Regurgitator {
        turn_choice => EndTurnEatOrShoot;
    },
    /// Your spellbook may include any number of Relentless Crowds.
    ///
    /// Has +1 power for each other Relentless Crowd nearby.
    RelentlessCrowd {
        unlimited_spells: paragraph => ();
        layers: paragraph => NearbyCopies(this::NAME, false);
    },
    /// Airborne
    ///
    /// Renatus Trueblood's strike damage against units heals you.
    RenatusTrueblood {
        keywords [Airborne];
        strike: instruction(paragraph) => StrikePolicy::HealControllerByDealtDamage;
    },
    /// Other Undead have +1 power.
    ///
    /// You control all Undead.
    ReturnedKing {
        grant: instruction(paragraph) => minions().other().filtered(Filter::Any(Undead)).gain_power(1);
        control_grant: instruction(paragraph) => minions().filtered(Filter::Any(Undead)).control();
    },
    /// Has 0 power unless adjacent to an allied Ward.
    ReveredRevenant {
        zero_unless_adjacent: instruction => Adjacent::Ward;
    },
    /// Other minions can't untap.
    RhittaGawrOfSnowdonia {
        unit_trait => UnitTrait::PreventMinionUntap {
            exclude_source: true,
        };
    },
    /// At the start of your turn, Boggart gains a random mutation until the end of turn: Airborne, Ranged, Lethal, or +3 power.
    RibbleBoggart {
        random_event => RandomEvent::StartMutation {
            airborne: true,
            ranged: true,
            lethal: true,
            power: 3,
        };
    },
    /// Airborne
    ///
    /// Genesis → Look at your topmost spell. You may put it on the bottom of your spellbook, then an opponent may exchange your top and bottommost spells. Draw a card.
    RiddleSphinx {
        keywords [Airborne];
        resolutions: instruction(paragraph) => Order(&[MayBottom, OpponentMayExchange, Draw(1)]);
    },
    /// Movement +1
    ///
    /// Takes no damage from Deserts.
    RimlandNomads {
        keywords [Movement(1)];
        prevent: paragraph => Unit(ImmuneToDeserts);
    },
    /// May be summoned to any site.
    RoamingMonster {
        minion_passive => SummonToAnySite;
    },
    /// Burrowing
    ///
    /// While Root Spider is burrowed, minions directly above it are disabled.
    RootSpider {
        keywords [Burrowing];
        layers: paragraph => DisableAboveWhenBurrowed;
    },
    /// Untaps after striking Undead.
    RowdyBoys {
        minion_passive => UntapAfterStrikingUndead;
    },
    /// If a nearby Avatar or royalty (King, Queen, Prince, or Princess) would take damage, Royal Bodyguard may take that damage instead.
    RoyalBodyguard {
        redirections => Redirect::to(Protected::AvatarOrRoyalty, Reach::Nearby).optional();
    },
    /// Charge
    ///
    /// Allies can move as if the top and bottom edges of the realm were connected. Other allies occupying sites there have +1 power.
    RulerOfThul {
        keywords [Charge];
        from_text;
    },
    /// Airborne
    ///
    /// Deathrite → Deal 3 damage to each unit here.
    SacredScarabs {
        keywords [Airborne];
        hook_deathrite: paragraph => Deathrite(DamageUnitsHere { amount: 3 });
    },
    /// Ward
    ///
    /// Deathrite → You may Ward this site.
    SacredStag {
        keywords [Ward];
        hook_deathrite: paragraph => Deathrite(WardHereSite);
    },
    /// Ward
    ///
    /// No minion is Evil, but all enter the realm tapped.
    SaintOfRedemption {
        keywords [Ward];
        layers: paragraph => RemoveEvil;
    },
    /// Submerge, Waterbound
    ///
    /// Other units at this site have "Tap → Roll a d20. On a 14+, banish Salmon of Knowledge and draw three spells."
    SalmonOfKnowledge {
        keywords [Submerge, Waterbound];
        random_event => RandomEvent::TapOtherHereD20 {
            minimum: 14,
            draw: 3,
        };
    },
    /// Burrowing, Landbound
    SandWorm {
        keywords [Burrowing, Landbound];
    },
    /// Charge
    ///
    /// May be cast to any site without enemies.
    SaracenRaiders {
        keywords [Charge];
        minion_passive => CastAnySiteWithoutEnemies;
    },
    /// May be cast to any site without enemies.
    SaracenScout {
        minion_passive => CastAnySiteWithoutEnemies;
    },
    /// If a nearby allied minion survives damage, fully heal it.
    Sawbones {
        minion_passive => HealNearbyAlliesSurvivingDamage;
    },
    /// Genesis → Conjure a broken artifact to this location.
    ScavengingFiend {
        encounter_rule => ConjureBrokenArtifact;
    },
    /// Nearby enemies permanently lose Stealth.
    ScentHounds {
        layers => Loss(NearbyEnemyStealth);
    },
    /// Whenever an allied Mortal dies on land, you may summon Scourge Zombies from your cemetery to its location, tapped.
    ScourgeZombies {
        resolutions: instruction => RiseOnAllyDeath { mortal_only: true, land_only: true, tapped: true };
    },
    /// Genesis → Tap target adjacent enemy minion and make it take a step away.
    Screamer {
        minion_entry => GenesisTapAdjacentEnemyStepAway;
    },
    /// Whenever Sea Raider attacks and kills an enemy, its controller discards their topmost spell. You may cast that spell once this turn, ignoring threshold.
    SeaRaider {
        plunder_rule => OnEnemyAttackKill { spells: 1 };
    },
    /// Submerge, Waterbound
    SeaSerpent {
        keywords [Submerge, Waterbound];
    },
    /// Spellcaster, Submerge
    SeaWitch {
        keywords [Spellcaster, Submerge];
    },
    /// Has +1 power for each Search Party in your cemetery.
    SearchParty {
        layers => BuriedCopies(this::NAME);
    },
    /// Avatars nearby have "Discard a card → Gain control of Seasoned Sellsword."
    SeasonedSellsword {
        change_control => ChangeControl::avatar_discard_to_control(Nearby);
    },
    /// Can only move themselves sideways.
    SedgeCrabs {
        minion_passive => RestrictSelf(Direction::Horizontal);
    },
    /// At the start of your turn, players draw a spell for each Faerie in the realm.
    SeelieCourt {
        start_turn_policy: turn => EachPlayerDrawPerFaerie;
    },
    /// Immediately heals from damage that doesn't kill it.
    SeirawanHydra {
        mortality => Mortality::HealSurvivingDamage { fully: true };
    },
    /// May be summoned as a basic copy of a nearby minion.
    SelfsameSimulacrum {
        entry_copy => NearbyMinion;
    },
    /// Airborne, Ward
    ///
    /// At the end of your turn, you may transfer a nearby Ward onto a nearby minion or site.
    Seraphim {
        keywords [Airborne, Ward];
        resolutions: instruction(paragraph) => OnTurn(
            End,
            MayTransferWard {
                reach: Nearby,
                include_sites: true,
            },
        );
    },
    SeravaTownsfolk = vanilla,
    /// May be cast under any site.
    ///
    /// Burrowing, Submerge
    SewerRats {
        keywords [Burrowing, Submerge];
        cast_rules: opening => under_any_site();
    },
    /// Disabled until an adjacent Spellcaster taps to release him.
    ShackledDemon {
        zone_plan => BindUntilSpellcaster { on_entry: true };
    },
    /// Lance
    ///
    /// Genesis → Tap target nearby enemy. It drops everything it's carrying.
    ShamelessSquire {
        keywords [Lance(1)];
        minion_entry: paragraph => GenesisTapNearbyEnemyDropAll;
    },
    /// Submerge
    ///
    /// Takes 1 less damage.
    Shellycoat {
        keywords [Submerge];
        prevent: paragraph => Unit(Reduce(1));
    },
    /// Ranged
    SherwoodHuntress {
        keywords [Ranged(1)];
    },
    /// Nearby allies take 1 less damage.
    ShieldMaidens {
        prevent => Unit(ReduceNearbyAllied(1));
    },
    /// Submerge, Voidwalk
    Shoggoth {
        keywords [Submerge, Voidwalk];
    },
    /// Once on your turn, Siege Giant may throw a weaker ally here through the air to a nearby location.
    SiegeGiant {
        encounter_rule => ThrowWeakerAllyOnce;
    },
    /// Airborne
    ///
    /// At the end of your turn, untap all allies here.
    SilverValkyries {
        keywords [Airborne];
        from_text;
    },
    /// Genesis -> Target adjacent site is silenced and provides no threshold while Sinterfee is in the realm.
    Sinterfee {
        minion_entry => GenesisSilenceAdjacentSite;
    },
    /// Stealth, Movement +1
    /// Whenever another ally attacks an enemy adjacent to Sir Agravaine, he strikes that enemy afterwards without losing Stealth.
    SirAgravaine {
        keywords [Stealth, Movement(1)];
        encounter_rule => StrikeAfterAdjacentAttack;
    },
    /// Lance
    ///
    /// Whenever Sir Balin strikes an Avatar, destroy that Avatar's site then burrow other minions and artifacts there.
    SirBalin {
        keywords [Lance(1)];
        encounter_rule => DestroySiteAndBurrowOnAvatarStrike;
    },
    /// If Sir Bedivere is carrying an artifact at the start of your turn, draw a card.
    SirBedivere {
        turn_event => TurnEvent::StartDrawIfEquipped { cards: 1 };
    },
    /// Ranged 2
    ///
    /// Enemies lose Stealth.
    SirBorsTheYounger {
        keywords [Ranged(2)];
        layers: paragraph => Loss(RealmEnemyStealth);
    },
    /// Lance
    ///
    /// Untaps at the end of your turn.
    SirGaheris {
        keywords [Lance(1)];
        from_text;
    },
    /// Sir Galahad's strike damage against units heals you.
    ///
    /// Nearby allies take no damage from Demons, Spirits, and Undead.
    SirGalahad {
        strike: instruction(paragraph) => StrikePolicy::HealControllerByDealtDamage;
        prevent: paragraph => Unit(NearbyAlliesImmuneToUnits { source: Tribes, faeries_only: false });
    },
    /// (A)(W) — Reveal from hand → Transform an allied Mortal into Sir Gareth.
    SirGareth {
        minion_trigger => RevealTransformAlliedMortal;
    },
    /// Sir Gawain takes damage for other adjacent allies. If he dies from damage taken this way, draw a card.
    SirGawain {
        redirections: first_sentence => Redirect::to(Protected::Ally, Reach::Adjacent);
    },
    /// Has +3 power during enemy turns.
    SirIronside {
        minion_passive => OpponentTurnPowerBonus { bonus: 3 };
    },
    /// Whenever Sir Kay targets a weaker minion, he untaps.
    SirKay {
        strike: instruction => StrikePolicy::UntapAgainstWeaker;
    },
    /// Deathrite → Strike each nearby enemy.
    SirLamorak {
        hook_deathrite => Deathrite(StrikeEachNearbyEnemy);
    },
    /// Lance
    ///
    /// The first time Sir Lancelot fights each turn, untap him.
    SirLancelot {
        keywords [Lance(1)];
        minion_passive => UntapOnFirstFightEachTurn;
    },
    /// Genesis & Deathrite → Kill target adjacent enemy minion.
    SirMordred {
        hook_deathrite => GenesisAndDeathrite(KillAdjacentEnemyMinion);
    },
    /// Genesis → Summon two Foot Soldier tokens here.
    ///
    /// Enemy projectiles can't enter here.
    SirMorien {
        unit_genesis: paragraph => SummonTokenHere {
            token: GenesisTokenSpec::FootSoldier,
            count: 2,
        };
        minion_passive => GenesisSummonAndBlockProjectiles;
    },
    /// Submerge
    ///
    /// Moves freely between water locations.
    SirPelleas {
        keywords [Submerge];
        minion_passive => FreeWaterMovement;
    },
    /// Charge, Lance
    ///
    /// Whenever Sir Pellinore kills the strongest enemy minion, draw a card.
    SirPellinore {
        keywords [Charge, Lance(1)];
        encounter_rule => DrawOnStrongestKill;
    },
    /// Genesis → An opponent chooses a site.
    ///
    /// When Sir Perceval enters that site, draw a card, then reactivate his Genesis ability.
    SirPerceval {
        encounter_rule => QuestSite {
            opponent_chooses: true,
        };
    },
    /// Lance, Lethal
    ///
    /// Nearby allies are immune to Lethal.
    SirPriamus {
        keywords [Lance(1), Lethal];
        prevent: paragraph => ProtectAlliesFromLethal;
    },
    /// May be carried by any Beast.
    ///
    /// Deathrite → Return to hand.
    SirTomThumb {
        carried_by_beast: paragraph => ();
        hook_deathrite: paragraph => Deathrite(ReturnSelfToHand);
    },
    /// Once on your turn, Sir Tristan may tap target nearby enemy minion. That enemy doesn't untap the next time it would.
    SirTristan {
        unit_activated => TapNearbyEnemySkipUntap.once_per_turn();
    },
    /// Lance. Genesis → Choose an allied Beast.
    ///
    /// Sir Yvain and his Beast companion have +2 power while adjacent to each other.
    SirYvain {
        keywords [Lance(1)];
        encounter_rule => BeastCompanion { adjacent_power: 2 };
    },
    /// Takes no damage from Demon, Spirit, or Undead minions.
    SirianTemplar {
        prevent => Unit(ImmuneToUnits(Tribes));
    },
    /// Lethal
    SiroccoScorpions {
        keywords [Lethal];
    },
    /// Ward
    ///
    /// Other nearby minions are silenced.
    SisterStefánia {
        keywords [Ward];
        layers => SilenceOthersByTimestamp;
    },
    /// Spellcaster
    ///
    /// Genesis → Discard a spell. Draw a spell.
    SistersOfAvalon {
        keywords [Spellcaster];
        minion_entry: paragraph => GenesisDiscardSpellDrawSpell;
    },
    /// Other nearby minions are silenced.
    SistersOfSilence {
        layers => SilenceOthersByTimestamp;
    },
    /// Can't move to defend.
    Skeleton with token().frame(Air).tribe("Undead") {
        intrinsic [CantDefend];
    },
    /// Spellcaster
    ///
    /// Genesis → May cast an Ordinary magic from a cemetery, banishing it afterward.
    SkeletonMage {
        keywords [Spellcaster];
        entry_choice => EntryChoice::CastOrdinaryMagicAndBanish {
            either_cemetery: true,
        };
    },
    /// Ranged
    ///
    /// During basic movement, Skirmishers of Mu may perform a ranged strike from any location along their path.
    SkirmishersOfMu {
        keywords [Ranged(1)];
        interaction => Interaction::RangedDuringBasicMove {
            include_origin: true,
        };
    },
    /// Airborne
    ///
    /// All other minions lose Airborne.
    SkyBaron {
        keywords [Airborne];
        layers: paragraph => GroundOthers;
    },
    /// Submerge
    ///
    /// (3) → Transform an ally with Submerge into Slimy Mutants from your hand.
    SlimyMutants {
        keywords [Submerge];
        minion_entry: paragraph => TransformAllyWithSubmerge { mana_cost: 3 };
    },
    /// Airborne, Ranged
    ///
    /// Takes no damage from units with 4 or more power.
    SlingPixies {
        keywords [Airborne, Ranged(1)];
        prevent: paragraph => Unit(ImmuneToUnits(PowerAtLeast(4)));
    },
    /// Genesis → Sacrifice a minion or Slobbermaw deals 4 damage to you.
    Slobbermaw {
        minion_entry => GenesisSacrificeMinionOrDamage { damage: 4 };
    },
    /// Genesis → Fall asleep. Slumbering Giantess is disabled until hurt.
    SlumberingGiantess {
        unit_genesis => FallAsleep;
    },
    /// Gains Stealth at the end of your turn.
    SlyFox = from_text,
    /// Movement +1
    Snallygaster {
        keywords [Movement(1)];
    },
    /// Stealth
    ///
    /// Tap → Steal an artifact out of the hands of another target unit here, and stay Stealthed.
    SneakThief {
        keywords [Stealth];
        encounter_rule => StealWithoutBreakingStealth;
    },
    SnowLeopard = vanilla,
    /// Once on your turn, Spearmarshal may acquire a Lance token.
    Spearmarshal {
        unit_activated => AcquireLanceToken.once_per_turn();
    },
    /// Voidwalk
    SpectralStalker {
        keywords [Voidwalk];
    },
    /// If Spire Lich is atop a Tower, it has +2 power, Ranged, and Spellcaster.
    SpireLich {
        layers => Position(AtopTower(2));
    },
    /// Deathrite → Reveal your next five spells, then summon all Pigs of the Sounder from among them to this site. Put the rest on the bottom in a random order.
    Squeakers = from_text,
    /// Whenever another nearby minion dies, Squirming Mass permanently gains its power.
    SquirmingMass {
        minion_rule => GainDeadMinionPower;
    },
    /// Charge
    ///
    /// May carry any number of minions.
    Stagecoach {
        keywords [Charge];
        unit_transports => AnyMinions;
    },
    /// Genesis → Draw a spell for each minion in the void.
    Stargazer {
        genesis_counted_draw => Draw::SpellPerVoidMinion;
    },
    /// Genesis → Each other unit here takes 1 damage.
    StaticServant {
        unit_genesis => DamageOtherUnits {
            area: UnitAreaSpec::Here,
            amount: 1,
        };
    },
    /// Genesis → Banish up to three minions from one cemetery to stitch together. This Abomination has their combined power, but each part may be damaged and destroyed separately.
    StitchedAbomination {
        entry_choice => EntryChoice::StitchFromOneCemetery { limit: 3 };
    },
    /// Other minions at rest at adjacent locations are disabled.
    StoneGazeGorgons {
        minion_passive => DisableAdjacentRestingMinions;
    },
    /// Airborne
    ///
    /// Whenever an enemy casts magic, Sturmgeist steps closer then strikes it if adjacent.
    Sturmgeist {
        keywords [Airborne];
        cast_reaction => CastReaction::EnemyMagicApproachStrike {
            diagonal_strike: false,
        };
    },
    /// Ranged
    ///
    /// Whenever Stygian Archers kill an enemy, summon a Skeleton token where it died.
    StygianArchers {
        keywords [Ranged(1)];
        minion_entry: paragraph => SummonSkeletonOnKill;
    },
    /// Airborne
    ///
    /// At the end of your turn, untap another nearby ally.
    SugarplumPixies {
        keywords [Airborne];
        hook_end_of_turn: paragraph => HookEndOfTurn::UntapOtherAlly { scope: EndTurnScope::Nearby };
    },
    /// At the end of your turn, if no enemies are nearby, this gains Stealth.
    SurvivorsOfSerava = from_text,
    SwampBuffalo = vanilla,
    /// Airborne, Submerge
    SwanMaidens {
        keywords [Airborne, Submerge];
    },
    /// Genesis → Give another nearby allied minion Stealth.
    SwindlerTroupe {
        entry_choice => EntryChoice::StealthNearbyAlly {
            optional: false,
            other_only: true,
        };
    },
    /// Movement +1
    ///
    /// Enemy Avatars within Swiven Scout's range of motion play with their hands revealed.
    SwivenScout {
        keywords [Movement(1)];
        encounter_rule => RevealHandInMovementRange;
    },
    /// Can't be moved by force.
    ///
    /// Has +1 power for each adjacent site.
    TalamhDreig {
        intrinsic [Immovable];
        layers: closing => Terrain(AdjacentSites);
    },
    /// Airborne, Spellcaster, Can't defend
    Tawny with token().frame(Air) {
        intrinsic [CantDefendEver];
        keywords [Airborne, Spellcaster];
    },
    /// Genesis → On your opponent's next turn, their spells cost (1) more.
    TaxCollector {
        minion_entry => GenesisTaxOpponentSpells { amount: 1 };
    },
    TenTonneSlug = vanilla,
    /// Lance, Lance, Lance, Immobile
    ThanklessSquire {
        keywords [Lance(3), Immobile];
    },
    /// Burrowing, Submerge, Voidwalk
    ///
    /// Can't be banished, destroyed, or modified.
    TheDoomOfDilmun {
        keywords [Burrowing, Submerge, Voidwalk];
        layers => Unmodifiable;
        minion_passive => ImmuneToBanishDestroyModify;
    },
    /// Airborne, Spellcaster
    ///
    /// Nearby allied Faeries take no damage from units with 4 or more power.
    TheFaerieQueene {
        keywords [Airborne, Spellcaster];
        prevent: paragraph => Unit(NearbyAlliesImmuneToUnits { source: PowerAtLeast(4), faeries_only: true });
    },
    /// Whenever an enemy minion can attack The Green Knight, it must.
    ///
    /// Deathrite → Strike target nearby enemy.
    TheGreenKnight {
        minion_trigger: paragraph => CompelEnemyAttack;
        minion_deathrite => DeathriteStrikeNearbyEnemy;
    },
    /// Airborne, Burrowing
    ///
    /// Must be cast burrowed, but may be cast from the cemetery.
    TheHexhamHaunts {
        intrinsic [CastFromCemetery, SummonUnderground];
        keywords [Airborne, Burrowing];
    },
    /// When an opponent can see this card in your hand or spellbook, you may summon it.
    ///
    /// Genesis → Target opponent reveals their hand. You may banish a card from it.
    TheInquisition {
        reveal_genesis => RevealGenesis::RevealOpponentHand { may_banish: true };
        summon_when_seen => SightTrigger::OpponentSees {
            hand: true,
            book: true,
        };
    },
    /// Spellcaster, Submerge
    ///
    /// Genesis → You may summon a Mortal or artifact from your cemetery to Lady of the Lake's location. If you do, shuffle her into her owner's spellbook.
    TheLadyOfTheLake {
        keywords [Spellcaster, Submerge];
        encounter_rule => RaiseMortalOrArtifactThenShuffleSelf;
    },
    /// Voidwalk. Must be cast to a corner.
    ///
    /// Deathrite → Return to hand.
    TheNinthLegion {
        keywords [Voidwalk];
        cast_rules: opening => corner();
    },
    /// Airborne
    ///
    /// Other nearby Spirits and Faeries have Charge.
    TheWildHunt {
        keywords [Airborne];
        layers: paragraph => Charge(OtherNearbySpiritsAndFaeries);
    },
    /// Airborne
    ///
    /// May pick up carried artifacts with cost (1) or less.
    ThievingMagpie {
        intrinsic [StealsCarried];
        keywords [Airborne];
        equipment_permission => EquipmentPermission::PickUpCarried { maximum_cost: 1 };
    },
    /// Genesis → Disabled for three of your turns. Can't be targeted or damaged by magic until the ice melts.
    ThingInTheIce {
        intrinsic [MagicProtected];
        encounter_rule => Frozen { turns: 3 };
    },
    /// Deathrite → Summon a Ghoul from your collection to this site. It has "Deathrite → Summon a Skeleton token to this site."
    ThoseWhoLinger {
        resolutions: instruction => FromCollectionOnDeath { summon: Summoned::Ghoul, death_token: Summoned::Skeleton };
    },
    /// Charge
    ///
    /// Once on your turn, Thundering Giant may teleport to another nearby location. Tap all other units there on arrival.
    ThunderingGiant {
        keywords [Charge];
        unit_activated: paragraph => TeleportNearbyAndTapOthers.once_per_turn();
    },
    /// Submerge
    ///
    /// This site is flooded. It is a water site.
    TideNaiads {
        keywords [Submerge];
        minion_passive => FloodOccupiedSite;
    },
    /// Airborne
    ///
    /// At the start of your turn, tap target nearby enemy.
    ToothFaeries {
        keywords [Airborne];
        start_turn_policy: turn(paragraph) => TapNearbyEnemy;
    },
    /// Genesis → Return target adjacent Evil minion to its owner's hand.
    TownPriest {
        minion_entry => GenesisBounceAdjacentEvilMinion;
    },
    /// Units nearby take no damage from Magic spells.
    TragedyWorrywart {
        prevent => Unit(NearbyImmuneToMagic);
    },
    /// Tap → Tringh Constrictor may take a step, then it constricts target minion here and carries it disabled. The next time Tringh Constrictor would untap, it instead kills that minion if it's still constricted.
    TringhConstrictor {
        interaction => Interaction::ConstrictUntilUntapKill { may_step: true };
    },
    /// The first time Tuft Turtles would take damage each turn, prevent that damage.
    TuftedTurtles {
        prevent => Unit(PreventFirstDamageEachTurn);
    },
    /// Whenever Tvinnax Berserker can attack a unit, he must.
    ///
    /// Untap Tvinnax Berserker whenever he attacks and kills an enemy minion.
    TvinnaxBerserker {
        minion_trigger: paragraph => MustAttackUnit;
        minion_entry: paragraph => UntapOnAttackKill;
    },
    /// Airborne, Voidwalk
    ///
    /// Genesis → Summon each other dead Voidwalk minion to a nearby site or void.
    UltimateHorror {
        keywords [Airborne, Voidwalk];
        encounter_rule => RaiseNearbyVoidwalkers;
    },
    /// Burrowing
    ///
    /// Allies can't enter this site.
    Undesirables {
        keywords [Burrowing];
        minion_rule => BlockAlliedEntry;
    },
    /// Submerge
    ///
    /// At the start of your turn, if Unland Angler is submerged, force each enemy minion atop adjacent sites to take a step toward this one.
    UnlandAngler {
        keywords [Submerge];
        resolutions: instruction(paragraph) => OnTurn(
            Start,
            PullAdjacentEnemies {
                require_submerged: true,
            },
        );
    },
    /// Submerge
    ///
    /// Whenever Unland Eel submerges, it may drag another minion here down with it.
    UnlandEel {
        keywords [Submerge];
        movement: paragraph => DragOnSubmerge;
    },
    /// At the start of your turn, players discard a spell for each Faerie in the realm.
    UnseelieCourt {
        start_turn_policy: turn => EachPlayerDiscardPerFaerie;
    },
    /// Airborne
    ///
    /// Vampire Bats' strike damage against units heals you.
    VampireBats {
        keywords [Airborne];
        strike: instruction(paragraph) => StrikePolicy::HealControllerByDealtDamage;
    },
    /// Genesis → Destroy a random artifact.
    VandalImp {
        genesis_operand => &Operand::DestroyRandomArtifact;
    },
    /// Vanguard Knights have +2 power if they alone are the furthest forward of your units.
    VanguardKnights {
        layers => Position(FurthestForward(2));
    },
    /// Voidwalk
    ///
    /// Whenever Varistus enters a void location, he kills all enemies there.
    VaristusTheEvictor {
        keywords [Voidwalk];
        minion_passive => KillEnemiesOnVoidEntry;
    },
    /// Submerge
    ///
    /// At the end of your turn, you may submerge all minions and artifacts here.
    VatnDraconis {
        keywords [Submerge];
        hook_end_of_turn: paragraph => HookEndOfTurn::MaySubmerge { scope: EndTurnScope::Here };
    },
    /// As an additional cost to cast this, you may banish a dead Knight, Sir, or Dame. If you do, Vengeful Heir is summoned as a copy of that minion.
    VengefulHeir {
        payments => offer(&[EitherCemetery], KnightSirOrDame, Banish).copy();
    },
    /// Lance
    VerdantKnight {
        keywords [Lance(1)];
    },
    /// Airborne
    ///
    /// Once on your turn, may fly to a wounded minion.
    VesperSwarm {
        keywords [Airborne];
        unit_activated: paragraph => FlyToWoundedMinion.once_per_turn();
    },
    /// Tap → Deal 2 damage to each unit at target adjacent location.
    Vikings {
        unit_rule_abilities => UnitRuleAbilitySpec::tap_location_damage(Adjacent, 2);
    },
    /// Genesis → May deal 2 damage to target adjacent unit.
    VileImp {
        minion_trigger => GenesisMayDamageAdjacent { damage: 2 };
    },
    /// Genesis → Ward an allied minion.
    VirginInPrayer {
        prompted_genesis => select(Anywhere, Choose(AlliedMinion), Ward);
    },
    /// Vivien has the other printed abilities of all Avatars and Spellcasters in the realm, wherever she is.
    VivienTheEnchantress {
        borrowing => PrintedInRealm {
            avatars: true,
            spellcasters: true,
        };
    },
    /// Voidwalk
    ///
    /// ① → Gain +1 power this turn.
    VrilRevenant {
        keywords [Voidwalk];
        unit_activated: paragraph => PayManaGainTempPower { mana_cost: 1, bonus: 1 }.activated();
    },
    /// Charge, May carry an ally.
    WarHorse {
        keywords [Charge];
        from_text;
    },
    /// Whenever Wayfaring Pilgrim enters each corner of the realm for the first time, you may draw a card.
    WayfaringPilgrim {
        minion_passive => DrawOnFirstCornerEntry;
    },
    /// Must be cast to an allied site occupied by an enemy.
    WeatheredTrunks {
        minion_passive => CastAlliedSiteWithEnemy;
    },
    /// Airborne, Lance
    WeightlessSquire {
        keywords [Airborne, Lance(1)];
    },
    /// Other minions and locations nearby can't be attacked.
    WhiteHart {
        minion_rule => PreventNearbyAttacks {
            minions: true,
            locations: true,
        };
    },
    /// Costs (2) less to cast if you have less life than each opponent.
    WhiteKnight {
        minion_passive => LifeCompareCastDiscount { discount: 2, more_life: false };
    },
    /// Spellcaster
    ///
    /// Other nearby minions have -2 power.
    WickedWitch {
        keywords [Spellcaster];
        grant: instruction(paragraph) => nearby().other().minions().gain_power(-2);
    },
    WildBoars = vanilla,
    /// Charge
    WildFanatic {
        keywords [Charge];
    },
    /// Sacrifice → Untap an adjacent Evil ally.
    WillingTribute {
        unit_activated => SacrificeUntapAdjacentEvilAlly.activated();
    },
    /// Voidwalk
    ///
    /// Whenever Wills-o’-the-Wisp are attacked, they may teleport to another nearby location or void to evade the attack.
    WillsOTheWisp {
        keywords [Voidwalk];
        battle_rule => TeleportWhenAttackedNearby;
    },
    /// Airborne, Air Spellcaster
    ///
    /// After Wind Sylph casts a Magic spell, she may push a unit here one step.
    WindSylph {
        keywords [Airborne, ElementalSpellcaster(&[Air])];
        resolutions: instruction(paragraph) => MayPushHereAfterMagic { include_caster: true, allow_void: false };
    },
    /// Stealth
    ///
    /// Whenever a minion is summoned nearby, tap it.
    WinterNymph {
        keywords [Stealth];
        minion_entry: paragraph => TapNearbySummon;
    },
    /// Airborne
    ///
    /// Whenever a weaker allied minion here is attacked, you may return it to its owner's hand.
    WitherwingHero {
        keywords [Airborne];
        resolutions: instruction(paragraph) => MayReturnAttackedAllyHere { weaker_only: true, other: true };
    },
    /// Has +1 power for each of your dead Beasts.
    Wolpertinger {
        minion_passive => PowerPerDeadBeast { per_beast: 1 };
    },
    /// Genesis → Strike each enemy here.
    WraetannisTitan {
        unit_genesis => StrikeEachEnemyHere;
    },
    /// Airborne
    Wyvern {
        keywords [Airborne];
    },
    /// Airborne
    ///
    /// At the end of your turn, you may choose three of your dead minions. Banish two to return the remaining one to hand.
    XeraphineKonrul {
        keywords [Airborne];
        minion_trigger: paragraph => EndTurnBanishTwoReturnOneFromThree;
    },
    /// Lance
    YellowKnight {
        keywords [Lance(1)];
    },
    /// Occupies all locations safely.
    ///
    /// Is banished without five voids.
    ///
    /// Ignores the abilities of sites.
    YogSothoth {
        permanent_rule => OccupyAll {
            minimum_voids: 5,
            ignore_sites: true,
        };
    },
    /// Discard a water site → Untap Yokai Kappas. Use only once per turn.
    YokaiKappas {
        unit_activated => DiscardWaterSiteUntapSelf.once_per_turn();
    },
    /// Genesis → Summon two Ghouls from your collection here. They can't die while nearby.
    YoungMasterDamion {
        minion_entry => GenesisSummonUndyingGhouls { count: 2 };
    },
    /// Ranged
    ///
    /// Takes no damage from ranged strikes.
    YourkeCrossbowmen {
        keywords [Ranged(1)];
        prevent: paragraph => Unit(ImmuneToUnits(RangedStrike));
    },
    /// Airborne, Movement +2
    ///
    /// May carry any number of allied minions.
    ZephyranneAirship {
        keywords [Airborne, Movement(2)];
        unit_transports => AlliedMinions;
    },
    /// Ward, Airborne while Warded
    ZeppelinOfZealots {
        keywords [Ward];
        minion_passive => AirborneWhileWarded;
    },
    /// (4), Sacrifice a Skeleton token → Summon Zombie Bruiser from your cemetery there.
    ZombieBruiser {
        minion_condition => SacrificeSkeletonToSummonFromCemetery { mana_cost: 4, use_skeleton_region: true };
    },
    /// Can't move to defend.
    ZombieHorde {
        intrinsic [CantDefend];
    },
    /// Älvalinne Dryads provide ①.
    ÄlvalinneDryads {
        mana => Income::Controller(1);
    },
    /// Ranged 3, Stealth
    ///
    /// Lethal while Stealthed.
    TheWhiteDeath {
        keywords [Ranged(3), Stealth];
        conditional_keywords: instruction(paragraph).when(Condition::Stealthed) => Keyword::Lethal;
    },
    /// Stealth
    ///
    /// Break Stealth → Destroy all artifacts and disabled minions nearby.
    AriaWraith {
        keywords [Stealth];
        unit_activated: paragraph => BreakStealthDestroyNearby { artifacts: true, disabled_minions: true }.activated();
    },
    /// Earth and Fire Spellcaster
    ///
    /// Genesis → Deal 2 damage to target adjacent unit.
    LavaElemental {
        keywords [ElementalSpellcaster(&[Earth, Fire])];
        resolutions: instruction(paragraph) => target(Adjacent, AnyUnit, Damage(2));
    },
    /// Air and Water Spellcaster
    ///
    /// Genesis → Disable target adjacent unit until your next turn.
    FrostElemental {
        keywords [ElementalSpellcaster(&[Air, Water])];
        prompted_genesis: paragraph => select(Adjacent, Target(AnyUnit), Disable);
    },
    /// Stealth
    ///
    /// Can and must be cast to any location without allies nearby.
    LoneWolf {
        keywords [Stealth];
        cast_rules: paragraph => any_site().without(Nearby, Ally);
    },
    /// Movement +3
    NamiraCheetah {
        keywords [Movement(3)];
    },
    /// Tap → Dyrodor swings its tail left to right, dealing damage to each unit at affected locations: 4 to the location on its left, 3 to the location above-left, 2 to the location above, and 1 to the location above-right (relative to Dyrodor's controller).
    SouthpawDyrodor {
        unit_activated => TapFacingGrid {
            grid: grid! {
                3 2 1;
                4 @ .;
            },
        }.activated();
    },
    /// Burrowing
    ///
    /// Whenever an enemy enters the surface of a nearby allied site, if the Serpent is underground, it may unburrow there.
    PassPlugSerpent {
        keywords [Burrowing];
        special_action => SpecialAction::MayUnburrowOnEnemyEntry { allied_site: true };
    },
    /// Charge, Stealth
    SnapjawRaptor {
        keywords [Charge, Stealth];
    },
    /// Stealth
    ///
    /// Edges of the realm can't be connected, crossed, or shifted.
    FlatRealmSociety {
        keywords [Stealth];
        edge_rule => Forbid {
            crossing: true,
            shifting: true,
        };
    },
    /// Tap, Banish a dead minion → Target a location up to three steps away. Each unit there takes 2 damage.
    StiffPitchWitch {
        unit_activated => TapBanishDeadMinionDamageLocation { range: 3, damage: 2 }.activated();
    },
    /// Genesis → Play a site from the top of your atlas to an adjacent Rubble.
    EmberleafDryad {
        genesis_zone => GenesisPlayTopSiteToAdjacentRubble;
    },
    /// Stealth, Can't be disabled
    ///
    /// (1), Banish this from your cemetery → An ally gains "Stealth, Can't be disabled."
    ArcticFox {
        keywords [Stealth];
        entry_constraint: opening => ImmuneToDisable;
        special_action => SpecialAction::BanishFromCemeteryForStealthAndDisableImmunity { mana: 1 };
    },
    /// Stealth, Outerbound
    AYetiSoShy {
        keywords [Stealth];
        entry_constraint => Outerbound;
    },
    /// (W)(W) — You may pay the difference in cost to transform a Mortal or Bear into Bearserker from hand, untapped.
    Bearserker {
        special_action => SpecialAction::TransformMortalOrBearFromHand {
            water: 2,
            untap: true,
        };
    },
    /// Movement +1
    ///
    /// Takes no damage while attacking.
    DustDevil {
        keywords [Movement(1)];
        combat: paragraph => NoDamageWhileAttacking;
    },
    /// Once on your turn, may just for fun, shoot a projectile that deals damage 1.
    FlametongueNewt {
        aim => OncePerTurn.projectile(1);
    },
    /// Charge
    ///
    /// Genesis → Cover nearby sites with silencing snow until your next turn.
    FullTiltGoliaths {
        keywords [Charge];
        unit_genesis: paragraph => CoverNearbySitesWithSilencingSnow;
    },
    /// Untaps the first time they take damage each turn.
    GnarledLaborers {
        minion_rule => UntapOnFirstDamage;
    },
    /// Ranged
    ///
    /// Genesis → Target an adjacent location. Each minion there takes 1 damage and is disabled until your next turn.
    Hailstriker {
        keywords [Ranged(1)];
        prompted_genesis: paragraph => AdjacentArea {
            damage: 1,
            disable: true,
        };
    },
    /// At the end of your turn, freeze this site and other minions here. They're disabled until the Legion leaves the realm.
    HibernalLegion {
        turn_choice => EndTurnFreezeHere;
    },
    /// Nearby allies are Protected from sites.
    HighgateGuide {
        minion_rule => ProtectAlliesFromSites { nearby: true };
    },
    /// Occupies all outer locations safely, and can't be modified.
    Jormungand {
        layers => Unmodifiable;
        body_shape.companion() => BodyShape::OuterRing;
    },
    /// Airborne, Submerge
    ///
    /// Can move as if the opposite edges of the realm were connected.
    JussiPuffins {
        keywords [Airborne, Submerge];
        minion_rule => WrapMovement {
            horizontal: true,
            allies_here: false,
        };
    },
    /// Genesis → Sacrifice this site to deal damage to each other unit at affected sites:
    KingKrakalak {
        burst => Burst::SacrificeSiteOnEntry {
            grid: grid! {
                3  3  3;
                3 [5] 3;
                3  3  3;
            },
        };
    },
    /// Burrowing
    ///
    /// Has +1 power for each site in their span of land.
    Myrmidons {
        keywords [Burrowing];
        layers: paragraph => Terrain(SpanOfLand);
    },
    /// Has Charge if there are Bears or sites in your cemetery.
    Nanurluk {
        conditional_keywords: instruction.when(Condition::BearOrSiteInCemetery) => Keyword::Charge;
    },
    /// Genesis → Play or draw a site.
    ReedCordMeasurer {
        genesis_zone => GenesisPlayOrDrawSite;
    },
    /// Spellcaster
    ///
    /// Genesis → Draws his own spell, which only he can cast.
    Runeling {
        keywords [Spellcaster];
        turn_choice: paragraph => GenesisDrawPrivateSpell;
    },
    /// Ranged
    ///
    /// May shoot across the top and bottom edges of the realm.
    SissiMarksmen {
        keywords [Ranged(1)];
        minion_rule => WrapVerticalShots;
    },
    /// Whenever the Slug leaves a site, it deals 2 damage to units there.
    SlagSlug {
        minion_rule => DamageOnDeparture { amount: 2 };
    },
    /// While attacking, the Mammoth's excess damage is dealt to its site.
    StompingMammoth {
        minion_passive => AttackExcessDamageToSite;
    },
    /// Once per game → Throw a projectile that deals 1 damage.
    SunspearTribe {
        aim => OncePerGame.projectile(1);
    },
    /// Once on your turn, may move to an adjacent water site.
    SwealandLongship {
        unit_rule_abilities => MoveToAdjacentWaterSite.once_per_turn();
    },
    /// At the end of your turn, strike target adjacent minion for D6 damage.
    TusslinTrolls {
        minion_entry => EndTurnStrikeAdjacent;
    },
    /// You may sacrifice treasures, to lighten their due. Save two mana for each, Why not give up a few?
    KrampusCrew {
        payments => offer(&[Artifacts], CarriedTreasure, Sacrifice).less(2).limit(4);
    },
    /// Genesis → Takes five steps of your opponent's choice, leaving a trail of Treasure tokens behind.
    LootGoblin {
        permanent_rule => OpponentStepsLeavingTreasure { steps: 5 };
    },
    /// Genesis → Conjure a Treasure token atop an enemy site.
    Pirates {
        permanent_rule => ConjureTreasureOnEnemySite;
    },
    /// Genesis → If you've summoned Sindbad before, conjure five Treasure tokens here.
    ///
    /// Deathrite → Sindbad escapes to his owner's spellbook. Shuffle it.
    Sindbad {
        permanent_rule => TreasureOnResummon {
            count: 5,
            escape_on_death: true,
        };
    },
    FootSoldier = vanilla,
    /// Airborne, Voidwalk
    Spirit {
        keywords [Airborne, Voidwalk];
    },
}
