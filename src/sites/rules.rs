use crate::cards::{CardId, Element, Rarity};
use crate::generated_rule_permissions::WallRule;
use crate::effects::{HookKind, TraceHit, lose_avatar_life, lose_life_to_site, summon_token};
use crate::grid::{
    Border, CardinalDirection, GRID_H, NUM_SQUARES, Region, adjacent_mask, bit, nearby_mask, sq_of,
    xy_of,
};
use crate::stackvec::StackVec;
use crate::state::{Aura, GameState, PlayerId, Site};

/// Resource clauses are classified at catalogue generation. Dynamic conditions
/// read the current controller and board each time resources are queried.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SiteIncome {
    Standard,
    BackRow,
    AdjacentVoid,
    Shared,
    SharedWithWater,
    UniqueEnemyDead,
}

/// Whether a site can't be modified, by its own text or because Bluecap Knockers
/// are there. Terrain and silence depend on this, so it reads the minion's own
/// card and never the terrain.
pub(crate) fn site_is_fixed(state: &GameState, site: &Site) -> bool {
    site.card.immutable_site() || state.units.iter().any(|unit| {
        unit.card.protects_own_site() && !unit.silenced && !unit.is_disabled()
            && crate::ecs::geometry::occupied_sites(state, unit) & bit(site.sq) != 0
    })
}

pub(crate) fn top_border(site: &Site) -> CardinalDirection {
    if site.controller == 0 {
        CardinalDirection::North
    } else {
        CardinalDirection::South
    }
}

pub(crate) fn uses_border_placement(card: CardId) -> bool {
    card.wall_rule().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SingleSitePlacement {
    EliteOrUniqueSite,
    OrdinaryOrExceptionalSite,
    EmptyVoid,
    NearbySite,
    AnySite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartDestroyAura {
    SurfaceMinionsAndSites,
    AllAndArtifacts,
    DestroyFloodSubmerge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuraFieldRule {
    AlliedEarthBuff,
    AlliedFireBuff,
    AlliedEvilBuff,
    SummonAnyMinion,
    MidsummerFaerieMortal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteStaticRule {
    HalveHealing,
    EqualizeEarthFire,
    EqualizeAirWater,
    EvilNoPowerHere,
    KillBelowNearby,
    CastMinionDiscountOne,
    CastKnightNoThreshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteGenesisRule {
    HealNearbyAvatars3,
    BanishDeadMinionsHeal,
    BanishCemeteriesIfThreeDeadMinions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaterAuraRule {
    AtlanteanFate,
    Flood,
    Drought,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteBoardRule {
    SilenceNearbyOtherSites,
    SilenceFrontSite,
    FloodAdjacentOncePerTurn,
    PunishNearbyAllyChange,
    DamageOnNearbySitePlayed,
    SummonOnAdjacentSitePlayed(CardId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SiteActivation {
    pub requires_control: bool,
    pub once_per_turn: bool,
    pub mana_cost: u8,
    pub fire_threshold: u8,
    pub air_threshold: u8,
    pub effect: SiteActivationEffect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteActivationEffect {
    AddTemporaryAffinity,
    DestroyAndDamageNearby { damage: i16 },
    SacrificeMinionHereForMana { mana: u8 },
    DamageEnemyHereAndHeal { damage: i16, life: i16 },
    SwapWithUnoccupiedBackRowSite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteDrawback {
    DestroyWhenDamaged,
    RedirectDamageToUnit,
    OpponentMayCastStealthedHere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteModifier {
    ThresholdBonusMana {
        element: Element,
        bonus: u8,
        drawback: SiteDrawback,
    },
    NoPrintedMana,
    ManaOnlyWhenEmpty,
    NearbyEvilBurrowing,
    BlockNearbySubmergeToggle,
    DestroyAllOnDeath,
    FirstEntryStealth,
    KillEntryAndBounceAsRubble,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum NearbySiteEffect {
    DisableMinionsAtop,
    SilenceMinionsAtop,
    SilenceSites,
    ImmobileUnits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteModifierGenesis {
    GrantAtopNearbyTargetUntilNextTurn { keywords: u32 },
    GainMana { amount: u8 },
    GainManaIfUniqueControlled { amount: u8 },
    GainManaPerNearbyEnemySite { amount: u8 },
    SummonHere { token: CardId, count: u8, water_threshold: u8, submerged: bool },
    MarkNearbyUntilNextTurn { effect: NearbySiteEffect },
    MarkNearbyDamageBonusThisTurn { bonus: u8 },
    AllowLowPowerCastAnySiteThisTurn { max_power: u8 },
    EnterDeathsDoorAndSummonDead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteTrigger {
    ActivateLureAdjacentMinion,
    ActivatePushOnConnectedRivers,
    ActivateFlyMinionNearby,
    ConnectVoidAdjacency,
    SwapCemeteries,
    ProtectCemetery { earth_threshold: u8 },
    FirstAttackUndefendable,
    BlockVoidEntryOnLandSpan,
    BlockEnemyTopBorderGround,
    BlockIncomingProjectiles,
    BanishCemeteryReplacement { fire_threshold: u8 },
    BlockGroundEntryIfOccupied,
    DeathsDoorFleeHereWithWard { earth_threshold: u8 },
    SummonOnNearbyEnemyDrown(CardId),
    Departure(crate::generated_rule_permissions::Departure),
    ConnectBurrowedAlliedSites,
    FreeAirborneDeparture,
    StartOfTurnRevealNearbyMinions,
    ActivateTapFaerieShoot { damage: i16 },
    OnSummonKillNearbyEnemyBeast { max_power: i16 },
    OnUndeadEntryPushAnotherOneStep,
    FirstLoneEnemyDiscardOrStrike { damage: i16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SiteTriggerGenesis {
    MayDestroyNearbyEquipment,
    KeepOneMinionEach { fire_threshold: u8 },
    SearchTopDiscardMinion { look_count: u8 },
    BanishFromOneCemetery { max_count: u8 },
    MayPayTapWardNearbyAlly { mana_cost: u8 },
    RevealOpponentsHand,
    SlideColumnLandUnits,
    ModifyNearbyEvilPowerThisTurn,
    BanishIdenticalPairToDraw,
    DamageMinionsAtWaterBodySite,
    MoveUnitInWaterBody,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArtifactAbility {
    BreakOnFirstStrike { damage: i16 },
    ImmuneToDisableAndForcedMove,
    SplashPowerWeapon,
    DoubleUnitStrikeDamage,
    BearerMovementBonus { bonus: i8 },
    NonFireSpellcaster,
    CastOntoCarriedArtifactToBanish,
    PickupDrawAndTeleport,
    MirrorLifeLink,
    AnimateOnOpponentTurn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinionDeathrite {
    DeathriteStrikeNearbyEnemy,
    MaySummonFromCollection(CardId),
    RevealAndSummon { count: u8, target: CardId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinionPassive {
    MoveForwardOnly,
    MoveSidewaysOnly,
    FreeSidewaysMovement,
    FreeUnoccupiedLandMovement,
    FreeWaterMovement,
    LifeCompareCastDiscount { discount: u16, more_life: bool },
    ImmuneToImmobilizeAndDisable,
    ChargeIfDead { target: CardId },
    GenesisSummonAndBlockProjectiles,
    CastAnySiteWithoutEnemies,
    CastAlliedSiteWithEnemy,
    FloodOccupiedSite,
    DestroyWhenStruck,
    UntapAfterStrikingUndead,
    HealNearbyAlliesSurvivingDamage,
    OpponentTurnPowerBonus { bonus: i16 },
    PowerPerDeadBeast { per_beast: i16 },
    ImmuneToBanishDestroyModify,
    SummonToAnySite,
    AirborneWhileWarded,
    DisableAdjacentRestingMinions,
    UntapOnFirstFightEachTurn,
    AttackExcessDamageToSite,
    LoseStealthOnMove,
    GainStealthOnVoidEntry,
    KillEnemiesOnVoidEntry,
    DrawOnFirstCornerEntry,
    ActivateDiscardFireBlast { damage: i16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinionCondition {
    PowerIfLostLifeThisTurn { bonus: i16 },
    ChargeAndLethalIfAllyDiedLastTurn,
    DisabledUntilNearbyMortalOrBeastDies,
    FreeCastIfAlliedMortalDiedThisTurn,
    CastEliteOrUniqueDiesIfLeaves,
    LeapOverAdjacentSites,
    SacrificeSkeletonToSummonFromCemetery { mana_cost: u8, use_skeleton_region: bool },
}

pub(crate) fn uses_single_site_placement(card: CardId) -> bool {
    card.single_site_placement().is_some()
}

pub(crate) fn damaging_walls(state: &GameState, wrap: bool) -> impl Iterator<Item = (&Aura, crate::movement::WallDamage)> {
    use crate::movement::WallDamage;
    state.auras.iter().filter_map(move |aura| {
        let damage = match aura.card.wall_rule()? {
            WallRule::Burn => WallDamage::Fire,
            WallRule::Thorns => WallDamage::Brambles,
            WallRule::BlockAir | WallRule::BlockGround => return None,
        };
        (aura.border?.squares(wrap) == Some(aura.sq_mask)
            && !crate::ecs::forms::aura_abilities_suppressed(state, aura)).then_some((aura, damage))
    })
}

pub(crate) fn border_aura_mask(
    state: &GameState,
    player: PlayerId,
    border: Border,
    wrap: bool,
) -> Option<u32> {
    let squares = border.squares(wrap)?;
    let site = state.sites[usize::from(border.square)]?;
    (!site.is_rubble && site.controller == player).then_some(squares)
}

#[derive(Default)]
pub(crate) struct WaterAuras {
    pub fate: u32,
    pub flooded: u32,
    pub dried: u32,
}

pub(crate) fn water_auras(state: &GameState) -> WaterAuras {
    let mut result = WaterAuras::default();
    if state.realm_flooded_at.is_some() {
        result.flooded = state
            .sites
            .iter()
            .flatten()
            .filter(|site| !site_is_fixed(state, site))
            .fold(0, |mask, site| mask | bit(site.sq));
    }
    result.flooded |= crate::catalog::minion_modifiers::flooded_sites(state);
    // Auras are stored in entry order, including after removal or a shift.
    for aura in &state.auras {
        let Some(rule) = aura.card.water_aura_rule() else {
            continue;
        };
        if crate::ecs::forms::aura_abilities_suppressed(state, aura) {
            continue;
        }
        let affected = water_aura_sites_for_rule(state, aura.sq_mask, rule, aura.entered_at);
        match rule {
            WaterAuraRule::Drought => {
                result.flooded &= !affected;
                result.dried |= affected;
            }
            WaterAuraRule::AtlanteanFate => {
                result.fate |= affected;
                result.dried &= !affected;
                result.flooded |= affected;
            }
            WaterAuraRule::Flood => {
                result.dried &= !affected;
                result.flooded |= affected;
            }
        }
    }
    result
}

pub(crate) fn water_aura_sites_for_rule(
    state: &GameState,
    mut area: u32,
    rule: WaterAuraRule,
    entered_at: u32,
) -> u32 {
    let mut affected = 0;
    while area != 0 {
        let sq = area.trailing_zeros() as usize;
        area &= area - 1;
        let Some(site) = state.sites[sq] else {
            continue;
        };
        if site_is_fixed(state, &site)
            || (rule == WaterAuraRule::AtlanteanFate
                && site.card.def().rarity == Rarity::Ordinary)
            || (rule == WaterAuraRule::Drought
                && site
                    .latest_flood()
                    .max(state.realm_flooded_at)
                    .is_some_and(|stamp| stamp > entered_at))
        {
            continue;
        }
        affected |= bit(sq as u8);
    }
    affected
}

pub(crate) fn silenced_sites(state: &GameState) -> u32 {
    let suppressed = crate::courts::disabled_sites(state) | state.area_silence_mask(false);
    let mut silenced = water_auras(state).fate;
    let mut immune = 0;
    let mut sources = StackVec::<(u32, u8, u32), NUM_SQUARES>::new();
    for site in state.sites.iter().flatten() {
        let square = bit(site.sq);
        if site_is_fixed(state, site) {
            immune |= square;
            continue;
        }
        if site.silenced || suppressed & square != 0 {
            silenced |= square;
            continue;
        }
        let targets = match site.card.site_board_rule() {
            Some(SiteBoardRule::SilenceNearbyOtherSites) => {
                nearby_mask(site.sq, state.edges_connected()) & !square
            }
            Some(SiteBoardRule::SilenceFrontSite) => {
                let (x, y) = xy_of(site.sq);
                let front = y as isize + if site.controller == 0 { 1 } else { -1 };
                if state.edges_connected() {
                    bit(sq_of(x, front.rem_euclid(GRID_H as isize) as usize))
                } else if (0..GRID_H as isize).contains(&front) {
                    bit(sq_of(x, front as usize))
                } else {
                    0
                }
            }
            _ => continue,
        };
        sources.push((site.entered_at, site.sq, targets));
    }

    // Resolve competing ability removal in timestamp order. Shifts preserve the
    // entry timestamp, and copying a silencer creates a new timestamp.
    sources
        .as_mut_slice()
        .sort_unstable_by_key(|&(entered, sq, _)| (entered, sq));
    for &(_, source, targets) in &sources {
        if silenced & bit(source) == 0 {
            silenced |= targets & !immune;
        }
    }
    silenced
}

fn record<const TRACE: bool>(trace: &mut Vec<TraceHit>, site: Site, hook_kind: HookKind) {
    if TRACE {
        trace.push(TraceHit {
            card: site.card,
            controller: site.controller,
            hook_kind,
        });
    }
}

pub(crate) fn after_site_played<const TRACE: bool>(
    state: &mut GameState,
    placed: Site,
    silenced_before: u32,
    silenced_after: u32,
    trace: &mut Vec<TraceHit>,
) {
    let newly_silenced = silenced_after & !silenced_before & !bit(placed.sq);
    for sq in 0..NUM_SQUARES {
        let Some(site) = state.sites[sq] else {
            continue;
        };
        if site.sq == placed.sq {
            continue;
        }
        if site.card.site_board_rule() == Some(SiteBoardRule::PunishNearbyAllyChange)
            && silenced_before & bit(site.sq) == 0
            && site.controller != placed.controller
        {
            let affected = newly_silenced
                & state.site_owner_mask(site.controller)
                & nearby_mask(site.sq, state.edges_connected());
            if affected != 0 {
                record::<TRACE>(trace, site, HookKind::SiteModified);
                lose_life_to_site(state, placed.controller, affected.count_ones() as i16);
            }
        }
        if silenced_after & bit(site.sq) != 0 {
            continue;
        }
        match site.card.site_board_rule() {
            Some(SiteBoardRule::DamageOnNearbySitePlayed)
                if nearby_mask(site.sq, state.edges_connected()) & bit(placed.sq) != 0 =>
            {
                record::<TRACE>(trace, site, HookKind::SitePlayed);
                lose_life_to_site(state, placed.controller, 2);
            }
            Some(SiteBoardRule::SummonOnAdjacentSitePlayed(token))
                if adjacent_mask(site.sq, state.edges_connected()) & bit(placed.sq) != 0 =>
            {
                record::<TRACE>(trace, site, HookKind::SitePlayed);
                summon_token(
                    state,
                    token,
                    site.controller,
                    placed.sq,
                    Region::Surface,
                );
            }
            _ => {}
        }
    }
}

pub(crate) fn vindictive_reactions(
    state: &GameState,
    actor: PlayerId,
    changed: u32,
) -> StackVec<(Site, i16), NUM_SQUARES> {
    let mut reactions = StackVec::new();
    let defender = 1 - actor;
    let affected = changed & state.site_owner_mask(defender);
    if affected == 0 {
        return reactions;
    }
    let mut silence = None;
    for &site in state.sites.iter().flatten() {
        if site.controller == defender
            && site.card.site_board_rule() == Some(SiteBoardRule::PunishNearbyAllyChange)
        {
            let protected = nearby_mask(site.sq, state.edges_connected()) & affected;
            if protected != 0
                && *silence.get_or_insert_with(|| state.site_silence_mask()) & bit(site.sq) == 0
            {
                reactions.push((site, protected.count_ones() as i16));
            }
        }
    }
    reactions
}

/// FAQ, Vindictive Nation: a site that becomes silenced is modified. Call this before the silence starts.
pub(crate) fn silence_reactions(state: &GameState, actor: PlayerId, squares: u32) -> StackVec<(Site, i16), NUM_SQUARES> {
    let changed = state
        .sites
        .iter()
        .flatten()
        .filter(|site| squares & bit(site.sq) != 0 && !site_is_fixed(state, site))
        .fold(0, |sites, site| sites | bit(site.sq));
    vindictive_reactions(state, actor, changed & !state.site_silence_mask())
}

pub(crate) fn resolve_vindictive<const TRACE: bool>(
    state: &mut GameState,
    actor: PlayerId,
    reactions: &[(Site, i16)],
    loss: i16,
    hook: HookKind,
    trace: &mut Vec<TraceHit>,
) {
    for &(site, count) in reactions {
        record::<TRACE>(trace, site, hook);
        if !state.avatar_protected_from_site(actor) {
            lose_avatar_life(state, actor, count * loss);
        }
    }
}
