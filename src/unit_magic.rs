//! Unit-cast magic validation and resolution, independent of the card's zone.

use crate::catalog::book_of_blessings::Deferred;
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::lifecycle::DispelPlan;
use crate::effects::{
    EffectCtx, EffectOp, HookKind, ScriptRegistry, TargetSpec, TraceHit,
};
use crate::engine::{Action, PromptReply, CastTarget, DisplaceTarget, SwapTarget, check_state_based_with, resolve_magic};
use crate::generated_effects::{CARD_IR, casts_from_cemetery, declares_x};
use crate::grid::{Loc, Region};
use crate::movement::{MovePath, Walk, steps_from};
use crate::engine::MovementTarget;
use crate::stackvec::StackVec;
use crate::state::{Artifact, GameState, Phase, PlayerId, Unit};

pub(crate) struct MagicRequest {
    pub caster_id: u16,
    pub origin: Option<Loc>,
    pub target_sq: Option<u8>,
    pub target_unit: Option<u16>,
    pub x: Option<u16>,
    pub movement: Option<MovementTarget>,
    pub displace: Option<DisplaceTarget>,
    pub swap: Option<(SwapTarget, SwapTarget)>,
}

impl MagicRequest {
    fn untargeted(caster_id: u16) -> Self {
        Self {
            caster_id, origin: None, target_sq: None, target_unit: None,
            x: None, movement: None, displace: None, swap: None,
        }
    }

    pub fn from_cast_target(caster_id: u16, target: CastTarget) -> Option<Self> {
        let mut request = Self::untargeted(caster_id);
        match target {
            CastTarget::Magic { target_sq, target_unit } => {
                request.target_sq = target_sq;
                request.target_unit = target_unit;
            }
            CastTarget::MagicWithX { x } => request.x = Some(x),
            CastTarget::Movement(geometry) => request.movement = Some(geometry),
            CastTarget::Displace(object) => request.displace = Some(object),
            CastTarget::Swap { first, second } => request.swap = Some((first, second)),
            _ => return None,
        }
        Some(request)
    }

    pub fn from_action(caster_id: u16, action: Action) -> Self {
        let target = match action {
            Action::CastMagic { target_sq, target_unit, .. } => CastTarget::Magic { target_sq, target_unit },
            Action::CastMagicWithX { x, .. } => CastTarget::MagicWithX { x },
            _ => unreachable!("hand magic"),
        };
        Self::from_cast_target(caster_id, target).expect("magic target")
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct PreparedMagic {
    ctx: EffectCtx,
    /// Preserve the actual payment if the hand card supplies a different spell.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    original: Option<CardId>,
    cost: u16,
    access: u16,
    from_cemetery: bool,
    caster: Option<usize>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    artifact_caster: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    site_caster: Option<crate::casting::site_spellcaster::SiteCaster>,
    resolution: Resolution,
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "Deferred::is_empty")
    )]
    pub(crate) blessings: Deferred,
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "std::ops::Not::not")
    )]
    copied: bool,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Resolution {
    ReleaseHounds,
    Displacement(MovementTarget),
    Earthquake,
    Displace { caster_id: u16, target: DisplaceTarget },
    Swap { caster_id: u16, first: SwapTarget, second: SwapTarget },
    MurderOfCrows,
    SecondWind,
    Overpower,
    EnduringFaith,
    Replication,
    Detonate,
    Smite,
    Chaoswish,
    WarpSpasm,
    Spell { x: u16 },
}

fn same_spell_target(a: CastTarget, b: CastTarget) -> bool {
    match (a, b) {
        (
            CastTarget::Magic { target_sq: a_sq, target_unit: Some(a_unit) },
            CastTarget::Magic { target_sq: b_sq, target_unit: Some(b_unit) },
        ) => a_unit == b_unit && (a_sq == b_sq || a_sq.is_none() || b_sq.is_none()),
        _ => a == b,
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct FinalZone {
    card: CardId,
    owner: PlayerId,
    pub(crate) banish: bool,
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "std::ops::Not::not")
    )]
    pub(crate) copied: bool,
    /// The unit that cast the spell, for "after X casts" triggers.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    caster: Option<u16>,
}

impl FinalZone {
    pub(crate) fn card(self) -> CardId { self.card }

    /// A paid spell that goes to its owner's cemetery once it has resolved.
    pub(crate) fn spell(card: CardId, owner: PlayerId) -> Self {
        Self { card, owner, banish: false, copied: false, caster: None }
    }

    /// A spell on the storyline: a paid card, or a copy that leaves nothing behind.
    pub(crate) fn resolved(card: CardId, owner: PlayerId, copied: bool) -> Self {
        Self { card, owner, banish: false, copied, caster: None }
    }

    pub(crate) fn transfer(self, state: &mut GameState) {
        if self.copied {
            return;
        }
        if let Some(caster) = self.caster {
            crate::catalog::minion_drags::after_cast(state, caster);
        }
        if self.banish {
            state.players[usize::from(self.owner)].banished.push(self.card);
        } else {
            state.put_in_cemetery(self.owner, self.card);
        }
    }

    pub(crate) fn after_deaths(self, state: &mut GameState) {
        if self.copied {
            return;
        }
        if state.death_flow.is_some() {
            let owner = state.frame_ids.allocate_frame().expect("available resolving Magic frame ID");
            crate::resolution::death::attach_caller(
                state,
                Some(owner),
                crate::resolution::death::Continuation::MagicFinalZone(self),
            );
        } else {
            self.transfer(state);
        }
    }
}

/// Overpower chooses an ally on resolution. It has no declaration target.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Overpower {
    player: PlayerId,
    zone: FinalZone,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Deferred::is_empty"))]
    blessings: Deferred,
}

impl AccessPayload for Overpower {
    fn player(self) -> PlayerId { self.player }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        for unit in &state.units {
            if unit.controller == player {
                offer(Action::ChooseUnit { unit_id: unit.id });
            }
        }
    }
}

impl Overpower {
    pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
    ) -> Result<(), &'static str> {
        let Action::ChooseUnit { unit_id } = action else {
            return Err("choose an ally for Overpower");
        };
        let index = state.unit_index(unit_id).ok_or("missing ally")?;
        if state.units[index].controller != player {
            return Err("choose an ally for Overpower");
        }
        let spell = state.spell_prompts.overpower.as_ref().expect("pending Overpower").payload();
        let Some(crate::generated_rule_permissions::SpellPlan::AllyPowerThisTurn{power})=spell.zone.card().spell_plan() else {return Err("missing power rule")};
        AccessPrompt::complete(&mut state.spell_prompts.overpower, player, action, "illegal Overpower choice")?;
        spell.blessings.ward_chosen::<TRACE>(state, player, unit_id, trace);
        if !state.unit_cannot_be_modified(&state.units[index]) {
            let unit = &mut state.units[index];
            unit.temp_power = unit.temp_power.saturating_add(power);
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        spell.zone.after_deaths(state);
        Ok(())
    }
}

pub(crate) fn offer_cemetery(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for (cemetery_idx, &card) in state.controlled_cemetery(player)
        .iter()
        .enumerate()
    {
        if casts_from_cemetery(card) {
            for caster in &state.units {
                for origin in crate::casting::permanent::cast_origins(state, caster, card) {
                    let target = crate::engine::CastTarget::Magic { target_sq: None, target_unit: None };
                    let mut request = MagicRequest::from_cast_target(caster.id, target).expect("Magic request");
                    request.origin = origin;
                    if PreparedMagic::prepare(state, player, card, request, MagicPayment::Cemetery).is_ok() {
                        out.push(match origin {
                            Some(origin) => Action::CastSpellFrom {
                                source: crate::engine::CastSource::Cemetery(cemetery_idx),
                                caster_id: caster.id,
                                origin, target,
                            },
                            None => Action::CastCemeteryMagic { cemetery_idx, caster_id: caster.id },
                        });
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct SecondWindChoice {
    player: PlayerId,
}

impl AccessPayload for SecondWindChoice {
    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player {
            return;
        }
        let terrain = state.terrain_masks();
        for unit in state
            .units
            .iter()
            .filter(|unit| can_take_step(unit, player))
        {
            for dest in steps_from(state, unit, terrain) {
                offer(Action::ChooseUnitStep {
                    unit_id: unit.id,
                    dest,
                });
            }
        }
    }
}

fn can_take_step(unit: &Unit, player: PlayerId) -> bool {
    unit.controller == player && !unit.is_avatar && !unit.is_disabled() && !unit.marked_for_death
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct SecondWind {
    zone: FinalZone,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Deferred::is_empty"))]
    blessings: Deferred,
    choice: Option<AccessPrompt<SecondWindChoice>>,
    walk: Option<Walk>,
}

impl SecondWind {
    fn start(state: &mut GameState, player: PlayerId, zone: FinalZone, blessings: Deferred) {
        let choice = SecondWindChoice { player };
        let terrain = state.terrain_masks();
        let has_steps = state.units.iter().any(|unit| {
            can_take_step(unit, player) && steps_from(state, unit, terrain).next().is_some()
        });
        if !has_steps {
            zone.transfer(state);
            return;
        }
        state.second_wind = Some(Box::new(Self {
            zone,
            blessings,
            choice: Some(AccessPrompt::new(state, choice)),
            walk: None,
        }));
    }

    pub(crate) fn chooser(&self) -> Option<PlayerId> {
        self.choice.as_ref().map(AccessPrompt::player)
    }

    pub(crate) fn offer(&self, player: PlayerId, out: &mut Vec<Action>) {
        if let Some(choice) = &self.choice {
            choice.actions(player, out);
        }
    }

    pub(crate) fn respond<const TRACE: bool>(
        state: &mut GameState,
        player: PlayerId,
        action: Action,
        trace: &mut Vec<TraceHit>,
    ) -> Result<(), &'static str> {
        let illegal_step = "illegal Second Wind step";
        let Action::ChooseUnitStep { unit_id, dest } = action else {
            return Err("choose a Second Wind step");
        };
        let slot = state.unit_index(unit_id).ok_or(illegal_step)?;
        let unit = &state.units[slot];
        let wind = state.second_wind.as_ref().expect("pending Second Wind");
        if wind.chooser() != Some(player)
            || !can_take_step(unit, player)
            || !steps_from(state, unit, state.terrain_masks()).any(|step| step == dest)
        {
            return Err(illegal_step);
        }
        let path = MovePath::from_steps(&[dest]).ok_or(illegal_step)?;
        let wind = state.second_wind.as_mut().expect("pending Second Wind");
        AccessPrompt::complete(&mut wind.choice, player, action, illegal_step)?;
        wind.walk = Some(Walk::new(unit_id, path));
        let blessings = std::mem::take(&mut wind.blessings);
        blessings.ward_chosen::<TRACE>(state, player, unit_id, trace);
        Ok(())
    }

    /// Preserve any nested combat or death caller while the one-step spell waits.
    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let Some(pending) = state.second_wind.as_ref() else {
            return;
        };
        if state.phase != Phase::Over
            && (pending.chooser().is_some() || state.has_pending_response())
        {
            return;
        }
        if state.phase != Phase::Over
            && let Some(mut walk) = state.second_wind.as_mut().and_then(|wind| wind.walk.take())
        {
            let waiting = walk.run::<TRACE, R>(state, registry, trace).is_none();
            state
                .second_wind
                .as_mut()
                .expect("pending Second Wind")
                .walk = waiting.then_some(walk);
        }
        let pending = state.second_wind.as_ref().expect("pending Second Wind");
        if state.phase == Phase::Over || (pending.walk.is_none() && !state.has_pending_response()) {
            state
                .second_wind
                .take()
                .expect("completed Second Wind")
                .zone
                .transfer(state);
        }
    }
}

pub(crate) fn has_cast_permission(
    state: &GameState,
    caster: &Unit,
    card: CardId,
    _targeting: TargetSpec,
) -> bool {
    !state.spell_prohibited(card) && (state.next_id != 0 || !matches!(Resolution::declared_spell(card, 0), Resolution::WarpSpasm))
        && (crate::generated_effects::any_ally_can_cast(card)
            || crate::catalog::targeted_magic::permits_special_caster(state, caster, card)
            || state.permits_cast(caster, card))
}

pub(crate) fn uses_static_dispel(card: CardId, registry: &impl ScriptRegistry) -> bool {
    matches!(CARD_IR[card.0 as usize].on_cast, [EffectOp::Dispel])
        && registry.on_cast(card).is_none()
}

pub(crate) fn can_prepare_dispel(
    state: &GameState,
    owner: Option<PlayerId>,
    region: Region,
    target_sq: Option<u8>,
) -> bool {
    target_sq.is_none_or(|sq| {
        owner.map(TryInto::try_into).transpose()
            .is_ok_and(|owner| DispelPlan::prepare(state, Loc { sq, region }, owner).is_ok())
    })
}

/// The same terms govern both target enumeration and final payment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MagicPayment {
    Physical,
    Document,
    Cemetery,
    Plundered,
    PaidCopy,
    FreeCopy,
    FreeCard,
}

impl MagicPayment {
    pub(crate) fn is_free(self) -> bool {
        matches!(self, Self::FreeCopy | Self::FreeCard)
    }
}

impl PreparedMagic {
    /// A single minion selected as part of the declaration, before any effect resolves.
    pub(crate) fn single_declared_minion(self) -> Option<u16> {
        match self.resolution {
            Resolution::Displace { target: DisplaceTarget::Minion { unit_id, .. }, .. } => Some(unit_id),
            Resolution::Displace { .. } | Resolution::Swap { .. } => None,
            _ => match crate::catalog::magic::target_spec(self.ctx.source_card) {
                TargetSpec::Unit | TargetSpec::EnemyUnit | TargetSpec::AllyUnit
                | TargetSpec::EvilMinion | TargetSpec::UnitInRegion | TargetSpec::NearbyUnit
                | TargetSpec::NearbyMinion | TargetSpec::Smite | TargetSpec::MinionOrArtifact
                | TargetSpec::EvilAllyUnit | TargetSpec::Teleport | TargetSpec::TrialByWater
                | TargetSpec::Duel => {
                    self.ctx.target_unit
                }
                _ => None,
            },
        }
    }

    pub(crate) fn context(self) -> EffectCtx {
        self.ctx
    }

    pub(crate) fn artifact_caster(self) -> Option<u16> {
        self.artifact_caster
    }

    pub(crate) fn site_caster(self) -> Option<crate::casting::site_spellcaster::SiteCaster> {
        self.site_caster
    }

    pub(crate) fn from_site(
        ctx: EffectCtx, caster: crate::casting::site_spellcaster::SiteCaster, cost: u16,
    ) -> Self {
        Self {
            ctx, original: None, cost, access: 0, from_cemetery: false, caster: None, artifact_caster: None,
            site_caster: Some(caster),
            resolution: Resolution::declared_spell(ctx.source_card, 0), blessings: Deferred::default(), copied: false,
        }
    }

    fn orb_choice(self) -> Option<CastTarget> {
        match self.resolution {
            Resolution::Displace { target, .. } => Some(CastTarget::Displace(target)),
            Resolution::Swap { first, second, .. } => Some(CastTarget::Swap { first, second }),
            _ if self.ctx.target_sq.is_some() || self.ctx.target_unit.is_some() => {
                Some(CastTarget::Magic { target_sq: self.ctx.target_sq, target_unit: self.ctx.target_unit })
            }
            _ => None,
        }
    }

    pub(crate) fn orb_targets(
        self, state: &GameState, orb: &Artifact, mut offer: impl FnMut(CastTarget),
    ) {
        let Some(original) = self.orb_choice() else { return };
        self.orb_legal_targets(state, orb, |target| {
            if !same_spell_target(original, target) {
                offer(target);
            }
        });
    }

    fn orb_legal_targets(
        self, state: &GameState, orb: &Artifact, mut offer: impl FnMut(CastTarget),
    ) {
        let player = self.ctx.controller;
        let at = Loc { sq: orb.sq, region: orb.region };
        match self.resolution {
            Resolution::Displace { .. } => DisplaceTarget::choices(self.ctx.source_card,state, orb.id, player, at, |target| {
                offer(CastTarget::Displace(target));
            }),
            Resolution::Swap { .. } => crate::catalog::swap::offer(self.ctx.source_card,state, orb.id, player, at, &mut offer),
            Resolution::Smite => (),
            _ => {
                let caster = crate::casting::permanent::caster_at_artifact(state, player, orb);
                crate::actions::magic_targets_at_origin(state, &caster, self.ctx.source_card, |target_sq, target_unit| {
                    offer(CastTarget::Magic { target_sq, target_unit });
                });
            }
        }
    }

    pub(crate) fn copy_from_orb(
        mut self, state: &GameState, orb: &Artifact, target: Option<CastTarget>,
    ) -> Option<Self> {
        let target = target.or_else(|| self.orb_choice());
        if let Some(declared) = target {
            let mut valid = false;
            self.orb_legal_targets(state, orb, |offered| valid |= same_spell_target(declared, offered));
            if !valid {
                return None;
            }
        }
        self.ctx.sq = orb.sq;
        self.ctx.region = orb.region;
        self.ctx.source_unit = None;
        self.blessings = Deferred::default();
        self.caster = None;
        self.artifact_caster = Some(orb.id);
        self.site_caster = None;
        self.copied = true;
        match target {
            Some(CastTarget::Magic { target_sq, target_unit }) => {
                self.ctx.target_sq = target_sq;
                self.ctx.target_unit = target_unit;
            }
            Some(CastTarget::Displace(target)) => {
                self.resolution = Resolution::Displace { caster_id: orb.id, target };
            }
            Some(CastTarget::Swap { first, second }) => {
                self.resolution = Resolution::Swap { caster_id: orb.id, first, second };
            }
            _ => (),
        }
        Some(self)
    }

    pub(crate) fn cancel(self, state: &mut GameState, owner: PlayerId) {
        if crate::casting::costs::extra(self.ctx.source_card).is_some() {
            crate::casting::costs::take_targets(state, self.ctx.controller, self.ctx.source_card);
        }
        self.final_zone(owner).transfer(state);
    }

    pub(crate) fn paid_with(mut self, physical: CardId) -> Self {
        self.original = (physical != self.ctx.source_card).then_some(physical);
        self
    }

    pub(crate) fn final_zone(self, owner: PlayerId) -> FinalZone {
        FinalZone {
            card: self.original.unwrap_or(self.ctx.source_card),
            owner,
            banish: self.from_cemetery,
            copied: self.copied,
            caster: self.ctx.source_unit,
        }
    }

    pub(crate) fn copied(mut self) -> Self {
        self.copied = true;
        self
    }

    /// Validate the chosen caster, payment and targets before consuming the source card.
    pub fn new(
        state: &GameState,
        player: PlayerId,
        card: CardId,
        request: MagicRequest,
    ) -> Result<Self, &'static str> {
        Self::prepare(state, player, card, request, MagicPayment::Physical)
    }

    pub fn from_cemetery(
        state: &GameState,
        player: PlayerId,
        cemetery_idx: usize,
        caster_id: u16,
    ) -> Result<Self, &'static str> {
        let &card = state.controlled_cemetery(player)
            .get(cemetery_idx)
            .ok_or("invalid cemetery idx")?;
        if !casts_from_cemetery(card) {
            return Err("spell cannot be cast from the cemetery");
        }
        let request = MagicRequest::untargeted(caster_id);
        Self::prepare(state, player, card, request, MagicPayment::Cemetery)
    }

    pub(crate) fn prepare(
        state: &GameState,
        player: PlayerId,
        card: CardId,
        request: MagicRequest,
        payment: MagicPayment,
    ) -> Result<Self, &'static str> {
        let access = if matches!(payment, MagicPayment::Cemetery | MagicPayment::Document) {
            u16::from(crate::collection::access_cost(state))
        } else {
            0
        };
        let MagicRequest {
            caster_id,
            origin,
            target_sq,
            target_unit,
            x,
            movement,
            displace,
            swap,
        } = request;
        let def = card.def();
        if def.card_type != CardType::Magic {
            return Err("not a magic spell");
        }
        if crate::generated_effects::is_combat_spell(card) {
            return Err("spell requires an attack response");
        }
        let index = state.unit_index(caster_id);
        let artifact;
        let caster = if let Some(index) = index {
            let unit = &state.units[index];
            if unit.controller != player || unit.is_disabled() || unit.silenced || unit.marked_for_death {
                return Err("illegal caster");
            }
            unit
        } else if let Some(source) = crate::casting::permanent::artifact_caster(state, player, caster_id, card) {
            artifact = crate::casting::permanent::caster_at_artifact(state, player, source);
            &artifact
        } else {
            return Err("no caster");
        };
        if origin.is_some() && crate::combat::projectile::is_projectile_spell(card) {
            return Err("the projectile chooses its origin during resolution");
        }
        let location = crate::casting::permanent::cast_location(state, caster, origin)
            .ok_or("the caster does not occupy the declared origin")?;
        crate::casting::costs::validate(
            state, player, card, caster_id, origin, target_unit,
        )?;
        let target_caster = if origin.is_some() {
            Unit { sq: location.sq, region: location.region, footprint: None, ..*caster }
        } else {
            *caster
        };
        let life_difference = crate::generated_effects::life_difference_cost(card);
        if crate::catalog::area_effects::has_ordered_sites(card)
            && (target_sq.is_some() || target_unit.is_some())
        {
            return Err("spell has no targets");
        }
        let variable_cost = declares_x(card);
        let cost = if payment.is_free() {
            match (variable_cost, x) {
                (true, Some(0)) | (false, None) => 0,
                (true, _) => return Err("a free X-cost spell requires X to be zero"),
                (false, Some(_)) => return Err("spell has no supported variable cost"),
            }
        } else {
            let price = crate::courts::cast_price(state, player, def, location, index.map(|_| caster));
            let cost = if life_difference {
                if x.is_some() {
                    return Err("spell has no supported variable cost");
                }
                let x_diff = state
                    .avatar_of(0)
                    .zip(state.avatar_of(1))
                    .map_or(0, |(a, b)| a.life.abs_diff(b.life));
                price.with_variable(x_diff).ok_or("not enough mana")?
            } else {
                match (variable_cost, x) {
                    (true, Some(x)) => price.with_variable(x).ok_or("not enough mana")?,
                    (true, None) => return Err("declare X for variable-cost spell"),
                    (false, Some(_)) => return Err("spell has no supported variable cost"),
                    (false, None) => price.fixed(),
                }
            };
            let cost = crate::casting::costs::declared_price(state, card, cost);
            if !crate::casting::costs::budget_after_access(state, player, access)
                .is_some_and(|available| available >= cost)
            {
                return Err(if payment == MagicPayment::Cemetery
                    && crate::casting::costs::budget(state, player) >= cost
                {
                    "not enough mana for cemetery access"
                } else {
                    "not enough mana"
                });
            }
            if payment != MagicPayment::Plundered
                && !state.thresholds_of(player).meets(def.thresholds)
                && !crate::catalog::artifacts_avatars::mix_ignores_threshold(state, caster_id, def)
            {
                return Err("threshold not met");
            }
            cost
        };
        let targeting = crate::catalog::magic::target_spec(card);
        if targeting == TargetSpec::Smite && index.is_none() {
            return Err("Smite requires a unit caster");
        }
        if index.is_some() && payment != MagicPayment::Document && !has_cast_permission(state, caster, card, targeting) {
            return Err("unit cannot cast spells");
        }
        let declared = Resolution::declared_spell(card, x.unwrap_or(0));
        if state.next_id == 0 && matches!(declared, Resolution::WarpSpasm) {
            return Err("entity IDs exhausted");
        }
        if (targeting == TargetSpec::None || crate::combat::projectile::is_projectile_spell(card))
            && (target_sq.is_some() || target_unit.is_some())
        {
            return Err("spell has no targets");
        }
        if let Some(displacement) = &movement {
            if !displacement.valid(state, player, targeting) {
                return Err("illegal choice for movement spell");
            }
        } else if matches!(
            targeting,
            TargetSpec::WaterLine | TargetSpec::CardinalDirection | TargetSpec::SquareRotation
        ) {
            return Err("spell requires a movement choice");
        }
        let mut target_unit = target_unit;
        if movement.is_none() && targeting != TargetSpec::None
            && !matches!(targeting, TargetSpec::Swap | TargetSpec::Displace)
        {
            let mut valid = false;
            // Older direct callers named only a square. Bind a stable identity
            // if exactly one visible artifact is legal there. Offers always
            // name the object so a reaction cannot change which one was chosen.
            let by_square = targeting == TargetSpec::NearbyArtifactOrDisabledMinion
                && target_unit.is_none() && target_sq.is_some();
            let mut sole = None;
            let mut ambiguous = false;
            crate::actions::magic_targets_at_origin(state, &target_caster, card, |sq, unit| {
                if by_square && sq == target_sq {
                    ambiguous |= sole.is_some();
                    sole = unit;
                }
                valid |= target_unit == unit
                    && (target_sq == sq
                        || (target_sq.is_none() && unit.is_some() && (targeting.unit_square_is_optional()
                            || matches!(targeting, TargetSpec::Unit | TargetSpec::EnemyUnit | TargetSpec::AllyUnit))));
            });
            if sole.is_some() && !ambiguous {
                target_unit = sole;
                valid = true;
            }
            if !valid {
                return Err(if origin.is_some() {
                    "illegal spell target for the declared origin"
                } else {
                    "illegal spell target"
                });
            }
        }
        if targeting == TargetSpec::Opponent {
            target_unit = Some(state.players[usize::from(1 - player)].avatar_unit_id);
        }
        let resolution = if let Some((first, second)) = swap {
            if targeting != TargetSpec::Swap || !crate::catalog::swap::valid(card,state, caster_id, player, location, first, second) {
                return Err("illegal Swap targets or placements");
            }
            Resolution::Swap { caster_id, first, second }
        } else if targeting == TargetSpec::Swap {
            return Err("Swap requires two targets");
        } else if let Some(target) = displace {
            if targeting != TargetSpec::Displace || !target.valid(card,state, caster_id, player, location) {
                return Err("illegal Displace target");
            }
            Resolution::Displace { caster_id, target }
        } else if targeting == TargetSpec::Displace {
            return Err("Displace requires a target");
        } else if let Some(displacement) = movement {
            Resolution::Displacement(displacement)
        } else {
            declared
        };
        Ok(Self {
            ctx: EffectCtx {
                source_card: card,
                source_unit: index.map(|_| caster_id),
                controller: player,
                sq: location.sq,
                region: location.region,
                target_unit,
                target_sq,
            },
            cost,
            access,
            original: None,
            from_cemetery: payment == MagicPayment::Cemetery,
            caster: index,
            artifact_caster: index.is_none().then_some(caster_id),
            site_caster: None,
            resolution,
            blessings: Deferred::default(),
            copied: matches!(payment, MagicPayment::FreeCopy | MagicPayment::PaidCopy),
        })
    }

    pub fn check_dispel(
        &self,
        state: &GameState,
        owner: PlayerId,
        registry: &impl ScriptRegistry,
    ) -> Result<(), &'static str> {
        if uses_static_dispel(self.ctx.source_card, registry)
            && !can_prepare_dispel(state, (!self.copied).then_some(owner), self.ctx.region, self.ctx.target_sq)
        {
            return Err("invalid Dispel batch");
        }
        Ok(())
    }

    pub fn reserve_cemetery(
        &self,
        state: &mut GameState,
        owner: PlayerId,
        registry: &impl ScriptRegistry,
    ) -> Result<(), &'static str> {
        if uses_static_dispel(self.ctx.source_card, registry)
            && let Some(sq) = self.ctx.target_sq
        {
            let owner = owner.try_into().map_err(|_| "invalid Dispel owner")?;
            let at = Loc {
                sq,
                region: self.ctx.region,
            };
            let plan =
                DispelPlan::prepare(state, at, (!self.copied).then_some(owner)).map_err(|_| "invalid Dispel batch")?;
            plan.reserve(state)
                .map_err(|_| "cannot reserve Dispel cemetery transfers")?;
        }
        Ok(())
    }

    /// The caller has consumed the source occurrence. The unit rows are still in the
    /// order in which the cast was prepared.
    pub fn cast<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        owner: PlayerId,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        self.pay(state);
        crate::ecs::forms::cast::<TRACE, R>(state, self.ctx.controller, crate::ecs::forms::Spell::Magic(self, owner), registry, trace);
    }

    /// The enclosing Genesis holds the physical card until the spell finishes.
    /// Pay as a physical cast, then let the resolver run only the effect.
    pub(crate) fn cast_held<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, owner: PlayerId, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        self.pay(state);
        crate::ecs::forms::cast::<TRACE, R>(
            state, self.ctx.controller, crate::ecs::forms::Spell::Magic(self.copied(), owner), registry, trace,
        );
    }

    fn pay(&mut self, state: &mut GameState) {
        let player = self.ctx.controller;
        let card = self.ctx.source_card;
        if matches!(self.resolution,
            Resolution::WarpSpasm | Resolution::EnduringFaith | Resolution::Overpower
            | Resolution::SecondWind | Resolution::Detonate
        ) || matches!(card.relocation(),Some(crate::generated_rule_permissions::RelocationSpell::TeleportAllyThenDraw {..})) {
            self.blessings = Deferred::capture(state, self.ctx.source_unit);
        }
        state.record_mana_spent(player, self.access);
        if self.copied {
            state.record_mana_spent(player, self.cost);
            crate::casting::costs::commit(state, player, card);
        } else {
            crate::casting::costs::spend(state, player, self.cost);
            crate::casting::costs::commit(state, player, card);
        }
        crate::courts::record_spell_cast(state, player, card, self.caster);
    }

    pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, owner: PlayerId, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let player = self.ctx.controller;
        if self.site_caster.is_some_and(|caster| !caster.still_present(state, player)) {
            self.cancel(state, owner);
            return;
        }
        let card = self.ctx.source_card;
        match self.resolution {
            Resolution::ReleaseHounds => {
                crate::collection::cast_release_the_hounds::<TRACE, R>(
                    state, player, card, owner, self.copied, registry, trace,
                );
            }
            Resolution::Displacement(displacement) => {
                self.final_zone(owner).transfer(state);
                if TRACE {
                    trace.push(TraceHit {
                        card,
                        controller: player,
                        hook_kind: HookKind::Cast,
                    });
                }
                displacement.resolve::<TRACE, R>(card,state, player, registry, trace);
            }
            Resolution::Earthquake => {
                crate::catalog::earthquake::start::<TRACE, R>(state, card, player, self.final_zone(owner), registry, trace);
            }
            Resolution::Displace { caster_id, target } => {
                if TRACE {
                    trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Cast });
                }
                #[cfg(feature = "ecs-replay")]
                crate::ecs::snapshot::cast_route(card, "Native", "displace::respond");
                let origin = Loc { sq: self.ctx.sq, region: self.ctx.region };
                let zone = self.final_zone(owner);
                crate::catalog::displace::start::<TRACE, R>(
                    state, caster_id, player, origin, target, zone, registry, trace,
                );
            }
            Resolution::Swap { caster_id, first, second } => {
                if TRACE {
                    trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Cast });
                }
                #[cfg(feature = "ecs-replay")]
                crate::ecs::snapshot::cast_route(card, "Native", "swap::resolve");
                let zone = self.final_zone(owner);
                crate::catalog::swap::resolve::<TRACE, R>(
                    state,
                    caster_id,
                    self.ctx,
                    [first, second],
                    zone,
                    registry,
                    trace,
                );
            }
            Resolution::MurderOfCrows => {
                let Some(crate::generated_rule_permissions::SpellPlan::EnemySurfaceMinions{damage,..})=card.spell_plan() else {unreachable!("generated route")};
                if TRACE {
                    trace.push(TraceHit {
                        card,
                        controller: player,
                        hook_kind: HookKind::Cast,
                    });
                }
                let mut hits = StackVec::<(u16, i16), { crate::state::UNIT_CAPACITY }>::new();
                for unit in &state.units {
                    if unit.controller != player
                        && !unit.is_avatar
                        && unit.region == Region::Surface
                    {
                        hits.push((unit.id, damage));
                    }
                }
                crate::damage::scripted::start_effect::<TRACE, R>(
                    state, self.ctx, hits.iter().copied(),
                    crate::damage::scripted::Return::Spell(self.final_zone(owner)), registry, trace,
                );
            }
            Resolution::WarpSpasm => {
                let zone = self.final_zone(owner);
                crate::catalog::warp::start::<TRACE>(state, player, card, zone, self.blessings, trace);
            }
            Resolution::EnduringFaith => {
                crate::catalog::enduring_faith::EnduringFaith::start::<TRACE>(state, self.ctx, self.final_zone(owner), self.blessings, trace);
            }
            Resolution::Overpower => {
                if TRACE {
                    trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Cast });
                }
                #[cfg(feature = "ecs-replay")]
                crate::ecs::snapshot::cast_route(card, "Native", "Overpower::respond");
                let zone = self.final_zone(owner);
                state.spell_prompts.overpower = Some(AccessPrompt::new(state, Overpower { player, zone, blessings: self.blessings }));
            }
            Resolution::Chaoswish => {
                crate::catalog::chaoswish::start::<TRACE>(state, self.ctx, self.final_zone(owner), trace);
            }
            Resolution::Smite => {
                crate::catalog::smite::resolve::<TRACE, R>(state, self.ctx, self.final_zone(owner), registry, trace);
            }
            Resolution::Replication => {
                crate::replication::start::<TRACE, R>(state, self.ctx, self.final_zone(owner), registry, trace);
            }
            Resolution::Detonate => {
                crate::catalog::detonate::start::<TRACE, R>(state, self.ctx, self.final_zone(owner), self.blessings, registry, trace);
            }
            Resolution::SecondWind => {
                if TRACE {
                    trace.push(TraceHit {
                        card,
                        controller: player,
                        hook_kind: HookKind::Cast,
                    });
                }
                let zone = self.final_zone(owner);
                SecondWind::start(state, player, zone, self.blessings);
            }
            Resolution::Spell { x } => {
                use crate::generated_effects::{CastRule, cast_rule};
                match (cast_rule(card), self.artifact_caster) {
                    (Some(CastRule::LightningBolt), _) => {
                        if TRACE {
                            trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Cast });
                        }
                        #[cfg(feature = "ecs-replay")]
                        crate::ecs::snapshot::cast_route(card, "Native", "random::lightning_bolt");
                        crate::random::lightning_bolt::<TRACE, R>(
                            state, self.ctx, crate::damage::scripted::Return::Spell(self.final_zone(owner)),
                            registry, trace,
                        );
                    }
                    (Some(CastRule::Vanishment), _) => {
                        #[cfg(feature = "ecs-replay")]
                        crate::ecs::snapshot::cast_route(card, "Native", card.def().name);
                        crate::ecs::execute_hook::<TRACE>(
                            state, &self.ctx, CARD_IR[card.0 as usize].on_cast, HookKind::Cast, trace,
                        );
                        let zone = self.final_zone(owner);
                        if crate::resolution::draw::pending(state).is_some() {
                            crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::MagicZone(zone));
                        } else {
                            check_state_based_with::<TRACE, R>(state, registry, trace);
                            zone.after_deaths(state);
                        }
                    }
                    (Some(CastRule::Pact), Some(artifact)) => {
                        crate::catalog::pact::start_with_artifact(state, self.ctx, owner, artifact, self.copied);
                    }
                    (Some(CastRule::CallToWar), _) => {
                        #[cfg(feature = "ecs-replay")]
                        crate::ecs::snapshot::cast_route(card, "Native", "search::start");
                        crate::search::start::<TRACE, R>(
                            state, self.ctx, crate::search::Filter::ExceptionalMortal,
                            Some(self.final_zone(owner)), registry, trace,
                        );
                    }
                    _ if card.search_rule() == Some(crate::search::SearchRule::DistinctBeastsUpToCostX) => {
                        #[cfg(feature = "ecs-replay")]
                        crate::ecs::snapshot::cast_route(card, "Native", "search::start_assorted_animals");
                        crate::search::start_assorted_animals::<TRACE, R>(
                            state, self.ctx, x, Some(self.final_zone(owner)), registry, trace,
                        );
                    }
                    _ => resolve_magic::<TRACE, R>(state, self, owner, x, registry, trace),
                }
            }
        }
    }
}
