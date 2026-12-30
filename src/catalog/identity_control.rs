//! Identity and control cards.
//!
//! Darkest Dungeon records a one-shot watch for an ally striking an Avatar. The drag runs once
//! the whole fight has settled, so it is held on `Effects::drags` and started by `after_action`
//! when nothing else is pending.
//!
//! `become_copy` is the shared "becomes a copy of" routine: the unit takes the form's card and
//! keeps its physical card, so everything keyed on the card (stats, types, keywords, named
//! abilities) follows the form, and it reverts at the start of a named player's turn.

use crate::engine::Activation;
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::movement::forced::{ForcedMovement, Leg, Tail, shortest_routes};
use crate::grid::{Loc, Region};
use crate::movement::MovePath;
use crate::state::{GameState, Phase, PlayerId, Unit};
use smallvec::SmallVec;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Darkest Dungeons waiting for an ally to strike an Avatar.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    dungeons: Vec<Dungeon>,
    /// Strikes that fired a Dungeon, waiting for the fight around them to finish.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    drags: Vec<Drag>,
    /// Temporary copies, reverted at the start of `until`'s turn.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    becomings: Vec<Becoming>,
    /// Assimilator Snails (unit, turn) that have used their ability.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    snail_used: Vec<(u16, u16)>,
    /// Puppet Master control, kept while the master is in the realm.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    puppets: Vec<Puppet>,
    /// Peace Offering truces.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    truces: Vec<Truce>,
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.dungeons.is_empty()
            && self.drags.is_empty()
            && self.becomings.is_empty()
            && self.snail_used.is_empty()
            && self.puppets.is_empty()
            && self.truces.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Becoming {
    unit: u16,
    form: CardId,
    original: CardId,
    prev_copy: Option<CardId>,
    until: PlayerId,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Puppet {
    master: u16,
    victim: u16,
    gained: PlayerId,
    prev: PlayerId,
    /// When the effect began.
    began: u16,
}

/// `restricted`'s units cannot attack what `protected` controls during `restricted`'s next turn.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Truce {
    restricted: PlayerId,
    protected: PlayerId,
    armed: bool,
}

/// A Darkest Dungeon Genesis that has not seen its strike yet.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Dungeon {
    allied_only:bool,
    sq: u8,
    controller: PlayerId,
    turn: u16,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Drag {
    dest: Loc,
    controller: PlayerId,
    striker: u16,
    avatar: u16,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Darkest Dungeon: choose one of the shortest routes for the striker, then for the Avatar.
    /// Offered as `MoveByPath`. `striker` is the striker's chosen route once it is made.
    Route { player: PlayerId, drag: DragRoutes, striker: Option<Option<MovePath>> },
    /// Peace Offering: the controller may give it to the other player.
    Offering { player: PlayerId, unit: u16, to: PlayerId },
}

/// The two units of a drag and where they are going.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct DragRoutes {
    dest: Loc,
    striker: u16,
    avatar: u16,
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Route { player, .. } | Self::Offering { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Route { drag, striker, .. } => {
                let unit_id = if striker.is_none() { drag.striker } else { drag.avatar };
                for path in shortest_routes(state, unit_id, drag.dest) {
                    offer(Action::MoveByPath { unit_id, path, attack: None });
                }
            }
            Self::Offering { unit, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(unit) });
                offer(Action::ChooseEntity { entity_id: None });
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.identity_control.prompt = None;
    state.identity_control.drags.clear();
}


// --- Darkest Dungeon ---

use crate::generated_rule_permissions::ChangeControl::*;

pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    match ctx.source_card.change_control() {
        Some(NextAvatarStrikePullBothHere {allied_only}) => {
            state.identity_control.dungeons.push(Dungeon {
                sq:ctx.sq,controller:ctx.controller,turn:state.turn,allied_only,
            });
        }
        Some(ControlHereWhilePresent {tapped_only}) => {
            if let Some(master)=ctx.source_unit {
                puppeteer(state,master,ctx.controller,Loc {sq:ctx.sq,region:ctx.region},tapped_only);
            }
        }
        _ => return false,
    }
    true
}

/// A unit struck another. The first ally strike on an Avatar this turn fires each of its
/// controller's Dungeons once.
pub(crate) fn note_strike(state: &mut GameState, striker: u16, struck: u16) {
    if state.identity_control.dungeons.is_empty() {
        return;
    }
    let turn = state.turn;
    state.identity_control.dungeons.retain(|dungeon| dungeon.turn == turn);
    let (Some(striker), Some(struck)) = (
        state.unit_index(striker).map(|index| state.units[index]),
        state.unit_index(struck).map(|index| state.units[index]),
    ) else {
        return;
    };
    if !struck.is_avatar {
        return;
    }
    let mut fired = Vec::new();
    state.identity_control.dungeons.retain(|dungeon| {
        let hit = !dungeon.allied_only || dungeon.controller == striker.controller;
        if hit {
            fired.push(Drag {
                dest: Loc { sq: dungeon.sq, region: Region::Surface },
                controller: dungeon.controller,
                striker: striker.id,
                avatar: struck.id,
            });
        }
        !hit
    });
    state.identity_control.drags.extend(fired);
}

/// Start the drags owed by finished strikes. Nothing may be pending: a fight is over only
/// when its last strike and every death it caused have settled.
pub(crate) fn after_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while !state.identity_control.drags.is_empty()
        && state.phase != Phase::Over
        && state.death_flow.is_none()
        && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        let drag = state.identity_control.drags.remove(0);
        start_drag::<TRACE, R>(state, drag, registry, trace);
    }
}

/// Where `id` stands relative to `dest`: `Some(vec![])` when already there, the shortest routes
/// otherwise, and `None` when it cannot be forced there.
fn routes_to(state: &GameState, id: u16, dest: Loc) -> Option<SmallVec<[MovePath; 4]>> {
    let unit = state.live_unit(id)?;
    if crate::ecs::geometry::occupies(state, &unit, dest) {
        return Some(SmallVec::new());
    }
    let routes: SmallVec<[MovePath; 4]> = shortest_routes(state, id, dest).into_iter().collect();
    (!routes.is_empty()).then_some(routes)
}

fn start_drag<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    drag: Drag,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let routes = DragRoutes { dest: drag.dest, striker: drag.striker, avatar: drag.avatar };
    advance::<TRACE, R>(state, drag.controller, routes, None, registry, trace);
}

/// Choose the striker's route, then the Avatar's, asking only where several routes tie. Both
/// units must be able to reach the Dungeon, or neither moves. `striker` is the striker's
/// chosen route once it is made (`Some(None)` when it is already there).
fn advance<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    controller: PlayerId,
    drag: DragRoutes,
    striker: Option<Option<MovePath>>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // The ally that died in the fight cannot be dragged, and then nothing moves.
    let (Some(near), Some(far)) = (routes_to(state, drag.striker, drag.dest), routes_to(state, drag.avatar, drag.dest))
    else {
        return;
    };
    if near.is_empty() && far.is_empty() {
        return;
    }
    let striker = match striker {
        Some(choice) => choice,
        None if near.len() > 1 => {
            open_route(state, controller, drag, None);
            return;
        }
        None => near.first().copied(),
    };
    if far.len() > 1 {
        open_route(state, controller, drag, Some(striker));
        return;
    }
    run_drag::<TRACE, R>(state, controller, drag, striker, far.first().copied(), registry, trace);
}

fn open_route(state: &mut GameState, player: PlayerId, drag: DragRoutes, striker: Option<Option<MovePath>>) {
    let prompt = Prompt::Route { player, drag, striker };
    state.identity_control.prompt = Some(AccessPrompt::new(state, prompt));
}

fn run_drag<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    controller: PlayerId,
    drag: DragRoutes,
    striker: Option<MovePath>,
    avatar: Option<MovePath>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut legs = Vec::new();
    for (id, path) in [(drag.striker, striker), (drag.avatar, avatar)] {
        let steps: Vec<Loc> = path.map(|path| path.steps().collect()).unwrap_or_default();
        if let Some(leg) = Leg::along(state, id, &steps) {
            legs.push(leg);
        }
    }
    ForcedMovement::new(controller, legs, Tail::IdentityMove(AfterMove::Dragged)).run::<TRACE, R>(state, registry, trace);
}

/// What a card does once its units have finished moving.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AfterMove {
    /// Darkest Dungeon: nothing follows the drag.
    Dragged,
}

impl AfterMove {
    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        _state: &mut GameState,
        _outcome: &crate::movement::forced::Outcome<'_>,
        _registry: &R,
        _trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Dragged => {}
        }
    }
}

// --- Shared copy routine ---

/// `unit_id` becomes a copy of `form` until the start of `until`'s next turn. The unit keeps its
/// physical card, owner, damage, tapped state and location. Returns false when it cannot.
pub(crate) fn become_copy(state: &mut GameState, unit_id: u16, form: CardId, until: PlayerId) -> bool {
    let Some(index) = state.unit_index(unit_id) else { return false };
    let unit = state.units[index];
    if unit.is_avatar
        || !unit.is_alive()
        || unit.footprint.is_some()
        || form.def().cast_type() != CardType::Minion
        || crate::ecs::geometry::Footprint::for_entry(form).is_some()
        || state.unit_cannot_be_modified(&unit)
    {
        return false;
    }
    let physical = unit.physical_card();
    // A unit copying again drops the earlier copy and remembers its first form.
    let (original, prev_copy) = match state.identity_control.becomings.iter().position(|b| b.unit == unit_id) {
        Some(at) => {
            let earlier = state.identity_control.becomings.remove(at);
            (earlier.original, earlier.prev_copy)
        }
        None => (unit.card, unit.copied_from),
    };
    state.identity_control.becomings.push(Becoming { unit: unit_id, form, original, prev_copy, until });
    let unit = &mut state.units[index];
    unit.card = form;
    unit.copied_from = Some(physical);
    state.refresh_ongoing_effects();
    true
}

/// Start of `player`'s turn: copies that lasted until now end, and a Peace Offering truce
/// arms on its restricted player's turn and ends with it.
pub(crate) fn on_turn_start(state: &mut GameState, player: PlayerId) {
    let effects = &mut state.identity_control;
    effects.truces.retain_mut(|truce| {
        if truce.restricted == player {
            truce.armed = true;
            true
        } else {
            !truce.armed
        }
    });
    if state.identity_control.becomings.iter().all(|b| b.until != player) {
        return;
    }
    let ended: Vec<Becoming> = state.identity_control.becomings.iter().copied().filter(|b| b.until == player).collect();
    state.identity_control.becomings.retain(|b| b.until != player);
    for b in ended {
        if let Some(index) = state.unit_index(b.unit)
            && state.units[index].card == b.form
        {
            state.units[index].card = b.original;
            state.units[index].copied_from = b.prev_copy;
        }
    }
    state.refresh_ongoing_effects();
}

// --- Activated abilities ---

fn copy_candidates<'a>(
    state: &'a GameState,
    player: PlayerId,
    source: &Unit,
    owner: PlayerId,
) -> &'a [CardId] {
    let Some(BanishDeadCopyUntilNextStart { both_cemeteries }) = source.card.change_control() else {
        return &[];
    };
    let Some(seat) = state.players.get(usize::from(owner)) else { return &[] };
    if source.controller != player || source.silenced || source.is_disabled()
        || state.identity_control.snail_used.contains(&(source.id, state.turn))
        || state.unit_cannot_be_modified(source)
        || (!both_cemeteries && owner != player)
        || crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player)
    {
        return &[];
    }
    &seat.cemetery
}

fn can_copy(card: CardId) -> bool {
    card.def().cast_type() == CardType::Minion && crate::ecs::geometry::Footprint::for_entry(card).is_none()
}

fn control_target(state: &GameState, avatar: &Unit, target: &Unit) -> bool {
    let Some(AvatarDiscardToControl { diagonal }) = target.card.change_control() else { return false };
    !target.is_avatar && !target.silenced && !target.is_disabled()
        && crate::ecs::geometry::in_proximity(state, avatar, target, diagonal)
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.active_player != player || state.phase != Phase::Main {
        return;
    }
    for source in &state.units {
        for owner in 0..2 {
            for (index, &card) in copy_candidates(state, player, source, owner).iter().enumerate() {
                if can_copy(card) {
                    out.push(Action::activate(source.id, Activation::CopyDeadMinion { owner, index }));
                }
            }
        }
    }
    let Some(avatar) = state.avatar_of(player) else { return };
    for target in &state.units {
        if control_target(state, avatar, target) {
            for hand_idx in 0..state.players[usize::from(player)].hand.len() {
                out.push(Action::activate(avatar.id, Activation::DiscardForControl { unit_id: target.id, hand_idx }));
            }
        }
    }
}

pub(crate) fn activate_ability<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    ability: Activation,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if state.active_player != player || state.phase != Phase::Main {
        return Err("not your main phase");
    }
    match ability {
        Activation::CopyDeadMinion { owner, index } => {
            let source = state.units[state.unit_index(source_id).ok_or("missing unit")?];
            if !copy_candidates(state, player, &source, owner).get(index).copied().is_some_and(can_copy) {
                return Err("illegal copy");
            }
            let card = crate::catalog::minion_conditions::banish_cemetery_card(state, owner, index)
                .ok_or("missing card")?;
            TraceHit::record::<TRACE>(trace, source.card, player, HookKind::Activate);
            let turn = state.turn;
            state.identity_control.snail_used.retain(|&(_, t)| t == turn);
            state.identity_control.snail_used.push((source_id, turn));
            become_copy(state, source_id, card, player);
        }
        Activation::DiscardForControl { unit_id, hand_idx } => {
            let avatar = state.avatar_of(player).filter(|unit| unit.id == source_id).ok_or("missing avatar")?;
            let target = state.units[state.unit_index(unit_id).ok_or("missing target")?];
            if !control_target(state, avatar, &target) {
                return Err("illegal control target");
            }
            crate::catalog::minion_conditions::discard_hand_card(state, player, hand_idx).ok_or("missing card")?;
            TraceHit::record::<TRACE>(trace, target.card, player, HookKind::Activate);
            crate::catalog::minion_conditions::set_unit_controller(state, unit_id, player);
        }
        _ => return Err("illegal ability"),
    }
    Ok(())
}

// --- Puppet Master ---

/// Gain control of every tapped minion where the master is, until it leaves the realm.
fn puppeteer(state: &mut GameState, master: u16, controller: PlayerId, here: Loc,tapped_only:bool) {
    let victims: Vec<(u16, PlayerId)> = state
        .units
        .iter()
        .filter(|u| {
            !u.is_avatar && (!tapped_only || u.tapped) && u.id != master && u.is_alive() && u.controller != controller
                && crate::ecs::geometry::occupies(state, u, here)
        })
        .map(|u| (u.id, u.base_controller()))
        .collect();
    let began = state.latest_entry();
    for (victim, prev) in victims {
        state.identity_control.puppets.push(Puppet { master, victim, gained: controller, prev, began });
    }
    state.refresh_ongoing_effects();
}

/// Minions held by a master in the realm, with their controller and when that began.
pub(crate) fn held_puppets(state: &GameState) -> impl Iterator<Item = (u16, PlayerId, u16)> + '_ {
    state
        .identity_control
        .puppets
        .iter()
        .filter(|puppet| state.unit_index(puppet.master).is_some())
        .map(|puppet| (puppet.victim, puppet.gained, puppet.began))
}

/// Releases puppets whose master has left the realm.
pub(crate) fn release_puppets(state: &mut GameState) -> bool {
    let mut released = false;
    let mut idx = 0;
    while idx < state.identity_control.puppets.len() {
        let puppet = state.identity_control.puppets[idx];
        let master_here = state.unit_index(puppet.master).is_some();
        match state.unit_index(puppet.victim) {
            Some(_) if master_here => {}
            Some(slot) => {
                // A newer grant inherited this master's controller. When
                // removing a covered grant, pass its predecessor to the next
                // grant on this victim so later expiry cannot resurrect it.
                if let Some(next) = state.identity_control.puppets[idx + 1..]
                    .iter_mut()
                    .find(|later| later.victim == puppet.victim)
                {
                    if next.prev == puppet.gained {
                        next.prev = puppet.prev;
                    }
                } else if state.units[slot].base_controller() == puppet.gained {
                    state.units[slot].set_base_control(puppet.prev);
                    released = true;
                }
                state.identity_control.puppets.remove(idx);
                continue;
            }
            None => {
                state.identity_control.puppets.remove(idx);
                continue;
            }
        }
        idx += 1;
    }
    released
}

// --- Peace Offering ---

/// A minion entered a site. A Peace Offering entering another player's site may be given to them.
/// Returns true when a choice is now pending.
pub(crate) fn on_minion_entered_site(state: &mut GameState, id: u16, site: crate::state::Site, from: Option<Loc>) -> bool {
    if from.is_some_and(|from| from.sq == site.sq) {
        return false;
    }
    let Some(unit) = state.unit_index(id).map(|index| state.units[index]) else { return false };
    let Some(MayGiveToHostForNextTurnTruce {other_controller})=unit.card.change_control() else {return false};
    if unit.silenced || unit.is_disabled() || (other_controller && unit.controller == site.controller) {
        return false;
    }
    let prompt = Prompt::Offering { player: unit.controller, unit: id, to: site.controller };
    state.identity_control.prompt = Some(AccessPrompt::new(state, prompt));
    true
}

/// True while `attacker`'s player may not attack anything `target`'s player controls.
pub(crate) fn truce_blocks(state: &GameState, attacker: PlayerId, target: PlayerId) -> bool {
    state
        .identity_control
        .truces
        .iter()
        .any(|t| t.armed && t.restricted == attacker && t.protected == target && state.active_player == attacker)
}

// --- Prompt response ---

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.identity_control.prompt, player, action,
        "no identity choice pending", "invalid identity choice",
    )?;
    match (payload, action) {
        (Prompt::Route { player, drag, striker: None }, Action::MoveByPath { path, .. }) => {
            advance::<TRACE, R>(state, player, drag, Some(Some(path)), registry, trace);
        }
        (Prompt::Route { player, drag, striker: Some(striker) }, Action::MoveByPath { path, .. }) => {
            run_drag::<TRACE, R>(state, player, drag, striker, Some(path), registry, trace);
        }
        (Prompt::Offering { player, unit, to }, Action::ChooseEntity { entity_id: source }) => {
            if source.is_some() {
                crate::catalog::minion_conditions::set_unit_controller(state, unit, to);
                let given = state.unit_index(unit).is_some_and(|index| state.units[index].controller == to);
                if given {
                    state.identity_control.truces.push(Truce { restricted: to, protected: player, armed: false });
                }
            }
        }
        _ => unreachable!("validated identity choice"),
    }
    Ok(())
}
