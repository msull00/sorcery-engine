//! Declarative EffectOp bytecode IR, trigger dispatch, and zero-cost TRACE instrumentation.

pub use crate::generated_rule_permissions::sequence::Audience;
pub use crate::traps::{disarm_trap, reset_trap};
use crate::cards::{CardDef, CardId, CardType, Keywords, Thresholds};
use crate::ecs::lifecycle::{
    ArtifactDestination, ArtifactOrder, NewEntity, UnitDestination, banish_unit, extract_unit_at,
    remove_artifact_at, spawn_one,
};
use crate::engine::Activation;
use crate::grid::{GRID_H, GRID_W, Loc, Region, adjacent_area, bit, nearby_mask, sq_of, xy_of};
use crate::random::EffectOutcome;
use crate::stackvec::StackVec;
use crate::state::{Artifact, GameState, PerUnit, Phase, PlayerId, Site, Unit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum Who {
    Controller,
    Opponent,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum Duration {
    EndOfTurn,
    Permanent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum OpTarget {
    ChosenUnit,
    SelfUnit,
    SelfWithoutNearbyEnemies,
    AllUnitsAtSq,
    OtherUnitsHere,
    OtherAdjacentUnits,
    AbovegroundMinions,
    AllEnemyUnitsAtSq,
    AllAllyUnitsAtSq,
    AllAlliesInProximity { nearby: bool },
    AllEnemyUnits,
    AllAllyUnits,
    AllAllyMinions,
    AllUnits,
    AllNearbyEnemyUnits,
    AllNearbyUnits,
    MinionsNearSiteOfType(u32),
    EnemyAvatar,
    OwnAvatar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum OpLoc {
    SourceSq,
    ChosenSq,
    TargetUnitSq,
    RandomEnemySite,
    OwnAvatarSq,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetSpec {
    None,
    Unit,
    EnemyUnit,
    AllyUnit,
    Site,
    Square,
    Artifact,
    EvilMinion,
    UnitInRegion,
    NearbyUnit,
    NearbyMinion,
    CasterOrAlliedWard,
    Smite,
    LocationWithinTwoSteps,
    WaterSite,
    LandSite,
    MinionOrArtifact,
    RandomUnitAtLocation,
    Swap,
    Displace,
    WaterLine,
    CardinalDirection,
    SquareRotation,
    Boil,
    Extinguish,
    NearbySite,
    Sleep,
    Incinerate,
    CastIntoExile,
    Bless,
    AlliedSite,
    SiteWithinTwoSteps,
    AdjacentMinion,
    NearbyAlliedUndead,
    MortalMinion,
    AnyMinion,
    WoundedMinion,
    AllyMinion,
    CemeteryMinion,
    NearbyArtifactOrDisabledMinion,
    MinionAtCaster,
    OtherMinion { excluded: u32 },
    FireHarpoons,
    EnemyMinion,
    EvilAllyUnit,
    IntoTheAbyss,
    AnyAvatar,
    /// The only opposing player. No additional choice is needed in a duel.
    Opponent,
    PlayerAvatar,
    Telekinesis,
    TrialByWater,
    Slide,
    SacrificeUndead,
    Duel,
    NearbyEvilMinion,
    /// Any site in the caster's region.
    AnySite,
    /// Location containing an uncarried object in the given audience.
    PushLocation(Audience),
    /// Location containing an uncarried unit in the given audience.
    GroupLocation(Audience),
    /// The moving minion. The tapped victim is declared as an extra target.
    MoverWithTappedVictim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum CountedDraw {
    SpellPerAdjacentSiteCopy,
    SpellPerVoidMinion,
    SitesWhenBehind(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum EffectOp {
    DealDamage { amount: i16, target: OpTarget },
    DamageSite { amount: i16, at: OpLoc },
    Heal { amount: i16, target: OpTarget },
    DrawSpellbook { count: u8, who: Who },
    MillSpellbook { count: u8 },
    DrawAtlas { count: u8, who: Who },
    DrawCounted(CountedDraw),
    GainMana { amount: u8, who: Who },
    SummonToken { token: CardId, count: u8, at: OpLoc },
    ModifyPower { delta: i8, duration: Duration, target: OpTarget },
    GrantKeyword { kw: u32, duration: Duration, target: OpTarget },
    RemoveStealth { target: OpTarget },
    KillUnit { target: OpTarget },
    BanishUnit { target: OpTarget },
    BounceUnit { target: OpTarget },
    TapUnit { target: OpTarget },
    UntapUnit { target: OpTarget },
    DisableUnit { target: OpTarget },
    SilenceUnit { target: OpTarget },
    Dispel,
    DepthTarget(Region),
    DepthSite(Region),
    WrathOfTheSea,
    RealmFlood,
    TheFlood,
    FloodSite { at: OpLoc },
    DestroySite { at: OpLoc },
    DestroyRandomArtifact,
    DiscardRandom { count: u8, who: Who },
    GainLife { amount: i16, who: Who },
    LoseLife { amount: i16, who: Who },
    ForceRegion { target: OpTarget, region: Region },
    MoveTo { target: OpTarget, dest: OpLoc },
    ConjureTreasure { count: u8, at: OpLoc },
}

/// Cast selector, executable hooks and static modifiers emitted by the compiler.
/// Native handlers and sequence programs are dispatched separately.
#[derive(Clone, Copy, Debug)]
pub struct CardIr {
    pub target: TargetSpec,
    pub on_cast: &'static [EffectOp],
    pub genesis: &'static [EffectOp],
    pub deathrite: &'static [EffectOp],
    pub start_of_turn: &'static [EffectOp],
    pub end_of_turn: &'static [EffectOp],
    pub static_extra_mana: u8,
    pub aura_extra_mana: u8,
    pub static_power: i8,
}

impl CardIr {
    pub const EMPTY: CardIr = CardIr {
        target: TargetSpec::None,
        on_cast: &[],
        genesis: &[],
        deathrite: &[],
        start_of_turn: &[],
        end_of_turn: &[],
        static_extra_mana: 0,
        aura_extra_mana: 0,
        static_power: 0,
    };
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct EffectCtx {
    pub source_card: CardId,
    pub source_unit: Option<u16>,
    pub controller: PlayerId,
    pub sq: u8,
    pub region: Region,
    pub target_unit: Option<u16>,
    pub target_sq: Option<u8>,
}

impl EffectCtx {
    pub(crate) fn from_unit(unit: &Unit) -> Self {
        Self {
            source_card: unit.card,
            source_unit: Some(unit.id),
            controller: unit.controller,
            sq: unit.sq,
            region: unit.region,
            target_unit: None,
            target_sq: None,
        }
    }

    pub(crate) fn begin_cast<const TRACE: bool>(&self, _state: &GameState, trace: &mut Vec<TraceHit>) {
        TraceHit::record::<TRACE>(trace, self.source_card, self.controller, HookKind::Cast);
        #[cfg(feature = "serde")]
        if _state.phase != crate::state::Phase::Over {
            crate::ecs::snapshot::cast_route(self.source_card, "Native", self.source_card.def().name);
        }
    }

    pub(crate) fn trace_native_cast<const TRACE: bool>(&self, trace: &mut Vec<TraceHit>, _route: &'static str) {
        TraceHit::record::<TRACE>(trace, self.source_card, self.controller, HookKind::Cast);
        #[cfg(feature = "serde")]
        crate::ecs::snapshot::cast_route(self.source_card, "Native", _route);
    }

    pub(crate) fn is_animated_unit_source(&self, state: &GameState) -> bool {
        matches!(self.source_card.def().card_type, CardType::Aura | CardType::Artifact | CardType::Site)
            && self.source_unit.and_then(|id| state.unit_index(id)).is_some_and(|slot| {
                state.units[slot].card == self.source_card
            })
    }

    pub(crate) fn damage_unit_source(&self, state: &GameState) -> Option<crate::damage::prevention::UnitSource> {
        self.source_unit.filter(|_| {
            matches!(self.source_card.def().cast_type(), CardType::Avatar | CardType::Minion)
                || self.is_animated_unit_source(state)
        }).map(|id| crate::damage::prevention::UnitSource::new(id, false))
    }

    pub(crate) fn is_non_unit_source(&self, state: &GameState) -> bool {
        !matches!(self.source_card.def().cast_type(), CardType::Avatar | CardType::Minion)
            && !self.is_animated_unit_source(state)
    }

    pub(crate) fn avatar_is_protected(&self, state: &GameState, player: PlayerId) -> bool {
        if self.is_non_unit_source(state) {
            state.avatar_protected_from_non_unit(player)
                || (self.source_card.def().card_type == CardType::Site
                    && state.avatar_protected_from_site(player))
        } else {
            false
        }
    }
}

pub type HookFn = fn(&mut GameState, &EffectCtx);
pub type ArtifactHookFn = fn(&mut GameState, u16);
pub type SiteMovementHook = fn(&mut GameState, Site, u16, Option<Loc>, Loc, bool);
pub type SiteMovementDamage = fn(&GameState, Site, u16, Option<Loc>, Loc) -> Option<i16>;
pub type AbilityChoices =
    fn(&GameState, &Unit, &mut dyn FnMut(Option<u8>, Option<u16>));
pub type TrapChoices =
    fn(&GameState, &Site, &mut dyn FnMut(Option<u8>, Option<u16>));
pub type TrapLocations = fn(&GameState, &Site, &mut dyn FnMut(Loc));
pub type TrapLocationEffect = fn(&mut GameState, &EffectCtx, Loc);

#[derive(Clone, Copy)]
pub enum TrapDamage {
    UnitHere(i16),
    AdjacentMinions(i16),
    SurfaceMinions(i16),
    OtherAdjacentLocation(i16),
}

#[derive(Clone, Copy)]
pub enum TrapEffect {
    Choices { choices: TrapChoices, resolve: HookFn },
    Location { choices: TrapLocations, resolve: TrapLocationEffect },
    Damage(TrapDamage),
    Movement(crate::movement::traps::MovementTrap),
    DistinctDirections,
    Bouldermaw,
}

#[derive(Clone, Copy)]
pub struct TrapAbility {
    pub mana: u8,
    pub thresholds: Thresholds,
    pub effect: TrapEffect,
}

/// A built-in rule with typed operands. Its continuation can pause for
/// redirection or prevention and resume with the match's own script registry.
#[derive(Clone, Copy)]
pub struct CatalogAbility(pub(crate) CatalogActivation);

#[derive(Clone, Copy)]
pub(crate) enum CatalogActivation {
    Targeted(crate::hooks::units_artifacts::UnitRuleAbilitySpec),
    Explicit(crate::hooks::minions::activated::UnitActivatedSpec),
}

/// A registered activation. The engine checks the same callback's offers
/// before applying a reply and tracks the source's usage limit.
#[derive(Clone, Copy)]
pub enum UnitAbility {
    /// A catalogue slot returned by the built-in registry.
    Catalog(CatalogAbility),
    /// A printed slot with optional square and entity targets.
    Targeted {
        resolve: HookFn,
        choices: AbilityChoices,
        once_per_turn: bool,
    },
    /// A rule with typed inputs such as a direction or cemetery occurrence.
    /// Each input belongs to the unit whose registration emitted it.
    Explicit {
        resolve: fn(&mut GameState, &EffectCtx, Activation),
        choices: fn(&GameState, &Unit, &mut dyn FnMut(Activation)),
        once_per_turn: bool,
    },
}

impl UnitAbility {
    pub(crate) fn once_per_turn(self) -> bool {
        match self {
            Self::Catalog(CatalogAbility(CatalogActivation::Targeted(rule))) => rule.once_per_turn,
            Self::Catalog(CatalogAbility(CatalogActivation::Explicit(rule))) => rule.once_per_turn,
            Self::Targeted { once_per_turn, .. } | Self::Explicit { once_per_turn, .. } => once_per_turn,
        }
    }

    pub(crate) fn legal_choices(
        self,
        state: &GameState,
        unit: &Unit,
        slot: u8,
        mut add: impl FnMut(Activation),
    ) {
        if unit.is_disabled() || unit.silenced
            || (self.once_per_turn() && crate::abilities_layer::used_up(state, unit.id, unit.card))
        {
            return;
        }
        match self {
            Self::Catalog(CatalogAbility(CatalogActivation::Targeted(rule))) => {
                crate::hooks::units_artifacts::choices_for(
                    state, unit, rule.effect, &mut |target_sq, target_unit| {
                        add(Activation::Printed { slot, target_sq, target_unit });
                    },
                );
            }
            Self::Catalog(CatalogAbility(CatalogActivation::Explicit(rule))) => {
                crate::hooks::minions::activated::choices_for(state, unit, rule.effect, &mut add);
            }
            Self::Targeted { choices, .. } => {
                choices(state, unit, &mut |target_sq, target_unit| {
                    add(Activation::Printed { slot, target_sq, target_unit });
                });
            }
            Self::Explicit { choices, .. } => choices(state, unit, &mut add),
        }
    }
}

/// A built-in Deathrite that may suspend for a player choice. Delegating
/// registries can forward this value without inspecting private rule data.
#[derive(Clone, Copy)]
pub struct NativeDeathrite(pub(crate) crate::hooks::minions::deathrite::HookDeathrite);

/// A built-in end-of-turn ability that may pause for a choice, movement or damage prevention.
#[derive(Clone, Copy)]
pub struct NativeEndOfTurn(pub(crate) crate::generated_rule_permissions::HookEndOfTurn);

pub trait ScriptRegistry {
    fn site_movement(&self, _card: CardId) -> Option<SiteMovementHook> {
        None
    }
    fn site_movement_damage(&self, _card: CardId) -> Option<SiteMovementDamage> {
        None
    }
    fn trap_ability(&self, _card: CardId) -> Option<TrapAbility> {
        None
    }
    fn unit_ability(&self, _card: CardId, _index: u8) -> Option<UnitAbility> {
        None
    }
    fn on_cast(&self, _card: CardId) -> Option<HookFn> {
        None
    }
    /// Opt a registered cast hook into its typed native equivalent on framed games.
    fn native_cast(&self, _card: CardId) -> Option<NativeCast> {
        None
    }
    fn genesis(&self, _card: CardId) -> Option<HookFn> {
        None
    }
    /// Opt into framed resolution before falling back to a synchronous hook.
    fn native_deathrite(&self, _card: CardId) -> Option<NativeDeathrite> {
        None
    }
    fn deathrite(&self, _card: CardId) -> Option<HookFn> {
        None
    }
    fn start_of_turn(&self, _card: CardId) -> Option<HookFn> {
        None
    }
    /// Forward this alongside `end_of_turn` when delegating to the built-in registry.
    fn native_end_of_turn(&self, _card: CardId) -> Option<NativeEndOfTurn> {
        None
    }
    fn end_of_turn(&self, _card: CardId) -> Option<HookFn> {
        None
    }
    fn artifact_end_of_every_turn(&self, _card: CardId) -> Option<ArtifactHookFn> {
        None
    }
    fn on_activate(&self, _card: CardId, _ability_idx: u8) -> Option<HookFn> {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCast {
    /// A damage step inside a spell or projectile already in resolution.
    DeclaredDamage,
    /// The source card supplies a complete area plan, including its operands.
    AreaDamage,
}

pub struct NoopRegistry;
impl ScriptRegistry for NoopRegistry {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub enum HookKind {
    Cast,
    SpellCast,
    SpellDraw,
    DrawTrigger,
    SearchReveal { source: CardId },
    PithSteal { imp: u16, owner: PlayerId },
    ProjectileHit { source: CardId },
    DeclaredDraw { source: CardId, site: bool },
    CardDiscard,
    SpellbookDiscard { source: CardId },
    TurnHandChange { source: CardId, source_controller: PlayerId, turn: u16, drew: bool },
    Genesis,
    Deathrite,
    KillTrigger { source_id: u16, victim_id: u16 },
    ArtifactDeathTrigger { artifact_id: u16, victim_id: u16 },
    SiteDeathTrigger { sq: u8, victim_id: u16 },
    DeathPrevented,
    StartOfTurn,
    EndOfTurn,
    AfterTurn,
    Activate,
    /// A move declared an attack and reached combat.
    MoveAttackResolved,
    /// Legal coverage at attack resolution, even when no prompt is offered.
    DefenseCheck { sq: u8, available: bool },
    SiteWardBlocked { amount: i16 },
    SiteMovement,
    Ambush,
    SiteEntry,
    CollectionSummon,
    TokenPlacement { dest: Loc },
    CollectionPlacement { source: CardId, source_controller: PlayerId, dest: Loc },
    HandSummon,
    HandPlacement { source: CardId, source_controller: PlayerId, dest: Loc },
    SpellbookSummon,
    SpellbookPlacement { source: CardId, source_controller: PlayerId, dest: Loc },
    CemeterySummon,
    CemeteryPlacement { source: CardId, source_controller: PlayerId, dest: Loc },
    CollectionCast,
    AtlasReveal,
    SiteCopy,
    SitePlayed,
    SiteModified,
    SiteMoved,
    SiteDestroyed,
    SiteAttackTrigger { sq: u8 },
    SiteAttackReplacement { sq: u8 },
    SiteShift { from: u8, to: u8, actor: PlayerId },
    MovementStep { mover: u16, to: Loc },
    Teleport { mover: u16, to: Loc },
    ForcedStep { mover: u16, to: Loc },
    ForcedMove { mover: u16, to: Loc },
    AuraShift { from: u32, to: u32 },
    AuraDispelled { aura_id: u16 },
    WallOfFire { squares: u32 },
    WallOfBrambles { squares: u32 },
    ArtifactStep { from: u8, to: u8 },
    ArtifactTeleport { artifact: u16, to: Loc },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TraceHit {
    pub card: CardId,
    pub controller: PlayerId,
    pub hook_kind: HookKind,
}

impl TraceHit {
    pub(crate) fn record<const TRACE: bool>(
        trace: &mut Vec<Self>, card: CardId, controller: PlayerId, hook_kind: HookKind,
    ) {
        if TRACE {
            trace.push(Self { card, controller, hook_kind });
        }
    }
}

/// Computes the 2x2 square bitmask for an aura anchored at top-left `anchor_sq`.
#[inline]
pub fn aura_mask_2x2(anchor_sq: u8, wrap: bool) -> u32 {
    let (c, r) = xy_of(anchor_sq);
    let mut m = 0u32;
    for dr in 0..2 {
        for dc in 0..2 {
            let nr = r + dr;
            let nc = c + dc;
            if wrap {
                m |= 1u32 << sq_of(nc % GRID_W, nr % GRID_H);
            } else if nr < GRID_H && nc < GRID_W {
                m |= 1u32 << sq_of(nc, nr);
            }
        }
    }
    m
}

fn resolve_loc(state: &GameState, ctx: &EffectCtx, loc: OpLoc, selected: Option<u16>) -> u8 {
    match loc {
        OpLoc::SourceSq => ctx.sq,
        OpLoc::ChosenSq => ctx.target_sq.unwrap_or(ctx.sq),
        OpLoc::TargetUnitSq => ctx
            .target_unit
            .and_then(|id| state.unit_index(id).map(|i| state.units[i].sq))
            .unwrap_or(ctx.sq),
        OpLoc::OwnAvatarSq => state
            .avatar_of(ctx.controller)
            .map(|u| u.sq)
            .unwrap_or(ctx.sq),
        OpLoc::RandomEnemySite => selected.expect("resolved random site") as u8,
    }
}

pub(crate) fn collect_targets(state: &GameState, ctx: &EffectCtx, target: OpTarget) -> Vec<u16> {
    let mut out = Vec::new();
    match target {
        OpTarget::ChosenUnit => {
            if let Some(id) = ctx.target_unit {
                out.push(id);
            }
        }
        OpTarget::SelfUnit => {
            if let Some(id) = ctx.source_unit {
                out.push(id);
            }
        }
        OpTarget::SelfWithoutNearbyEnemies => {
            if let Some(source) = ctx.source_unit.and_then(|id| state.unit_index(id))
                .map(|slot| &state.units[slot])
                && !state.units.iter().any(|unit| {
                    unit.controller != ctx.controller
                        && crate::ecs::geometry::in_proximity(state, source, unit, true)
                })
            {
                out.push(source.id);
            }
        }
        OpTarget::OwnAvatar => {
            out.push(state.players[ctx.controller as usize].avatar_unit_id);
        }
        OpTarget::EnemyAvatar => {
            out.push(state.players[(1 - ctx.controller) as usize].avatar_unit_id);
        }
        OpTarget::AllUnitsAtSq => {
            let sq = ctx.target_sq.unwrap_or(ctx.sq);
            for u in &state.units {
                if u.sq == sq {
                    out.push(u.id);
                }
            }
        }
        OpTarget::OtherUnitsHere => {
            let from = Loc { sq: ctx.sq, region: ctx.region };
            let source = ctx.source_unit.and_then(|id| state.unit_index(id)).map(|slot| &state.units[slot]);
            out.extend(state.units.iter()
                .filter(|unit| Some(unit.id) != ctx.source_unit && source.map_or_else(
                    || crate::ecs::geometry::occupies(state, unit, from),
                    |source| crate::ecs::geometry::units_share_location(state, source, unit),
                ))
                .map(|unit| unit.id));
        }
        OpTarget::OtherAdjacentUnits => {
            use crate::ecs::geometry;
            if let Some(slot) = ctx.source_unit.and_then(|id| state.unit_index(id)) {
                let source = &state.units[slot];
                let wrap = state.edges_connected();
                out.extend(state.units.iter()
                    .filter(|unit| unit.id != source.id && geometry::locations(state, source).any(|from| {
                        geometry::overlaps_area(state, unit, from, adjacent_area(from.sq, wrap))
                    }))
                    .map(|unit| unit.id));
            }
        }
        OpTarget::AbovegroundMinions => {
            out.extend(state.units.iter()
                .filter(|unit| !unit.is_avatar && crate::ecs::geometry::locations(state, unit).any(|at| {
                    at.region == Region::Surface && state.sites[usize::from(at.sq)].is_some()
                }))
                .map(|unit| unit.id));
        }
        OpTarget::AllEnemyUnitsAtSq => {
            let sq = ctx.target_sq.unwrap_or(ctx.sq);
            for u in &state.units {
                if u.sq == sq && u.controller != ctx.controller {
                    out.push(u.id);
                }
            }
        }
        OpTarget::AllAllyUnitsAtSq => {
            let sq = ctx.target_sq.unwrap_or(ctx.sq);
            for u in &state.units {
                if u.sq == sq && u.controller == ctx.controller {
                    out.push(u.id);
                }
            }
        }
        OpTarget::AllAlliesInProximity { nearby } => {
            use crate::ecs::geometry;
            let from = Loc { sq: ctx.sq, region: ctx.region };
            let area = if nearby { nearby_mask(from.sq, state.edges_connected()) } else { bit(from.sq) };
            let source = ctx.source_unit.and_then(|id| state.unit_index(id)).map(|slot| &state.units[slot]);
            out.extend(state.units.iter().filter(|unit| {
                unit.controller == ctx.controller
                    && match source {
                        Some(source) if nearby => geometry::in_proximity(state, source, unit, true),
                        Some(source) => geometry::units_share_location(state, source, unit),
                        None => geometry::overlaps_area(state, unit, from, area),
                    }
            }).map(|unit| unit.id));
        }
        OpTarget::MinionsNearSiteOfType(kind) => {
            out.extend(crate::ecs::geometry::units_near_site(state, ctx.sq)
                .filter(|unit| {
                    !unit.is_avatar && state.effective_minion_types(unit) & kind != 0
                })
                .map(|unit| unit.id));
        }
        OpTarget::AllEnemyUnits => {
            for u in &state.units {
                if u.controller != ctx.controller {
                    out.push(u.id);
                }
            }
        }
        OpTarget::AllAllyUnits | OpTarget::AllAllyMinions => {
            for u in &state.units {
                if u.controller == ctx.controller
                    && (target == OpTarget::AllAllyUnits || !u.is_avatar)
                {
                    out.push(u.id);
                }
            }
        }
        OpTarget::AllUnits => {
            for u in &state.units {
                out.push(u.id);
            }
        }
        OpTarget::AllNearbyUnits | OpTarget::AllNearbyEnemyUnits => {
            let center = ctx.target_sq.unwrap_or(ctx.sq);
            let (cc, cr) = xy_of(center);
            let only_enemy = target == OpTarget::AllNearbyEnemyUnits;
            for u in &state.units {
                if only_enemy && u.controller == ctx.controller {
                    continue;
                }
                let (uc, ur) = xy_of(u.sq);
                if (ur as i8 - cr as i8).abs() <= 1 && (uc as i8 - cc as i8).abs() <= 1 {
                    out.push(u.id);
                }
            }
        }
    }
    if !state.nearby_protection.is_empty() && ctx.is_non_unit_source(state) {
        out.retain(|&id| state.unit_index(id).is_none_or(|slot| {
            !state.unit_protected_from_non_unit(&state.units[slot])
        }));
    }
    out
}

pub(crate) fn discard_at(state: &mut GameState, player: PlayerId, index: usize) -> CardId {
    let card = state.players[player as usize].remove_hand_card(index);
    state.put_in_cemetery(player, card);
    card
}

/// Entering the state and reaching zero life are distinct events. An
/// Avatar can already be at Death's Door while it still has life.
pub(crate) fn enter_deaths_door(state: &mut GameState, player: PlayerId) {
    let turn = state.turn;
    if let Some(avatar) = state.avatar_of_mut(player)
        && !avatar.deaths_door
    {
        avatar.deaths_door = true;
        avatar.door_turn = turn;
        crate::catalog::site_triggers::on_avatar_deaths_door(state, player);
    }
}

/// Setting life ignores healing modifiers. The recipient's current
/// maximum and the prohibition on gaining life at Death's Door still apply.
pub(crate) fn set_avatar_life(state: &mut GameState, player: PlayerId, life: i16) {
    let Some(avatar) = state.avatar_of_mut(player) else { return };
    let life = life.clamp(0, avatar.max_life());
    if avatar.deaths_door && life > avatar.life {
        return;
    }
    avatar.life = life;
    if life == 0 {
        enter_deaths_door(state, player);
    }
}

/// Apply life loss without damage prevention or a death blow.
pub(crate) fn lose_avatar_life(state: &mut GameState, player: PlayerId, amount: i16) {
    if amount <= 0 || state.phase == Phase::Over {
        return;
    }
    if let Some(avatar) = state.avatar_of(player)
        && avatar.life > 0
    {
        set_avatar_life(state, player, avatar.life - amount);
        crate::catalog::minion_conditions::on_avatar_life_lost(state, player);
    }
}

/// Life loss from a site's ability. A protected Avatar ignores it.
pub(crate) fn lose_life_to_site(state: &mut GameState, player: PlayerId, amount: i16) {
    if !state.avatar_protected_from_site(player) {
        lose_avatar_life(state, player, amount);
    }
}

/// Life loss from an artifact's ability. A protected Avatar ignores it.
pub(crate) fn lose_life_to_artifact(state: &mut GameState, player: PlayerId, amount: i16) {
    if !state.avatar_protected_from_non_unit(player) {
        lose_avatar_life(state, player, amount);
    }
}

/// Life gained from an artifact's ability. A protected Avatar ignores it.
pub(crate) fn gain_life_from_artifact(state: &mut GameState, player: PlayerId, amount: i16) {
    if !state.avatar_protected_from_non_unit(player) {
        gain_avatar_life(state, player, amount);
    }
}

/// A redirected strike remains strike damage. Only an attack qualifies for
/// "attacks and kills", even when a spell causes a unit to strike its site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum SiteDamage {
    Effect,
    Strike,
    Attack,
}

pub(crate) fn damage_site(state: &mut GameState, sq: u8, amount: i16, source: &EffectCtx) {
    damage_site_from(state, sq, amount, source, SiteDamage::Effect);
}

pub(crate) fn damage_site_from(state: &mut GameState, sq: u8, amount: i16, source: &EffectCtx, kind: SiteDamage) {
    if amount <= 0 || state.phase == Phase::Over {
        return;
    }
    let Some(site) = state.sites.get_mut(sq as usize).and_then(Option::as_mut) else {
        return;
    };
    if site.ward {
        site.ward = false;
    } else if site.is_rubble {
        // A site with no controller can take damage, but nobody loses life.
        return;
    } else if crate::catalog::site_modifiers::on_site_damaged(state, sq, amount, source, kind)
        || crate::catalog::site_triggers::on_site_damaged(state, sq, amount, source, kind)
    {
    } else {
        let Some(site) = state.sites.get(sq as usize).and_then(Option::as_ref) else {
            return;
        };
        let player = site.controller;
        if !source.avatar_is_protected(state, player) {
            lose_avatar_life(state, player, amount);
        }
    }
}

pub(crate) enum Healing {
    Amount(i16),
    Full,
}

pub(crate) fn heal_unit(state: &mut GameState, index: usize, healing: Healing) {
    let unit = &state.units[index];
    if unit.is_avatar
        && (unit.deaths_door || crate::catalog::sites_auras::sphere_blocks_heal(state, unit))
    {
        return;
    }
    // A full heal bypasses numeric reductions, but cannot override a prohibition.
    let amount = match healing {
        Healing::Amount(n) => crate::catalog::sites_auras::adjust_healing(state, unit, n).max(0),
        Healing::Full if unit.is_avatar => unit.max_life().saturating_sub(unit.life),
        Healing::Full => unit.damage,
    };
    let unit = &mut state.units[index];
    if unit.is_avatar {
        unit.life = unit.life.saturating_add(amount).min(unit.max_life());
    } else {
        unit.damage = unit.damage.saturating_sub(amount).max(0);
    }
}

pub(crate) fn gain_avatar_life(state: &mut GameState, player: PlayerId, amount: i16) {
    if let Some(index) = state.unit_index(state.players[player as usize].avatar_unit_id) {
        heal_unit(state, index, Healing::Amount(amount));
    }
}

pub fn lose_life_from_effect(state: &mut GameState, ctx: &EffectCtx, player: PlayerId, amount: i16) {
    if !ctx.avatar_is_protected(state, player) {
        let amount = crate::catalog::equipment_rules::cap_life_loss(state, ctx, amount);
        lose_avatar_life(state, player, amount);
    }
}

pub fn mill_spellbook(state: &mut GameState, player: PlayerId, count: usize) {
    let destination = state.cemetery_destination();
    let p = &mut state.players[usize::from(player)];
    for _ in 0..count {
        let Some(card) = p.take_spellbook_top() else { break };
        destination.place(p, card);
    }
}

pub fn draw_bottom_spellbook(state: &mut GameState, player: PlayerId) {
    if crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player) {
        return;
    }
    let p = &mut state.players[usize::from(player)];
    if p.spellbook.len() > 1 {
        let bottom = p.spellbook.remove(0);
        p.spellbook.push(bottom);
        p.forget_spellbook_order();
    }
    crate::engine::draw_spellbook(state, player, 1);
}

/// Plan and commit a forced relocation. A planning failure leaves the world unchanged.
/// This checks world invariants and the unit's footprint. The caller decides whether
/// the effect may move the unit. A caged unit stays in place.
pub fn try_move_unit_to(
    state: &mut GameState,
    unit: crate::ecs::world::UnitId,
    destination: crate::ecs::world::Location,
) -> Result<(), crate::ecs::relocate::MoveFault> {
    use crate::ecs::relocate::{Relocation, plan_move};
    plan_move(state, unit, destination, Relocation::Forced)?.commit();
    Ok(())
}

/// Move a previously selected unit within a valid world. Missing units and out-of-board
/// destinations are ignored. Use [try_move_unit_to] for checked placement and diagnostics.
/// Nothing reacts to the move. An effect uses [move_unit_during_effect].
pub fn move_unit_to(state: &mut GameState, unit_id: u16, sq: u8, region: Region) {
    let Ok(to) = crate::ecs::world::Location::try_from(Loc { sq, region }) else { return };
    if let Some(index) = state.unit_index(unit_id) {
        state.relocate_unit_at(index, to, false);
    }
}

/// Move a unit as part of an effect. What its arrival triggers follows once the effect settles.
pub fn move_unit_during_effect(state: &mut GameState, unit_id: u16, sq: u8, region: Region) {
    let Some(index) = state.unit_index(unit_id) else { return };
    let unit = state.units[index];
    move_unit_to(state, unit_id, sq, region);
    crate::catalog::forced_travel::queue_arrivals(state, smallvec::smallvec![(unit, Loc { sq, region })]);
}

pub fn unit_is_alive(state: &GameState, unit_id: u16) -> bool {
    state
        .unit_index(unit_id)
        .is_some_and(|i| state.units[i].is_alive())
}

pub fn unit_is_fatally_damaged(state: &GameState, unit_id: u16) -> bool {
    state.unit_index(unit_id).is_none_or(|i| {
        let u = &state.units[i];
        !u.is_alive() || u.lethally_damaged || u.damage >= state.unit_defence(u)
    })
}

pub fn grant_ward(state: &mut GameState, unit_id: u16) {
    if let Some(i) = state.unit_index(unit_id) {
        state.grant_ward_at(i);
    }
}

pub fn untap_unit(state: &mut GameState, unit_id: u16) {
    if let Some(i) = state.unit_index(unit_id)
        && !state.units[i].marked_for_death
        && state.units[i].death_request.is_none()
    {
        state.untap_at(i);
    }
}

pub fn kill_unit_id(state: &mut GameState, unit_id: u16) {
    if let Some(idx) = state.unit_index(unit_id)
        && !state.units[idx].is_avatar
        && !state.units[idx].marked_for_death
    {
        state.units[idx].request_destruction();
    }
}

pub fn tap_unit_id(state: &mut GameState, unit_id: u16) {
    if let Some(idx) = state.unit_index(unit_id) {
        state.units[idx].tapped = true;
    }
}

pub fn kill_minion(state: &mut GameState, unit_id: u16) {
    kill_unit_id(state, unit_id);
}

pub fn sacrifice_minion(state: &mut GameState, unit_id: u16) {
    if let Some(idx) = state.unit_index(unit_id)
        && !state.units[idx].is_avatar
        && !state.units[idx].marked_for_death
    {
        state.units[idx].request_sacrifice();
    }
}

pub fn bounce_minion(state: &mut GameState, unit_id: u16) {
    if let Some(index) = state.unit_index(unit_id)
        && !state.units[index].is_avatar
    {
        extract_unit_at(state, index, UnitDestination::Hand)
            .expect("bounce must preserve world invariants");
    }
}

pub fn burrow_minion(state: &mut GameState, actor: PlayerId, unit_id: u16) -> bool {
    let Some(idx) = state.unit_index(unit_id) else { return false };
    let unit = state.units[idx];
    if unit.is_avatar
        || unit.marked_for_death
        || unit.cage().is_some()
        || unit.region != Region::Surface
        || crate::ecs::geometry::occupied_squares(&unit) & !state.terrain_masks().locations(Region::Underground) != 0
        || crate::movement::protected_from_forced_move(state, actor, &unit)
    {
        return false;
    }
    move_unit_to(state, unit_id, unit.sq, Region::Underground);
    true
}

pub fn step_toward_sq(state: &mut GameState, actor: PlayerId, unit_id: u16, dest_sq: u8) -> bool {
    if usize::from(dest_sq) >= crate::grid::NUM_SQUARES { return false; }
    let Some(idx) = state.unit_index(unit_id) else { return false };
    let unit = state.units[idx];
    if unit.sq == dest_sq || crate::movement::protected_from_forced_move(state, actor, &unit) {
        return false;
    }
    let (ux, uy) = xy_of(unit.sq);
    let (dx, dy) = xy_of(dest_sq);
    let next_sq = if ux != dx {
        sq_of(if dx > ux { ux + 1 } else { ux - 1 }, uy)
    } else {
        sq_of(ux, if dy > uy { uy + 1 } else { uy - 1 })
    };
    move_unit_to(state, unit_id, next_sq, unit.region);
    true
}

/// The same deadline applies to every affected minion, even if damage was redirected.
pub(crate) fn disable_until_next_turn(state: &mut GameState, player: PlayerId, ids: &[u16]) {
    let mut changed = false;
    for &id in ids {
        if let Some(index) = state.unit_index(id)
            && !state.units[index].is_avatar
            && !state.unit_cannot_be_modified(&state.units[index])
        {
            let unit = &mut state.units[index];
            unit.add_disable_until_start(1 << player);
            changed = true;
        }
    }
    if changed {
        state.refresh_ongoing_effects();
    }
}

pub fn deal_damage_to_unit_id(state: &mut GameState, unit_id: u16, amount: i16) {
    if amount <= 0 || state.phase == Phase::Over {
        return;
    }
    deal_damage_batch(state, None, None, [(unit_id, amount)]);
}

/// Resolve one damage event affecting multiple units, deciding the outcome after every hit.
pub fn deal_damage_simultaneously(state: &mut GameState, units: &[u16], amount: i16) {
    deal_damage_batch(state, None, None, units.iter().map(|&id| (id, amount)));
}

pub fn teleport_all_dragons(state: &mut GameState, sq: u8, region: Region) {
    let ids: Vec<u16> = state
        .units
        .iter()
        .filter(|u| !u.is_avatar && state.belongs_to(u, crate::generated_cards::DRAGON_MINION_TYPE))
        .map(|u| u.id)
        .collect();
    let mut moves = crate::movement::ForcedMoves::new();
    for id in ids {
        if let Some(index) = state.unit_index(id) {
            moves.extend(crate::catalog::cage::teleport_unit_with_moves(state, index, Loc { sq, region }));
        }
    }
    crate::catalog::forced_travel::queue_arrivals(state, moves);
}

pub fn bounce_unit(state: &mut GameState, unit_id: u16) -> bool {
    let Some(index) = state.unit_index(unit_id) else {
        return false;
    };
    if state.units[index].is_avatar {
        return false;
    }
    extract_unit_at(state, index, UnitDestination::Hand)
        .expect("bounce must preserve world invariants");
    true
}

/// Start one simultaneous card damage event. Does nothing during a pending
/// decision or after game over. Answer [pending decisions](GameState::response_player)
/// through [crate::engine::apply_action_with]. For immediate resolution, call
/// [crate::engine::finish_action] after the last instruction of the effect.
pub fn deal_damage_from(
    state: &mut GameState,
    source: CardId,
    hits: impl IntoIterator<Item = (u16, i16)>,
) {
    if state.phase == Phase::Over || state.has_pending_response() {
        return;
    }
    if crate::damage::scripted::card_damage(state, source, None, hits, |_| {}).is_none() {
        resume_fleeing(state);
    }
}

/// Resolve simultaneous damage while retaining the effect's actual unit source.
pub fn deal_damage_from_effect(
    state: &mut GameState,
    ctx: &EffectCtx,
    hits: impl IntoIterator<Item = (u16, i16)>,
) {
    let source = ctx.damage_unit_source(state);
    deal_damage_batch(state, Some(ctx.source_card), source, hits);
}

// A 3x3 damage grid can contribute up to nine hits to each unit.
pub(crate) type AreaHits = PerUnit<(u16, i16)>;

/// Apply the shared damage pattern through the synchronous callback interface.
pub fn native_damage_cast(state: &mut GameState, ctx: &EffectCtx, kind: NativeCast) {
    if state.phase != Phase::Over {
        let hits = native_damage_hits(state, ctx, kind);
        deal_damage_from_effect(state, ctx, hits.iter().copied());
    }
}

pub(crate) fn native_damage_hits(
    state: &mut GameState,
    ctx: &EffectCtx,
    kind: NativeCast,
) -> AreaHits {
    use crate::ecs::geometry;

    let from = Loc { sq: ctx.sq, region: ctx.region };
    let mut hits = AreaHits::new();
    match kind {
        NativeCast::AreaDamage => return crate::catalog::area_damage::hits(state, ctx),
        NativeCast::DeclaredDamage => {
            // The immutable source selects geometry and magnitude on every resolution,
            // including copies. The program owns escrow and the prevention window.
            if let Some(crate::generated_rule_permissions::magic::MagicRule::Damage { area, amount, .. }) = ctx.source_card.magic_rule() {
                return crate::catalog::magic::damage_hits(state, ctx, area, amount);
            }
            if let Some((_, rule)) = ctx.source_card.targeted() {
                return crate::catalog::targeted_magic::damage_hits(state, ctx, rule);
            }
            let Some(crate::generated_rule_permissions::ShotRule::Explode { center: direct, adjacent: splash }) = ctx.source_card.shot_rule() else {return hits};
            let center = Loc { sq: ctx.target_sq.unwrap_or(from.sq), region: from.region };
            let area = adjacent_area(center.sq, state.edges_connected());
            let regions = geometry::regions_at(state, center);
            for unit in &state.units {
                for loc in geometry::locations(state, unit) {
                    if area & bit(loc.sq) != 0 && regions & geometry::regions_at(state, loc) != 0 {
                        hits.push((unit.id, if loc.sq == center.sq { direct } else { splash }));
                    }
                }
            }
        }
    }
    hits
}

pub(crate) fn prepare_damage_totals(
    state: &mut GameState,
    source: Option<CardId>,
    unit_source: Option<crate::damage::prevention::UnitSource>,
    group: &mut crate::damage::prevention::DamageGroup,
    hits: impl IntoIterator<Item = crate::damage::redirect::Hit>,
) -> PerUnit<crate::damage::prevention::DamageAmount> {
    let mut totals: PerUnit<crate::damage::prevention::DamageAmount> =
        smallvec::smallvec![Default::default(); state.units.len()];
    let origin = crate::damage::modify::Origin::effect(unit_source.map(crate::damage::prevention::UnitSource::id));
    for mut hit in hits {
        if let Some(index) = state.unit_index(hit.recipient) {
            hit.settle(state, origin);
            let damage = crate::damage::prevention::prepare_effect_in_group(
                state, index, source, hit.amount, unit_source, group,
            );
            totals[index].add(damage);
        }
    }
    totals
}

fn deal_damage_batch(
    state: &mut GameState,
    source: Option<CardId>,
    unit_source: Option<crate::damage::prevention::UnitSource>,
    hits: impl IntoIterator<Item = (u16, i16)>,
) {
    if state.phase == Phase::Over {
        return;
    }
    use crate::damage::redirect::{Hit, Redirect, has_replacements};
    let mut hits: Vec<Hit> = hits.into_iter().map(|(id, amount)| Hit::direct(id, amount)).collect();
    if has_replacements(state) {
        let from = crate::damage::scripted::Source::uncredited(source.unwrap_or(CardId(0)), None, unit_source);
        hits = Redirect::immediately(state, from, hits);
    }
    let mut group = crate::damage::prevention::DamageGroup::default();
    let totals = prepare_damage_totals(state, source, unit_source, &mut group, hits.iter().copied());
    // Synchronous effect callbacks and callers already waiting for a response
    // cannot suspend. Standalone damage can retain the rest of the batch.
    let barriers = if source.is_none() && !state.has_pending_response() && state.phase != Phase::Over {
        group.finish_with_choices(state)
    } else {
        group.finish(state);
        smallvec::SmallVec::new()
    };
    for hit in hits.iter().filter(|hit| hit.draw_on_death) {
        if state.unit_index(hit.recipient).is_some_and(|index| totals[index].reduced > 0) {
            state.kill_credit.record_redirect_death_draw(hit.recipient);
        }
    }
    if !barriers.is_empty() {
        crate::damage::scripted::pending_barriers(state, barriers, &totals);
        return;
    }
    finish_damage_batch(state, source, unit_source, &totals);
}

pub(crate) fn finish_damage_batch(
    state: &mut GameState,
    source: Option<CardId>,
    unit_source: Option<crate::damage::prevention::UnitSource>,
    totals: &[crate::damage::prevention::DamageAmount],
) {
    let mut death_blows = 0;
    let lethal = source.is_some_and(|card| {
        card.def().card_type == CardType::Magic && card.def().keywords.has(Keywords::LETHAL)
    }) || unit_source.is_some_and(|unit| unit.is_lethal(state));
    for (index, &damage) in totals.iter().enumerate() {
        if damage.reduced <= 0 || state.phase == Phase::Over
            || crate::damage::prevention::prevents_batch(state, index)
        {
            continue;
        }
        death_blows |= apply_damage_by(state, index, damage.reduced, damage.times(), lethal, state.active_player);
    }
    if let Some(unit) = unit_source && totals.iter().any(|amount| amount.incoming() > 0) {
        unit.finish_damage(state);
    }
    finish_death_blows(state, death_blows);
    resume_fleeing(state);
}

fn resume_fleeing(state: &mut GameState) {
    if !state.site_triggers.fleeing.is_empty() {
        // This immediate damage API has no caller-supplied registry.
        crate::catalog::site_triggers::resume_fleeing::<false, _>(
            state, &*crate::RULES, &mut Vec::new(),
        );
    }
}

/// Called for each positive damage contribution, including simultaneous strikes.
pub(crate) fn replace_fire_damage(unit: &mut crate::state::Unit) -> bool {
    if unit.silenced || unit.is_disabled() {
        return false;
    }
    let Some(amount) = crate::damage::prevention::fire_replacement(unit.card) else { return false };
    unit.temp_power = unit.temp_power.saturating_add(amount);
    true
}

/// Only hostile targeting breaks a Ward. Damage and destruction spend it separately.
pub(crate) fn unit_ward_blocks(target: &mut Unit, actor: PlayerId) -> bool {
    target.controller != actor && consume_ward(target)
}

pub(crate) fn consume_ward(unit: &mut Unit) -> bool {
    if unit.ward && !unit.is_disabled() {
        unit.ward = false;
        return true;
    }
    false
}

/// Commit positive damage whose prevention has already been determined.
pub(crate) fn apply_resolved_damage(
    state: &mut GameState,
    index: usize,
    amount: i16,
    times: u8,
    lethal: bool,
) -> u8 {
    apply_damage_by(state, index, amount, times, lethal, state.active_player)
}

/// `amount` is the total of the damage that lands together, and `times` how often the unit takes damage.
pub(crate) fn apply_damage_by(
    state: &mut GameState, index: usize, amount: i16, times: u8, lethal: bool, dealer: PlayerId,
) -> u8 {
    let lethal = crate::damage::prevention::is_lethal(state, &state.units[index], lethal);
    apply_damage(state, index, amount, times, lethal, dealer)
}

/// Damage a player's Avatar takes along with one of that player's units. If it can be redirected
/// or prevented, it is dealt once the unit's own damage settles.
pub(crate) fn damage_controller(state: &mut GameState, source: &Unit, amount: i16, dealer: PlayerId) -> u8 {
    let Some(index) = state.avatar_of(source.controller).and_then(|avatar| state.unit_index(avatar.id)) else { return 0 };
    if !crate::damage::prevention::lands_in_full(state, index, source.card, amount) {
        crate::catalog::forced_travel::queue_damage(state, EffectCtx::from_unit(source), state.units[index].id, amount);
        return 0;
    }
    apply_damage(state, index, amount, 1, false, dealer)
}

/// Apply positive damage. A set bit indicates an Avatar that took a death blow.
fn apply_damage(state: &mut GameState, index: usize, amount: i16, times: u8, lethal: bool, dealer: PlayerId) -> u8 {
    let unit = state.units[index];
    if amount > 0 {
        crate::abilities_layer::on_damaged(state, unit.id);
        crate::causes::tell(state, crate::causes::Fact::Damage(unit.id, unit.damage.saturating_add(amount)));
    }
    if !unit.is_avatar {
        let mut death_blows = 0;
        if amount > 0 {
            if !state.holds_disable(&unit) {
                state.units[index].wake();
            }
            crate::catalog::minion_combat::on_unit_damaged(state, &unit, times);
            crate::catalog::minion_conditions::on_unit_damaged(state, index, times);
            death_blows = crate::catalog::equipment_rules::on_unit_damaged(state, unit.id, amount, dealer);
        }
        let lethal = amount > 0 && lethal;
        state.units[index].lethally_damaged |= lethal;
        if amount > 0 && crate::catalog::stitch::damage(state, index, amount, dealer) {
            return death_blows;
        }
        let damage = unit.damage.saturating_add(amount);
        let survives = !state.units[index].lethally_damaged && damage < state.unit_defence(&unit);
        state.units[index].damage = if survives
            && ((matches!(unit.card.mortality(),Some(crate::generated_rule_permissions::Mortality::HealSurvivingDamage{..}))
                && !unit.silenced && !unit.is_disabled())
                || crate::catalog::minion_modifiers::sawbones_heals(state, &unit))
        {
            match unit.card.mortality() {
                Some(crate::generated_rule_permissions::Mortality::HealSurvivingDamage {fully:false})=>unit.damage,
                _=>0,
            }
        } else {
            damage
        };
        return death_blows;
    }
    let death_blow = unit.deaths_door && unit.door_turn < state.turn;
    lose_avatar_life(state, unit.controller, amount);
    if death_blow { 1 << unit.controller } else { 0 }
}

pub(crate) fn finish_death_blows(state: &mut GameState, death_blows: u8) {
    crate::catalog::minion_combat::after_damage(state);
    let death_blows = crate::catalog::special_actions::defer_death_blows(state, death_blows);
    let death_blows = crate::catalog::permanent_actions::intercept_death_blows(state, death_blows);
    // Apply the event rule to actual death blows left after all replacements.
    if death_blows == 0b11 && state.tournament.ignore_simultaneous_death_blows {
        return;
    }
    if death_blows != 0 {
        state.phase = Phase::Over;
        state.winner = match death_blows {
            1 => Some(1),
            2 => Some(0),
            _ => None,
        };
    }
}

pub fn banish_minion(state: &mut GameState, unit_id: u16, with_cargo: bool) {
    let Some(index) = state.unit_index(unit_id) else { return };
    if state.units[index].is_avatar {
        return;
    }
    banish_unit(state, unit_id.try_into().expect("live minion ID"), with_cargo)
        .expect("banishment must preserve world invariants");
}

pub fn summon_token_at(
    state: &mut GameState,
    token_name: &str,
    controller: PlayerId,
    sq: u8,
    region: Region,
) -> Option<u16> {
    let id = place_token(state, crate::cards::card_by_name(token_name)?, controller, sq, region)?;
    // Callers set up a position with this. Nothing enters.
    #[cfg(debug_assertions)]
    crate::catalog::forced_travel::note_entered(state, &[id]);
    Some(id)
}

/// Summon a token during an effect. What its entry triggers follows once the effect settles.
#[cfg_attr(debug_assertions, track_caller)]
pub fn summon_token(
    state: &mut GameState,
    card: CardId,
    controller: PlayerId,
    sq: u8,
    region: Region,
) -> Option<u16> {
    let id = place_token(state, card, controller, sq, region)?;
    crate::catalog::forced_travel::queue_entry(state, id);
    Some(id)
}

/// Put a token in the realm. The caller resolves its entry.
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn place_token(
    state: &mut GameState,
    card: CardId,
    controller: PlayerId,
    sq: u8,
    region: Region,
) -> Option<u16> {
    let dest = Loc { sq, region };
    crate::summon::enter(state, card, controller, controller, dest)
}

pub(crate) fn summon_entry_bans(def: &CardDef, terrain: &crate::grid::TerrainMasks) -> u32 {
    if i16::from(def.attack.unwrap_or(0).max(0)) + i16::from(def.defence.unwrap_or(1).max(0)) >= 2 * crate::generated_rule_permissions::ENTRY_POWER {
        terrain.three_power_entry_bans | terrain.summon_bans
    } else {
        terrain.summon_bans
    }
}

pub(crate) fn valid_aura_anchor(sq: u8, wrap: bool) -> bool {
    let (x, y) = xy_of(sq);
    y < GRID_H && (wrap || (x + 1 < GRID_W && y + 1 < GRID_H))
}

pub(crate) fn flood_sites<const TRACE: bool>(
    state: &mut GameState, squares: u32, actor: PlayerId, duration: Duration, trace: &mut Vec<TraceHit>,
) {
    let reactions = apply_flood_sites(state, squares, actor, duration);
    crate::sites::rules::resolve_vindictive::<TRACE>(state, actor, &reactions, 1, HookKind::SiteModified, trace);
}

pub(crate) fn apply_flood_sites(
    state: &mut GameState, squares: u32, actor: PlayerId, duration: Duration,
) -> StackVec<(crate::state::Site, i16), { crate::grid::NUM_SQUARES }> {
    let mut affected = 0;
    for site in state.sites.iter().flatten() {
        if squares & bit(site.sq) != 0
            && !site.card.immutable_site()
            && !crate::catalog::minion_combat::site_protected_by_minion(state, site.sq)
        {
            affected |= bit(site.sq);
        }
    }
    if affected == 0 {
        return StackVec::new();
    }
    let reactions = crate::sites::rules::vindictive_reactions(state, actor, affected);
    let stamp = state.effect_timestamp();
    for site in state.sites.iter_mut().flatten() {
        if affected & bit(site.sq) != 0 {
            match duration {
                Duration::EndOfTurn => site.temporary_flood_at = Some(stamp),
                Duration::Permanent => site.flooded_at = Some(stamp),
            }
        }
    }
    state.refresh_ongoing_effects();
    reactions
}

/// Take a site away and put Rubble in its place. The caller gives the physical card its destination.
/// A site that leaves isn't destroyed by that, so nothing here can prevent it or react to it.
pub(crate) fn leave_rubble(state: &mut GameState, site: &Site) -> (CardId, PlayerId) {
    crate::resolution::death::keep_last_rites(state);
    if let Some((card,owner)) = site.foundation.and_then(|base|base.physical) { state.put_in_cemetery(owner, card); }
    crate::sites::play::create_rubble(state, site.owner, site.sq);
    (site.physical_card(), site.owner)
}

/// Sacrifice a site. Nothing prevents that, but what follows a destruction follows this too.
pub(crate) fn take_site_as_rubble<const TRACE: bool>(
    state: &mut GameState, sq: u8, player: PlayerId, trace: &mut Vec<TraceHit>,
) -> Option<(CardId, PlayerId)> {
    let site = state.sites.get(usize::from(sq)).copied().flatten().filter(|site| !site.is_rubble)?;
    let fallen = Fallen::new(state, bit(sq), player);
    let physical = leave_rubble(state, &site);
    fallen.react::<TRACE>(state, player, trace);
    Some(physical)
}

/// What sees sites leave, as it was before they did.
struct Fallen {
    vindictive: crate::stackvec::StackVec<(Site, i16), { crate::grid::NUM_SQUARES }>,
    roots: usize,
}

impl Fallen {
    fn new(state: &GameState, squares: u32, player: PlayerId) -> Self {
        Self {
            vindictive: crate::sites::rules::vindictive_reactions(state, player, squares),
            roots: state.sites.iter().flatten().filter(|site| {
                squares & bit(site.sq) != 0 && crate::catalog::site_modifiers::destroys_everything(state, site)
            }).count(),
        }
    }

    fn react<const TRACE: bool>(self, state: &mut GameState, player: PlayerId, trace: &mut Vec<TraceHit>) {
        crate::sites::rules::resolve_vindictive::<TRACE>(
            state, player, &self.vindictive, 7, HookKind::SiteDestroyed, trace,
        );
        for _ in 0..self.roots {
            crate::catalog::site_modifiers::destroy_everything::<TRACE>(state, player, trace);
        }
    }
}

/// The sites that this would destroy. The others are protected, or spend their Ward.
fn doomed_sites(state: &mut GameState, squares: u32, acting_player: PlayerId) -> u32 {
    let mut doomed = crate::ecs::geometry::squares(squares).filter(|&sq| {
        state.sites[usize::from(sq)].is_some_and(|site| !site.card.immutable_site())
            && !crate::catalog::minion_combat::protects_from_destruction(state, sq, acting_player)
    }).fold(0, |mask, sq| mask | bit(sq));
    for site in state.sites.iter_mut().flatten() {
        if doomed & bit(site.sq) != 0 && std::mem::take(&mut site.ward) {
            doomed &= !bit(site.sq);
        }
    }
    doomed
}

/// Destroy sites at the same time. Each of them sees the others go, so their order can't matter.
pub(crate) fn destroy_sites<const TRACE: bool>(
    state: &mut GameState, squares: u32, acting_player: PlayerId, trace: &mut Vec<TraceHit>,
) {
    let doomed = doomed_sites(state, squares, acting_player);
    let fallen = Fallen::new(state, doomed, acting_player);
    let cremated = crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    let cards: smallvec::SmallVec<[_; 4]> = crate::ecs::geometry::squares(doomed).filter_map(|sq| {
        // Destroyed Rubble is replaced by new Rubble, so a flood on it and control of it are lost.
        // It has no card to move.
        let site = state.sites[usize::from(sq)]?;
        let physical = leave_rubble(state, &site);
        (!site.is_rubble_token()).then_some(physical)
    }).collect();
    // Only a Crematory that stopped with these sites has to be remembered.
    state.cremating |= cremated && !crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    for (card, owner) in cards {
        state.put_in_cemetery(owner, card);
    }
    fallen.react::<TRACE>(state, acting_player, trace);
}

pub(crate) fn destroy_site<const TRACE: bool>(
    state: &mut GameState, sq: u8, acting_player: PlayerId, trace: &mut Vec<TraceHit>,
) {
    destroy_sites::<TRACE>(state, bit(sq), acting_player, trace);
}

/// A site sacrificed by an effect still triggers destruction, but ignores
/// prevention. A cost that needs to retain the physical card until later
/// uses `take_site_as_rubble` directly.
pub(crate) fn sacrifice_site<const TRACE: bool>(
    state: &mut GameState, sq: u8, player: PlayerId, trace: &mut Vec<TraceHit>,
) -> bool {
    if state.sites[usize::from(sq)].is_none_or(|site| site.controller != player) {
        return false;
    }
    let cremated = crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    let Some((card, owner)) = take_site_as_rubble::<TRACE>(state, sq, player, trace) else { return false };
    // Only a Crematory that stopped with this site has to be remembered.
    state.cremating |= cremated && !crate::catalog::site_triggers::banish_instead_of_cemetery(state);
    state.put_in_cemetery(owner, card);
    true
}

pub fn conjure_artifact_for(
    state: &mut GameState,
    name: &str,
    controller: PlayerId,
    sq: u8,
    region: Region,
    carried_by: Option<u16>,
) {
    if let Some(card) = crate::cards::card_by_name(name) {
        conjure_artifact(state, card, controller, sq, region, carried_by);
    }
}

pub(crate) fn conjure_artifact(
    state: &mut GameState,
    card: CardId,
    controller: PlayerId,
    sq: u8,
    region: Region,
    carried_by: Option<u16>,
) {
    if state.next_id == 0 {
        return;
    }
    let _ = spawn_one(state, NewEntity::Artifact(Artifact {
        id: 0,
        card,
        owner: controller,
        controller,
        sq,
        region,
        carried_by,
        facing: 0,
        tapped: false,
    }));
}

pub fn conjure_treasure_at(state: &mut GameState, controller: PlayerId, sq: u8, region: Region) {
    conjure_artifact(state, crate::generated_rule_permissions::TREASURE_TOKEN, controller, sq, region, None);
}

/// Apply exactly one operand. A random selection resumes this instruction,
/// whereas a draw or pending discard retains the unexecuted suffix.
pub(crate) fn apply_hook_instruction<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    ops: &[EffectOp],
    mut selected: Option<u16>,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let (&op, tail) = ops.split_first().expect("nonempty hook instruction");
    if selected.is_none() && let Some(kind) = random_outcome(op) {
        let candidates: Vec<u16> = match kind {
            EffectOutcome::Site => state.sites.iter().enumerate()
                .filter(|&(_, site)| site.is_some_and(|s| !s.is_rubble && s.controller != ctx.controller))
                .map(|(sq, _)| sq as u16).collect(),
            EffectOutcome::Artifact => state.artifacts.iter().map(|artifact| artifact.id)
                .chain(crate::catalog::zone_choices::artifact_units_where(state, |_| true)).collect(),
            EffectOutcome::Discard { .. } => unreachable!("separate discard instruction"),
        };
        if candidates.is_empty() {
            match kind {
                EffectOutcome::Site => selected = Some(u16::from(ctx.sq)),
                EffectOutcome::Artifact => return true,
                EffectOutcome::Discard { .. } => unreachable!("separate discard instruction"),
            }
        } else {
            selected = crate::random::determine_effect(state, *ctx, kind, &candidates, ops);
            if selected.is_none() {
                return false;
            }
        }
    }
    match op {
        EffectOp::DealDamage { amount, target } => {
            let targets = collect_targets(state, ctx, target);
            if ctx.source_card.def().card_type != CardType::Magic && amount > 0 {
                for &id in &targets {
                    state.kill_credit.record(crate::ecs::credit::Cause::Damage, ctx.source_unit, Some(id));
                }
            }
            deal_damage_from_effect(state, ctx, targets.into_iter().map(|id| (id, amount)));
        }
        EffectOp::DamageSite { amount, at } => {
            let sq = resolve_loc(state, ctx, at, selected);
            let least = ctx.source_unit.and_then(|id| state.unit_index(id))
                .and_then(|index| crate::catalog::artifacts_avatars::panpipes_minimum_damage(state, &state.units[index]));
            damage_site(state, sq, if amount > 0 { amount.max(least.unwrap_or(0)) } else { amount }, ctx);
            if amount > 0 && ctx.source_card.def().cast_type() == CardType::Minion
                && state.sites.get(usize::from(sq)).is_some_and(|site| {
                    site.is_some_and(|site| !site.is_rubble)
                })
                && let Some(slot) = ctx.source_unit.and_then(|id| state.unit_index(id))
            {
                state.units[slot].interact();
            }
        }
        EffectOp::Heal { amount, target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id) {
                    heal_unit(state, idx, Healing::Amount(amount));
                }
            }
        }
        EffectOp::DrawSpellbook { count, who } => {
            match who {
                Who::Controller => crate::resolution::draw::cards::<TRACE>(state, ctx.controller, crate::engine::DeckChoice::Spellbook, count as usize, trace),
                Who::Opponent => crate::resolution::draw::cards::<TRACE>(state, 1 - ctx.controller, crate::engine::DeckChoice::Spellbook, count as usize, trace),
                Who::Both => {
                    crate::resolution::draw::cards::<TRACE>(state, 0, crate::engine::DeckChoice::Spellbook, count as usize, trace);
                    crate::resolution::draw::cards::<TRACE>(state, 1, crate::engine::DeckChoice::Spellbook, count as usize, trace);
                }
            }
        }
        EffectOp::MillSpellbook { count } => {
            mill_spellbook(state, ctx.controller, count as usize);
        }
        EffectOp::DrawAtlas { count, who } => {
            match who {
                Who::Controller => crate::resolution::draw::cards::<TRACE>(state, ctx.controller, crate::engine::DeckChoice::Atlas, count as usize, trace),
                Who::Opponent => crate::resolution::draw::cards::<TRACE>(state, 1 - ctx.controller, crate::engine::DeckChoice::Atlas, count as usize, trace),
                Who::Both => {
                    crate::resolution::draw::cards::<TRACE>(state, 0, crate::engine::DeckChoice::Atlas, count as usize, trace);
                    crate::resolution::draw::cards::<TRACE>(state, 1, crate::engine::DeckChoice::Atlas, count as usize, trace);
                }
            }
        }
        EffectOp::DrawCounted(rule) => crate::resolution::draw::counted::<TRACE>(state, ctx, rule, trace),
        EffectOp::GainMana { amount, who } => {
            let mut add_mana = |p: PlayerId| {
                state.gain_mana(p, amount);
            };
            match who {
                Who::Controller => add_mana(ctx.controller),
                Who::Opponent => add_mana(1 - ctx.controller),
                Who::Both => {
                    add_mana(0);
                    add_mana(1);
                }
            }
        }
        EffectOp::SummonToken {
            token,
            count,
            at,
        } => {
            let sq = resolve_loc(state, ctx, at, selected);
            for _ in 0..count {
                summon_token(state, token, ctx.controller, sq, Region::Surface);
            }
        }
        EffectOp::ModifyPower {
            delta,
            duration,
            target,
        } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[idx])
                {
                    match duration {
                        Duration::EndOfTurn => {
                            state.units[idx].temp_power =
                                state.units[idx].temp_power.saturating_add(delta);
                        }
                        Duration::Permanent => {
                            state.units[idx].power_mod =
                                state.units[idx].power_mod.saturating_add(delta);
                        }
                    }
                }
            }
            state.refresh_ongoing_effects();
        }
        EffectOp::GrantKeyword {
            kw,
            duration,
            target,
        } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[idx])
                {
                    let unit = &state.units[idx];
                    if kw & Keywords::STEALTH != 0 && !unit.is_avatar && !unit.is_disabled()
                        && (ctx.source_card.def().card_type != CardType::Magic
                            || !state.unit_protected_from_non_unit(unit))
                    {
                        state.units[idx].stealth = true;
                    }
                    let kw = kw & !Keywords::STEALTH;
                    match duration {
                        Duration::EndOfTurn => state.units[idx].temp_keywords.0 |= kw,
                        Duration::Permanent => state.units[idx].extra_keywords.0 |= kw,
                    }
                }
            }
            if kw & (Keywords::WATERBOUND | Keywords::LANDBOUND | Keywords::SPELLCASTER
                | Keywords::STEALTH) != 0
            {
                state.refresh_ongoing_effects();
            }
        }
        EffectOp::RemoveStealth { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(index) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[index])
                {
                    state.units[index].stealth = false;
                }
            }
        }
        EffectOp::KillUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id)
                    && !state.units[idx].is_avatar
                    && !state.units[idx].marked_for_death
                {
                    state.units[idx].request_destruction();
                }
            }
        }
        EffectOp::BanishUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                banish_minion(state, id, false);
            }
        }
        EffectOp::BounceUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(index) = state.unit_index(id)
                    && !state.units[index].is_avatar
                {
                    extract_unit_at(state, index, UnitDestination::Hand)
                        .expect("bounce must preserve world invariants");
                }
            }
        }
        EffectOp::TapUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id) {
                    state.units[idx].tapped = true;
                }
            }
        }
        EffectOp::UntapUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id) {
                    state.untap_at(idx);
                }
            }
        }
        EffectOp::DisableUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[idx]) {
                    state.units[idx].disabled = true;
                }
            }
            state.refresh_ongoing_effects();
        }
        EffectOp::SilenceUnit { target } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id)
                    && !state.unit_cannot_be_modified(&state.units[idx]) {
                    state.units[idx].ongoing_silence = false;
                    state.units[idx].silenced = true;
                }
            }
            state.refresh_ongoing_effects();
        }
        EffectOp::Dispel => {
            let Some(sq) = ctx.target_sq else { return true };
            let at = Loc { sq, region: ctx.region };
            crate::ecs::lifecycle::dispel_at(state, at)
                .expect("Dispel must have capacity for its cemetery transfers");
        }
        EffectOp::DepthTarget(region) => crate::movement::subsurface::target_card::<TRACE>(state, ctx, region, trace),
        EffectOp::DepthSite(region) => crate::movement::subsurface::target_site::<TRACE>(state, ctx, region, trace),
        EffectOp::RealmFlood => crate::sites::flood::flood_realm::<TRACE>(state, ctx.controller, trace),
        EffectOp::TheFlood => {
            if let Some(crate::generated_rule_permissions::SpellSequence::FloodRealmAndSubmerge{spare_one_per_type})=ctx.source_card.spell_sequence(){
                crate::sites::flood::begin::<TRACE>(state,ctx.controller,spare_one_per_type,trace);
            }
        }
        EffectOp::WrathOfTheSea => {
            let terrain = state.terrain_masks();
            let mut water = terrain.water;
            let mut neighbors = 0;
            while water != 0 {
                let sq = water.trailing_zeros() as u8;
                water &= water - 1;
                neighbors |= crate::grid::adjacent_mask(sq, terrain.wrap);
            }
            flood_sites::<TRACE>(state, neighbors & terrain.land, ctx.controller, Duration::EndOfTurn, trace);
            let water = state.terrain_masks().water;
            crate::movement::subsurface::occupants::<TRACE>(state, ctx.controller, water, Region::Underwater, Default::default(), trace);
        }
        EffectOp::FloodSite { at } => {
            let sq = resolve_loc(state, ctx, at, selected);
            if (sq as usize) < state.sites.len() {
                flood_sites::<TRACE>(state, bit(sq), ctx.controller, Duration::Permanent, trace);
            }
        }
        EffectOp::DestroySite { at } => {
            let sq = resolve_loc(state, ctx, at, selected);
            destroy_site::<TRACE>(state, sq, ctx.controller, trace);
        }
        EffectOp::DestroyRandomArtifact => {
            let id = selected.expect("resolved random artifact");
            if let Some(index) = state.artifacts.iter().position(|artifact| artifact.id == id) {
                remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder)
                    .expect("destroyed artifact must fit in its owner's cemetery");
            } else {
                kill_unit_id(state, id);
            }
        }
        EffectOp::DiscardRandom { count, who } => {
            if run_random_discards::<TRACE>(state, ctx, count, who, tail, trace) {
                return false;
            }
        }
        EffectOp::GainLife { amount, who } | EffectOp::LoseLife { amount, who } => {
            for player in 0..2 {
                let recipient = match who {
                    Who::Controller => player == ctx.controller,
                    Who::Opponent => player != ctx.controller,
                    Who::Both => true,
                };
                if recipient && matches!(op, EffectOp::LoseLife { .. }) {
                    lose_life_from_effect(state, ctx, player, amount);
                } else if recipient && !ctx.avatar_is_protected(state, player) {
                    gain_avatar_life(state, player, amount);
                }
            }
        }
        EffectOp::ForceRegion { target, region } => {
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id) {
                    state.relocate_unit(idx, state.units[idx].sq, region, false);
                }
            }
        }
        EffectOp::MoveTo { target, dest } => {
            let sq = resolve_loc(state, ctx, dest, selected);
            for id in collect_targets(state, ctx, target) {
                if let Some(idx) = state.unit_index(id) {
                    state.relocate_unit(idx, sq, state.units[idx].region, false);
                }
            }
        }
        EffectOp::ConjureTreasure { count, at } => {
            let sq = resolve_loc(state, ctx, at, selected);
            for _ in 0..count {
                conjure_treasure_at(state, ctx.controller, sq, Region::Surface);
            }
        }
    }
    if crate::resolution::draw::pending(state).is_some() {
        if !tail.is_empty() {
            crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::Effects { ctx: *ctx, ops: tail.to_vec() });
        }
        return false;
    }
    true
}

fn run_random_discards<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    count: u8,
    who: Who,
    remaining: &[EffectOp],
    trace: &mut Vec<TraceHit>,
) -> bool {
    let owner = if ctx.controller == 0 { Who::Controller } else { Who::Opponent };
    let other = if ctx.controller == 0 { Who::Opponent } else { Who::Controller };
    let players: &[(PlayerId, Who)] = match who {
        Who::Controller => &[(ctx.controller, who)],
        Who::Opponent => &[(1 - ctx.controller, who)],
        Who::Both => &[(0, owner), (1, other)],
    };
    for (position, &(victim, who)) in players.iter().enumerate() {
        for rest in (0..count).rev() {
            let continuation = crate::random::Continuation::Effect {
                ctx: *ctx, outcome: EffectOutcome::Discard { victim },
            };
            if let Some(chosen) = crate::random::determine_discard(state, victim, continuation) {
                crate::random::discard_chosen::<TRACE>(state, victim, chosen, trace);
            } else if let Some(prompt) = state.random_prompt.as_mut() {
                let instructions = (rest > 0).then_some(EffectOp::DiscardRandom { count: rest, who })
                    .into_iter()
                    .chain(players.get(position + 1).map(|&(_, next)| EffectOp::DiscardRandom { count, who: next }))
                    .chain(remaining.iter().copied())
                    .collect();
                prompt.defer_effect(instructions);
                return true;
            } else {
                break;
            }
        }
    }
    false
}

fn random_outcome(op: EffectOp) -> Option<EffectOutcome> {
    match op {
        EffectOp::DestroyRandomArtifact => Some(EffectOutcome::Artifact),
        EffectOp::DamageSite { at, .. }
        | EffectOp::SummonToken { at, .. }
        | EffectOp::FloodSite { at }
        | EffectOp::DestroySite { at }
        | EffectOp::MoveTo { dest: at, .. }
        | EffectOp::ConjureTreasure { at, .. } if at == OpLoc::RandomEnemySite => Some(EffectOutcome::Site),
        _ => None,
    }
}

#[cfg(test)]
mod relocation_tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::ecs::relocate::MoveFault;
    use crate::ecs::world::{Location, UnitId};
    use crate::engine::{DeckSpec, create_game_with_first};

    #[test]
    fn forced_relocation_checks_bounds_and_identity_before_committing() {
        let deck = DeckSpec {
            avatar: card_by_name("Sorcerer").unwrap(),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game_with_first([deck.clone(), deck], 42, 0);
        let avatar = *state.avatar_of(0).unwrap();
        let invalid = Loc { sq: u8::MAX, region: Region::Surface };
        assert!(Location::try_from(invalid).is_err());
        move_unit_to(&mut state, avatar.id, invalid.sq, invalid.region);
        assert!(!step_toward_sq(&mut state, 0, avatar.id, invalid.sq));

        let destination = Location::try_from(Loc { sq: 7, region: Region::Surface }).unwrap();
        let missing = UnitId::try_from(u16::MAX).unwrap();
        assert_eq!(try_move_unit_to(&mut state, missing, destination), Err(MoveFault::MissingUnit(missing)));
        assert_eq!(state.avatar_of(0).unwrap().sq, avatar.sq);

        try_move_unit_to(&mut state, UnitId::try_from(avatar.id).unwrap(), destination).unwrap();
        assert_eq!(state.avatar_of(0).unwrap().sq, 7);
    }
}
