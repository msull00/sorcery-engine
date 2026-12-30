//! Cards that move units by force: drags and pulls along a path, and the
//! cards built on `forced_movement`.

use crate::cards::CardId;
use crate::catalog::cage::Landed;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with, Activation};
use crate::movement::forced::{ForcedMovement, Leg, Outcome, Tail};
use crate::grid::{GRID_H, GRID_W, Loc, sq_of, xy_of};
use crate::state::{Artifact, GameState, Phase, PlayerId};

/// Prompt and queue state for movement cards.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Movement started by a callback that has no registry. The engine runs it next.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    queued: Option<Queued>,
    /// Tokens summoned by a callback, whose entries the engine resolves next.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "smallvec::SmallVec::is_empty"))]
    entering: smallvec::SmallVec<[u16; 4]>,
    /// Units Blaze was cast on, with the turn it lasts for.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    blazing: Vec<Blaze>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Queued {
    Walk(Box<ForcedMovement>),
    Land { id: u16, dest: Loc, then: Option<Landed> },
}

impl Effects {
    #[cfg(feature = "ecs-replay")]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.queued.is_none() && self.entering.is_empty() && self.blazing.is_empty()
    }
}

/// One cast of Blaze on a unit. It lasts for the turn it was cast.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Blaze {
    unit: u16,
    turn: u16,
    controller: PlayerId,
    card: CardId,
}

/// A decision held by a movement card.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Prompt {
    ctx: EffectCtx,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
enum Step {
    /// The shooter that was dragged to a unit may strike it (Grapple Shot).
    Strike,
    /// The bearer may fight the unit dragged to it (Meat Hook).
    Fight,
}

impl AccessPayload for Prompt {
    fn source(self, _: &GameState) -> Option<CardId> {
        Some(self.ctx.source_card)
    }

    fn player(self) -> PlayerId {
        self.ctx.controller
    }

    fn actions(self, _state: &GameState, _player: PlayerId, mut offer: impl FnMut(Action)) {
        match self.step {
            Step::Strike | Step::Fight => {
                offer(Action::ChooseTarget { target_id: self.ctx.target_unit });
                offer(Action::ChooseTarget { target_id: None });
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.forced_travel.prompt = None;
    state.forced_travel.queued = None;
    state.forced_travel.entering.clear();
}

/// Hold the entry of a token until the effect that summoned it settles.
pub(crate) fn queue_entry(state: &mut GameState, id: u16) {
    state.forced_travel.entering.push(id);
}

/// Tokens summoned together enter together.
pub(crate) fn enter_queued<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.forced_travel.entering.is_empty() || state.phase == Phase::Over
        || state.death_flow.is_some() || state.has_pending_response()
    {
        return;
    }
    let mut batch = crate::summon::EntryBatch::default();
    for id in std::mem::take(&mut state.forced_travel.entering) {
        if state.unit_index(id).is_some() {
            batch.push(id);
        }
    }
    batch.resume::<TRACE, R>(state, registry, trace);
}

/// Hold a movement for the engine to run once the callback that built it returns.
pub(crate) fn queue(state: &mut GameState, movement: ForcedMovement) {
    state.forced_travel.queued = Some(Queued::Walk(Box::new(movement)));
}

/// Hold a move straight to `dest` in the same way.
pub(crate) fn queue_landing(state: &mut GameState, id: u16, dest: Loc, then: Option<Landed>) {
    state.forced_travel.queued = Some(Queued::Land { id, dest, then });
}

/// Bull Demons of Adum: take `left` steps in a line, striking at each location entered.
pub(crate) fn queue_charge(state: &mut GameState, player: PlayerId, id: u16, line: (i8, i8), left: u8) {
    if let Some(charge) = next_charge(state, player, id, line, left) {
        queue(state, charge);
    }
}

fn next_charge(state: &GameState, player: PlayerId, id: u16, line: (i8, i8), left: u8) -> Option<ForcedMovement> {
    let unit = state.live_unit(id).filter(|_| left > 0)?;
    let (x, y) = xy_of(unit.sq);
    let (x, y) = (x.checked_add_signed(line.0.into())?, y.checked_add_signed(line.1.into())?);
    if x >= GRID_W || y >= GRID_H {
        return None;
    }
    let leg = Leg::along(state, id, &[Loc { sq: sq_of(x, y), region: unit.region }])?;
    let after = AfterMove::Charge { player, id, line, left: left - 1 };
    Some(ForcedMovement::new(player, [leg.lure()], Tail::Travel(after)))
}

/// Run a movement queued by a registry-free callback.
pub(crate) fn run_queued<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match state.forced_travel.queued.take() {
        Some(Queued::Walk(movement)) => movement.resume::<TRACE, R>(state, registry, trace),
        Some(Queued::Land { id, dest, then }) => {
            crate::catalog::cage::land::<TRACE, R>(state, id, dest, then, registry, trace);
        }
        None => {}
    }
}

/// Reply to the open prompt.
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Prompt { ctx, step } = state.forced_travel.prompt.as_ref().ok_or("no effect choice pending")?.payload();
    AccessPrompt::complete(&mut state.forced_travel.prompt, player, action, "illegal effect choice")?;
    let (Some(shooter), Some(victim)) = (live(state, ctx.source_unit), live(state, ctx.target_unit)) else {
        return Ok(());
    };
    let Action::ChooseTarget { target_id: Some(_) } = action else {
        return Ok(());
    };
    if !geometry::units_share_location(state, &shooter, &victim) {
        return Ok(());
    }
    match step {
        Step::Strike => {
            let stretches = crate::engine::apply_strike(state, shooter.id, victim.id)
                .map_or_else(Vec::new, |strike| strike.rack_triggers(state));
            if stretches.is_empty() {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            } else {
                crate::catalog::rack::settle_then_start::<TRACE, R>(
                    state, stretches, crate::catalog::rack::AfterStrike::Sequence, registry, trace,
                );
            }
        }
        Step::Fight => {
            let at = Loc { sq: shooter.sq, region: shooter.region };
            crate::combat::fight_moved_unit::<TRACE, R>(state, shooter, victim.id, at, registry, trace);
        }
    }
    Ok(())
}

/// Open the yes or no choice of a drag shot once the units share a location.
fn open(state: &mut GameState, ctx: EffectCtx, step: Step) {
    let prompt = Prompt { ctx, step };
    state.forced_travel.prompt = Some(AccessPrompt::new(state, prompt));
}

/// Blaze: this turn the ally gets Movement +2, cannot be intercepted and burns its trail.
fn grant_trail(movement:i8,state: &mut GameState, ctx: EffectCtx, owner: PlayerId, copied: bool) {
    if !copied {
        state.put_in_cemetery(owner, ctx.source_card);
    }
    let Some(unit) = live(state, ctx.target_unit) else { return };
    if state.unit_cannot_be_modified(&unit) {
        return;
    }
    let index = state.unit_index(unit.id).expect("live unit");
    state.units[index].temp_movement = state.units[index].temp_movement.saturating_add(movement);
    let turn = state.turn;
    state.forced_travel.blazing.retain(|blaze| blaze.turn == turn);
    state.forced_travel.blazing.push(Blaze { unit: unit.id, turn, controller: ctx.controller, card: ctx.source_card });
    state.refresh_ongoing_effects();
}

/// Whether Blaze is lighting this unit's way this turn.
pub(crate) fn burning(state: &GameState, id: u16) -> bool {
    state.forced_travel.blazing.iter().any(|blaze| blaze.unit == id && blaze.turn == state.turn)
}

pub(crate) fn prevents_interception(state:&GameState,id:u16)->bool {
    state.forced_travel.blazing.iter().any(|grant| grant.unit == id && grant.turn == state.turn &&
        matches!(grant.card.travel(),Some(Travel::TrailThisTurn {prevent_interception:true,..})))
}

/// The unit has stopped: each unit at a location it left takes 2 damage from each Blaze on it.
pub(crate) fn burn_trail<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    trail: &[Loc],
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut fires = state.forced_travel.blazing.iter()
        .filter(|grant| grant.unit == id && grant.turn == state.turn).peekable();
    let Some(&&first) = fires.peek() else {return};
    let amount = fires.filter_map(|grant| match grant.card.travel() {
        Some(Travel::TrailThisTurn {damage,..}) => Some(damage),
        _ => None,
    }).fold(0i16, i16::saturating_add);
    let hits: Vec<(u16, i16)> = state
        .units
        .iter()
        .filter(|unit| trail.iter().any(|&at| geometry::occupies(state, unit, at)))
        .map(|unit| (unit.id, amount))
        .collect();
    if hits.is_empty() {
        return;
    }
    let ctx = EffectCtx {
        source_card: first.card,
        source_unit: None,
        controller: first.controller,
        sq: trail[0].sq,
        region: trail[0].region,
        target_unit: None,
        target_sq: None,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(
        state, ctx, hits, crate::damage::scripted::Return::Settlement, registry, trace,
    );
}

use crate::generated_rule_permissions::Travel;

fn moving_participant(move_shooter:bool,arrival: OnArrival)->Drag {
    if move_shooter {Drag::Shooter(arrival)} else {Drag::HitUnit(arrival)}
}

pub(crate) fn cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let drag = match ctx.source_card.travel() {
        Some(Travel::TrailThisTurn {movement,..}) => {
            grant_trail(movement,state,ctx,owner,copied);
            return true;
        }
        Some(Travel::AllyFires {move_shooter,arrival}) => moving_participant(move_shooter,arrival),
        _ => return false,
    };
    if TRACE {
        trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: HookKind::Cast });
    }
    // The chosen ally shoots from where it stands. A disabled ally cannot.
    let shooter = live(state, ctx.target_unit).filter(|unit| !unit.is_disabled());
    let Some(shooter) = shooter else {
        if !copied {
            state.put_in_cemetery(owner, ctx.source_card);
        }
        return true;
    };
    let shot = EffectCtx {
        source_unit: Some(shooter.id),
        sq: shooter.sq,
        region: shooter.region,
        target_unit: None,
        ..ctx
    };
    crate::combat::projectile::start_drag_shot(state, shot, owner, copied, drag);
    crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
    true
}

fn bearer_of(state: &GameState, player: PlayerId, artifact: &Artifact) -> Option<crate::state::Unit> {
    if state.active_player != player || state.phase != Phase::Main {
        return None;
    }
    let bearer = state.units[state.unit_index(artifact.carried_by?)?];
    (bearer.controller == player
        && !bearer.is_disabled()
        && !bearer.marked_for_death
        && state.artifacts_modify(&bearer)
        && crate::catalog::artifacts_avatars::can_tap_unit(state, &bearer))
    .then_some(bearer)
}

/// Meat Hook: the bearer taps to shoot a hook.
pub(crate) fn offer_artifact(state: &GameState, player: PlayerId, artifact: &Artifact, mut emit: impl FnMut(Action)) {
    if bearer_of(state, player, artifact).is_some() {
        emit(Action::ActivateAbility {
            source_id: artifact.id,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        });
    }
}

pub(crate) fn activate_artifact<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let artifact = state.artifacts[slot];
    let Some(Travel::TapBearerToFire {move_shooter,arrival})=artifact.card.travel() else {return Err("no drag shot")};
    let bearer = bearer_of(state, player, &artifact).ok_or("no bearer")?;
    let index = state.unit_index(bearer.id).ok_or("no bearer")?;
    state.units[index].tapped = true;
    state.units[index].interact();
    let ctx = EffectCtx {
        source_card: artifact.card,
        source_unit: Some(bearer.id),
        controller: player,
        sq: bearer.sq,
        region: bearer.region,
        target_unit: None,
        target_sq: None,
    };
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(bearer.id), None);
    crate::combat::projectile::start_drag_shot(state, ctx, bearer.owner, true, moving_participant(move_shooter,arrival));
    crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
    Ok(())
}

/// The moving participant and the optional action when both units meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Drag {
    Shooter(OnArrival),
    HitUnit(OnArrival),
}

use crate::generated_rule_permissions::OnArrival;
use OnArrival::*;

/// Follow the projectile path forward for the shooter or backward for the hit unit.
pub(crate) fn drag<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    squares: &[u8],
    drag: Drag,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let (Some(shooter_unit), Some(victim_unit)) =
        (live(state, ctx.source_unit), live(state, ctx.target_unit))
    else {
        return;
    };
    let player = ctx.controller;
    let (mover, arrival) = match drag {
        Drag::Shooter(action) => (shooter_unit, action),
        // Hitting a unit doesn't target it, so a Ward neither breaks nor stops the drag.
        Drag::HitUnit(action) => (victim_unit, action),
    };
    let mut path: Vec<Loc> = squares.iter().map(|&sq| Loc { sq, region: mover.region }).collect();
    if matches!(drag, Drag::HitUnit(_)) {
        path.reverse();
    }
    let leg = Leg::along(state, mover.id, path.get(1..).unwrap_or_default());
    ForcedMovement::new(player, leg, Tail::Travel(AfterMove::Shot { ctx, arrival }))
        .run::<TRACE, R>(state, registry, trace);
}

/// What a card does once its units have finished moving.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AfterMove {
    /// Abaddon Succubus: the lured enemy takes 2 and its controller's lurer heals 2.
    DamageAndHeal { ctx: EffectCtx, damage:i16, heal:i16 },
    /// Gloam Toads: the dragged unit may be struck once it arrives.
    StrikeOnArrival { ctx: EffectCtx, strike: bool },
    /// Bull Demons of Adum: strike each untapped unit here, then take the next step.
    Charge { player: PlayerId, id: u16, line: (i8, i8), left: u8 },
    Shot { ctx: EffectCtx, arrival: OnArrival },
}

impl AfterMove {
    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        outcome: &Outcome<'_>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::DamageAndHeal { ctx,damage,heal } => {
                if state.phase == Phase::Over {
                    return;
                }
                // The rest of the ability resolves after whatever its step set off, even if the source or the
                // target died to it. A target that's gone took the step and died where it arrived.
                if let Some(target) = live(state, ctx.target_unit) {
                    let arrived = match live(state, ctx.source_unit) {
                        Some(source) => geometry::units_share_location(state, &source, &target),
                        None => outcome.arrived(state).contains(&target.id),
                    };
                    if !arrived {
                        return;
                    }
                    crate::effects::deal_damage_from_effect(state, &ctx, [(target.id, damage)]);
                }
                crate::effects::gain_avatar_life(state, ctx.controller, heal);
            }
            Self::StrikeOnArrival { ctx, strike } => {
                let (Some(source), Some(target)) = (live(state, ctx.source_unit), live(state, ctx.target_unit)) else {
                    return;
                };
                if strike && geometry::units_share_location(state, &source, &target) {
                    crate::engine::strike_unit(state, source.id, target.id);
                }
            }
            Self::Charge { player, id, line, left } => {
                let Some(mover) = state.live_unit(id).filter(|_| outcome.entered(state, id)) else { return };
                let untapped: Vec<u16> = state.units.iter()
                    .filter(|u| u.id != id && !u.tapped && geometry::units_share_location(state, &mover, u))
                    .map(|u| u.id)
                    .collect();
                for target in untapped {
                    if state.unit_index(id).is_none() {
                        return;
                    }
                    crate::engine::strike_unit(state, id, target);
                }
                if let Some(next) = next_charge(state, player, id, line, left) {
                    next.run::<TRACE, R>(state, registry, trace);
                }
            }
            Self::Shot { ctx, arrival } => {
                let (Some(shooter), Some(victim)) = (live(state, ctx.source_unit), live(state, ctx.target_unit)) else {
                    return;
                };
                if state.phase == Phase::Over || !geometry::units_share_location(state, &shooter, &victim) {
                    return;
                }
                match arrival {
                    Strike => open(state, ctx, Step::Strike),
                    Fight => open(state, ctx, Step::Fight),
                    Submerge => crate::catalog::minion_drags::may_submerge(state, shooter.controller, &victim),
                }
            }
        }
    }
}

fn live(state: &GameState, id: Option<u16>) -> Option<crate::state::Unit> {
    id.and_then(|id| state.unit_index(id)).map(|index| state.units[index])
}
