//! Resumable spell and site effects pause for decisions, deaths and action windows.

use smallvec::SmallVec;

use crate::access_fee::Fee;
use crate::cards::{CardId, Keywords};
use crate::cemetery::Access;
use crate::casting::costs::{CostRule, Extra};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::{geometry, relocate::AuraShift};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TargetSpec, TraceHit, consume_ward};
use crate::engine::{Action, PromptReply, PullApartSource, check_state_based_with};
use crate::movement::forced::{ForcedMovement, Leg, Outcome, Tail, step_legal};
use crate::grid::{GRID_H, GRID_W, Loc, Region, bit, sq_of, xy_of};
use crate::casting::minion::{REGIONS, effect_locations};
use crate::movement::{ForcedMoves, protected_from_forced_move, steps_from};
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::unit_magic::FinalZone;

use crate::generated_rule_permissions::sequence::{
    Actor, Actors, Audience, Damage, HandFilter, Op, PROGRAMS, Program, Relation, Side, StrikeGuard, Strikes, Ward,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProgramId(pub(crate) u8);
impl ProgramId {
    fn plan(self) -> &'static Program {
        &PROGRAMS[usize::from(self.0)]
    }
    fn initial(self) -> Op {
        self.plan().ops[0]
    }
}

impl Audience {
    fn includes(self, controller: PlayerId, other: PlayerId) -> bool {
        match self {
            Self::Everyone => true,
            Self::Allies => controller == other,
            Self::Enemies => controller != other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Ask {
    Unit,
    Loc,
    Pair,
    PairWithRifts { hand_idx: usize },
    Card,
    CemeteryMinion,
    /// Which way an artifact faces, such as Sentinel Trap.
    Facing,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Prompt {
    player: PlayerId,
    ask: Ask,
}

// Keep historical replay labels for the original programs.
#[cfg(feature = "serde")]
fn serialize_kind<S: serde::Serializer>(kind: &ProgramId, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(kind.plan().replay)
}

/// The cursor addresses the next operation. A suspended prompt owns the preceding operation.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Run {
    ctx: EffectCtx,
    #[cfg_attr(feature = "serde", serde(serialize_with = "serialize_kind"))]
    kind: ProgramId,
    zone: Option<FinalZone>,
    /// A site Genesis: the site play it came from continues once it ends.
    site: bool,
    // The printing and square are already in ctx.
    site_entry: u32,
    /// Who answers the prompts.
    asker: PlayerId,
    stage: u8,
    ally: u16,
    target: u16,
    loc: Option<Loc>,
    taken: u8,
    /// A movement is in flight; its tail clears this.
    moving: bool,
    /// A fight started by the spell is in flight.
    fighting: bool,
    /// The ally holds Airborne from Harpyon Urge.
    granted: bool,
    /// The units or artifacts that can still be chosen.
    units: Vec<u16>,
    locs: Vec<Loc>,
    pairs: Vec<(u16, Loc)>,
    cards: Vec<CardId>,
    /// Corpses dealt face up so far: site, card, owner (Corpse Explosion).
    dealt: Vec<(u8, CardId, PlayerId)>,
    allow_done: bool,
    /// Units picked so far (Led Astray, Flanking Maneuver) or already moved (Tactical Move).
    chosen: Vec<u16>,
    /// Locations the ally has stood on (Whirling Blades).
    path: Vec<Loc>,
    /// Units at their destination after the last movement.
    arrived: Vec<u16>,
    answer: Option<Action>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    run: Option<Run>,
    /// Genesis runs waiting for a nested one to end.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    parked: Vec<Run>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        run: None,
        parked: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.run.is_none() && self.parked.is_empty()
    }
}

impl Effects {
    /// The card whose chosen ally is picking its target.
    pub(crate) fn targeting_card(&self) -> Option<CardId> {
        let run = self.run.as_ref()?;
        let asked = run.kind.plan().ops.get(usize::from(run.stage).checked_sub(1)?)?;
        matches!(asked, Op::ChooseRelative(..)).then_some(run.ctx.source_card)
    }
}

enum Flow {
    /// Finish the spell with these tokens entering their site.
    Tokens(crate::summon::EntryBatch),
    Group(Vec<crate::engine::PreparedStrike>),
    /// Run the next stage.
    Again,
    Ask(Ask),
    Step {
        moves: SmallVec<[(u16, Loc); 4]>,
        own: bool,
    },
    Fight {
        target: u16,
        at: Loc,
    },
    Damage(Vec<(u16, i16)>),
    Strike {
        striker: u16,
        target: u16,
    },
    /// Summon a card from hand; the spell settles with the entry.
    Enter {
        card: CardId,
        dest: Loc,
    },
    /// The effect is over; the card settles once deaths and windows have.
    Done,
    Finish,
}

const FINISHING: u8 = u8::MAX;

// --- Helpers ---

fn at(unit: &Unit) -> Loc {
    Loc { sq: unit.sq, region: unit.region }
}

fn allies(state: &GameState, controller: PlayerId) -> impl Iterator<Item = &Unit> {
    state.units.iter().filter(move |unit| unit.is_alive() && unit.controller == controller)
}

fn units_at<'a>(
    audience: Audience,
    state: &'a GameState,
    controller: PlayerId,
    locs: &'a [Loc],
) -> impl Iterator<Item = &'a Unit> {
    state.units.iter().filter(move |unit| {
        unit.is_alive()
            && audience.includes(controller, unit.controller)
            && locs.iter().any(|&loc| geometry::occupies(state, unit, loc))
    })
}

fn locations(state: &GameState, unit: &Unit) -> Vec<Loc> {
    geometry::locations(state, unit).collect()
}

fn placed(unit: &Unit, loc: Loc) -> Unit {
    let mut copy = *unit;
    copy.sq = loc.sq;
    copy.region = loc.region;
    copy.carried_by = None;
    copy
}

/// The unit's own one-step destinations.
fn own_steps(state: &GameState, unit: &Unit) -> Vec<Loc> {
    if unit.is_disabled() {
        return Vec::new();
    }
    steps_from(state, unit, state.terrain_masks()).collect()
}

/// Forced one-step destinations within the unit's region.
fn forced_steps(state: &GameState, actor: PlayerId, unit: &Unit) -> Vec<Loc> {
    if protected_from_forced_move(state, actor, unit) {
        return Vec::new();
    }
    let terrain = state.terrain_masks();
    let mut steps = Vec::new();
    let parts = geometry::locations(state, unit).filter(|_| geometry::expands(unit));
    for from in parts.chain((!geometry::expands(unit)).then(|| at(unit))) {
        for sq in geometry::squares(crate::grid::adjacent_mask(from.sq, terrain.wrap)) {
            let to = Loc { sq, region: from.region };
            if !steps.contains(&to) && step_legal(state, unit, to, terrain) {
                steps.push(to);
            }
        }
    }
    steps
}

/// A unit a spell can pick out: a minion in the caster's region the caster can see.
fn minion_target(state: &GameState, caster: &Unit, unit: &Unit) -> bool {
    !unit.is_avatar
        && unit.is_alive()
        && geometry::shares_region(state, at(caster), unit)
        && state.can_see_unit(caster, unit)
        && !state.unit_protected_from_magic(unit)
}

/// A unit an ally can target: in the ally's region and visible to it.
/// "An ally targets" isn't the spell targeting, so protection from magic doesn't matter.
fn ally_target(state: &GameState, ally: &Unit, unit: &Unit) -> bool {
    unit.is_alive()
        && unit.id != ally.id
        && geometry::locations(state, ally).any(|from| geometry::shares_region(state, from, unit))
        && state.can_see_unit(ally, unit)
}

fn share_location(state: &GameState, a: &Unit, b: &Unit) -> bool {
    geometry::locations(state, a).any(|loc| geometry::occupies(state, b, loc))
}

// --- Targets ---

pub(crate) fn target_spec(card: CardId) -> Option<TargetSpec> {
    if card.def().card_type != crate::cards::CardType::Magic {
        return None;
    }
    Some(match card.sequence()?.initial() {
        Op::FreezeObjects(a) => TargetSpec::PushLocation(a),
        Op::SelectAtTarget(a) => TargetSpec::GroupLocation(a),
        Op::CheckCastPair => TargetSpec::MoverWithTappedVictim,
        _ => TargetSpec::None,
    })
}

/// Locations in the caster's region, and Backstab's moving minion.
pub(crate) fn magic_choices(
    spec: TargetSpec,
    state: &GameState,
    caster: &Unit,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    let controller = caster.controller;
    match spec {
        TargetSpec::PushLocation(audience) | TargetSpec::GroupLocation(audience) => {
            let squares = state.terrain_masks().locations(caster.region);
            for sq in geometry::squares(squares) {
                let loc = Loc { sq, region: caster.region };
                let any = if matches!(spec, TargetSpec::PushLocation(_)) {
                    push_items(state, loc, audience, controller).next().is_some()
                } else {
                    units_at(audience, state, controller, &[loc]).any(|unit| unit.carried_by.is_none())
                };
                if any {
                    add(Some(sq), None);
                }
            }
        }
        TargetSpec::MoverWithTappedVictim => {
            for unit in &state.units {
                if minion_target(state, caster, unit)
                    && !tapped_victims(state, caster, controller, unit.id, None).is_empty()
                {
                    add(None, Some(unit.id));
                }
            }
        }
        _ => {}
    }
}

/// Tapped minions the mover can strike now or after one forced step.
pub(crate) fn tapped_victims(
    state: &GameState,
    caster: &Unit,
    actor: PlayerId,
    mover: u16,
    chosen: Option<u16>,
) -> SmallVec<[u16; 8]> {
    let mut out = SmallVec::new();
    let Some(mover) = state.live_unit(mover) else { return out };
    for unit in &state.units {
        if unit.id == mover.id || !unit.tapped || !minion_target(state, caster, unit) {
            continue;
        }
        if chosen.is_some_and(|id| id != unit.id) {
            continue;
        }
        if share_location(state, &mover, unit) || !contact_steps(state, actor, &mover, unit).is_empty() {
            out.push(unit.id);
        }
    }
    out
}

/// Where the mover can be pushed one step so that it shares a location with the victim.
fn contact_steps(state: &GameState, actor: PlayerId, mover: &Unit, victim: &Unit) -> Vec<Loc> {
    forced_steps(state, actor, mover).into_iter().filter(|&step| reaches(state, mover, step, victim)).collect()
}

/// Whether the step takes any part of `mover` to a location of `victim`.
fn reaches(state: &GameState, mover: &Unit, step: Loc, victim: &Unit) -> bool {
    geometry::occupies(state, victim, step)
        || !geometry::expands(mover) && share_location(state, &geometry::at_anchor(mover, step), victim)
}

static TAPPED_VICTIM: CostRule = CostRule {
    required: &[],
    optional: &[],
    discard_random_for_mana: false,
    extra_targets: Some(Extra { min: 1, max: 1, mana_each: 0, domain: crate::casting::costs::ExtraDomain::TappedVictim }),
};

static ABOVE_BURROWED: CostRule = CostRule {
    required: &[],
    optional: &[],
    discard_random_for_mana: false,
    extra_targets: Some(Extra { min: 0, max: u8::MAX, mana_each: 0, domain: crate::casting::costs::ExtraDomain::AboveBurrowed }),
};

pub(crate) fn rule(card: CardId) -> Option<&'static CostRule> {
    match card.sequence()?.initial() {
        Op::CheckCastPair => Some(&TAPPED_VICTIM),
        Op::FreezeBurrowed => Some(&ABOVE_BURROWED),
        _ => None,
    }
}

// --- Prompts ---

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        let Some(run) = state.spell_sequences.run.as_ref() else { return };
        if player != self.player {
            return;
        }
        match self.ask {
            Ask::Unit => run.units.iter().for_each(|&unit_id| offer(Action::ChooseUnit { unit_id })),
            Ask::Loc => run.locs.iter().for_each(|&dest| offer(Action::ChooseDestination { dest })),
            Ask::Pair | Ask::PairWithRifts { .. } => {
                run.pairs.iter().for_each(|&(id, at)| offer(Action::ChooseGenesisTarget { id: Some(id), at: Some(at) }));
                if let Ask::PairWithRifts { hand_idx } = self.ask {
                    road_rifts(state, run.ctx.sq, hand_idx).for_each(&mut offer);
                }
            }
            Ask::Card => run.cards.iter().for_each(|&card| offer(Action::ChooseCard { card: Some(card) })),
            Ask::Facing => crate::grid::CardinalDirection::ALL.into_iter()
                .for_each(|direction| offer(Action::ChooseDirection { direction })),
            Ask::CemeteryMinion => {
                for (source, _) in crate::cemetery::dead_minions(state, player) {
                    offer(Action::ChooseCemeteryCard { card: Some(source) });
                }
            }
        }
        if run.allow_done {
            offer(Action::ChooseEntity { entity_id: None });
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.spell_sequences.prompt = None;
    for run in std::mem::take(&mut state.spell_sequences.parked).iter().chain(state.spell_sequences.run.take().iter()) {
        end(state, run);
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry: _registry, trace: _trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    if let Action::ChooseCemeteryCard { card: Some(source) } = action
        && !crate::cemetery::dead_minions(state, player).any(|(candidate, _)| candidate == source)
    {
        return Err("minion no longer available in cemetery");
    }
    AccessPrompt::complete(&mut state.spell_sequences.prompt, player, action, "illegal effect choice")?;
    if let Some(run) = state.spell_sequences.run.as_mut() {
        run.answer = Some(action);
    }
    Ok(())
}

// --- Movement tail ---

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum AfterMove {
    Stepped,
}

impl AfterMove {
    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        outcome: &Outcome<'_>,
        _registry: &R,
        _trace: &mut Vec<TraceHit>,
    ) {
        let arrived = outcome.arrived(state);
        if let Some(run) = state.spell_sequences.run.as_mut() {
            run.moving = false;
            run.arrived = arrived;
            if let Some(endpoints) = outcome.extension(run.ally) {
                // A stationary portion is not on the path (Megamoeba FAQ).
                run.path.extend(endpoints);
            }
        }
    }
}

/// A fight the spell started has settled.
pub(crate) fn fight_done<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    _registry: &R,
    _trace: &mut Vec<TraceHit>,
) -> bool {
    match state.spell_sequences.run.as_mut() {
        Some(run) if run.fighting => {
            run.fighting = false;
            true
        }
        _ => false,
    }
}

// --- Casting ---

fn new_run(ctx: EffectCtx, kind: ProgramId, zone: Option<FinalZone>) -> Run {
    Run {
        ctx,
        kind,
        zone,
        site: false,
        site_entry: 0,
        asker: ctx.controller,
        stage: 0,
        ally: 0,
        target: 0,
        loc: None,
        taken: 0,
        moving: false,
        fighting: false,
        granted: false,
        units: Vec::new(),
        locs: Vec::new(),
        pairs: Vec::new(),
        cards: Vec::new(),
        dealt: Vec::new(),
        allow_done: false,
        chosen: Vec::new(),
        path: Vec::new(),
        arrived: Vec::new(),
        answer: None,
    }
}

pub(crate) fn execute<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    spell: crate::unit_magic::FinalZone,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let card = ctx.source_card;
    let Some(kind) = card.sequence() else { return false };
    ctx.begin_cast::<TRACE>(state, trace);
    state.kill_credit.record(crate::ecs::credit::Cause::Magic, ctx.source_unit, None);
    let mut run = new_run(ctx, kind, Some(spell));
    if kind.initial() == Op::CheckCastPair {
        run.target = ctx.target_unit.unwrap_or(0);
        if let Some(&victim) = crate::casting::costs::take_targets(state, ctx.controller, card).first() {
            run.ally = victim;
        }
    }
    state.spell_sequences.run = Some(run);
    true
}

pub(crate) fn copy_pending(state: &GameState) -> bool {
    state.spell_sequences.run.as_ref().and_then(|run| run.zone).is_some_and(|spell| spell.copied)
}

pub(crate) fn ready(state: &GameState) -> bool {
    state.phase != Phase::Over
        && state.death_flow.is_none()
        && crate::ecs::interrupt::Window::pending(state).is_none()
        // What a move set off comes before the next instruction.
        && !crate::movement::pursuit::ordering_arrivals(state)
        && state.spell_sequences.run.as_ref().is_some_and(|run| !run.moving && !run.fighting)
}

/// Keep a run that has just stepped. A Genesis it set off runs first.
fn park(state: &mut GameState, run: Run) {
    match state.spell_sequences.run.take() {
        Some(nested) => {
            state.spell_sequences.parked.push(run);
            state.spell_sequences.run = Some(nested);
        }
        None => state.spell_sequences.run = Some(run),
    }
}

/// Whether a site Genesis of this module is still resolving.
pub(crate) fn site_pending(state: &GameState) -> bool {
    state.spell_sequences.run.as_ref().is_some_and(|run| run.site) || !state.spell_sequences.parked.is_empty()
}

/// Continue the open spell once nothing else is waiting.
pub(crate) fn after_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    while ready(state) {
        let Some(mut run) = state.spell_sequences.run.take() else { return };
        match step::<TRACE, R>(state, &mut run, registry, trace) {
            Flow::Again => park(state, run),
            Flow::Done => {
                run.stage = FINISHING;
                park(state, run);
            }
            Flow::Finish => {
                let site = run.site;
                finish::<TRACE, R>(state, run, registry, trace);
                if site
                    && state.spell_sequences.run.is_none()
                    && let Some(outer) = state.spell_sequences.parked.pop()
                {
                    state.spell_sequences.run = Some(outer);
                    continue;
                }
                return;
            }
            Flow::Group(strikes) => {
                state.spell_sequences.run = Some(run);
                crate::damage::scripted::start_group::<TRACE, R>(state, strikes, None, registry, trace);
            }
            Flow::Strike { striker, target } => {
                run.stage = FINISHING;
                state.spell_sequences.run = Some(run);
                crate::damage::scripted::start_strike::<TRACE, R>(
                    state,
                    striker,
                    target,
                    crate::damage::scripted::Return::Caller,
                    registry,
                    trace,
                );
            }
            Flow::Damage(hits) => {
                let ctx = run.ctx;
                run.stage = FINISHING;
                state.spell_sequences.run = Some(run);
                crate::damage::scripted::start_effect::<TRACE, R>(
                    state,
                    ctx,
                    hits,
                    crate::damage::scripted::Return::Caller,
                    registry,
                    trace,
                );
            }
            Flow::Fight { target, at } => {
                let Some(ally) = state.live_unit(run.ally) else {
                    run.stage = FINISHING;
                    state.spell_sequences.run = Some(run);
                    continue;
                };
                run.fighting = true;
                state.spell_sequences.run = Some(run);
                crate::combat::spell_fight::<TRACE, R>(state, ally, target, at, registry, trace);
            }
            Flow::Tokens(batch) => {
                batch.finishing(run.zone).settle::<TRACE, R>(state, registry, trace);
                return;
            }
            Flow::Enter { card, dest } => {
                let player = run.ctx.controller;
                let seat = &mut state.players[usize::from(player)];
                if let Some(slot) = seat.hand.iter().position(|&held| held == card) {
                    seat.remove_hand_card(slot);
                }
                let mut batch = crate::summon::EntryBatch::default().finishing(run.zone);
                match crate::summon::MinionEntry::prepare(state, card, player, player, dest) {
                    Ok(plan) => {
                        if let Some(id) = plan.enter(state) {
                            batch.push(id);
                        }
                    }
                    Err(_) => state.players[usize::from(player)].banished.push(card),
                }
                batch.resume::<TRACE, R>(state, registry, trace);
                return;
            }
            Flow::Ask(ask) => {
                run.answer = None;
                let prompt = Prompt { player: run.asker, ask };
                let optional = run.allow_done;
                state.spell_sequences.run = Some(run);
                let mut answer = Action::ChooseEntity { entity_id: None };
                if let Some(frame) = AccessPrompt::new_if(state, prompt, |offers| match offers {
                    [] => false,
                    [only] if !optional => {
                        answer = *only;
                        false
                    }
                    _ => true,
                }) {
                    state.spell_sequences.prompt = Some(frame);
                    return;
                }
                state.spell_sequences.run.as_mut().expect("run kept").answer = Some(answer);
            }
            Flow::Step { moves, own } => {
                let actor = run.ctx.controller;
                let mut legs = moves
                    .iter()
                    .filter_map(|&(id, to)| Leg::along(state, id, &[to]))
                    .map(|leg| if own { leg.lure() } else { leg })
                    .peekable();
                let movement = legs
                    .peek()
                    .is_some()
                    .then(|| ForcedMovement::new(actor, legs, Tail::SpellMove(AfterMove::Stepped)));
                run.moving = movement.is_some();
                run.arrived.clear();
                state.spell_sequences.run = Some(run);
                if let Some(movement) = movement {
                    movement.run::<TRACE, R>(state, registry, trace);
                }
            }
        }
    }
}

/// Release what the spell holds and put the card where it belongs.
fn end(state: &mut GameState, run: &Run) {
    // Only the consumed run owns these cards, including on terminal cancellation.
    for &(_, card, owner) in &run.dealt {
        state.players[usize::from(owner)].banished.push(card);
    }
    if run.granted
        && let Some(index) = state.unit_index(run.ally)
    {
        let count = &mut state.units[index].resolving_flights;
        *count = std::num::NonZeroU8::new(count.expect("active flight").get() - 1);
        state.refresh_ongoing_effects();
    }
    if let Some(zone) = run.zone {
        zone.transfer(state);
    }
}

fn finish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    run: Run,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    end(state, &run);
    if state.phase == Phase::Over {
        return;
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
    let draw = run.kind.plan().draw;
    if draw != 0 {
        crate::resolution::declared_draw::start(
            state,
            run.ctx.controller,
            run.ctx.source_card,
            draw,
            crate::resolution::declared_draw::Completion::Resume,
        );
        crate::resolution::declared_draw::resume::<TRACE, R>(state, registry, trace);
    }
    if run.site {
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
}

// --- Stages ---

fn ask_units(run: &mut Run, units: Vec<u16>, allow_done: bool) -> Flow {
    run.units = units;
    run.allow_done = allow_done;
    Flow::Ask(Ask::Unit)
}

fn ask_locs(run: &mut Run, locs: Vec<Loc>, allow_done: bool) -> Flow {
    run.locs = locs;
    run.allow_done = allow_done;
    Flow::Ask(Ask::Loc)
}

fn picked_unit(run: &mut Run) -> Option<u16> {
    match run.answer.take() {
        Some(Action::ChooseUnit { unit_id }) => Some(unit_id),
        _ => None,
    }
}

fn picked_loc(run: &mut Run) -> Option<Loc> {
    match run.answer.take() {
        Some(Action::ChooseDestination { dest }) => Some(dest),
        _ => None,
    }
}

// A single recipient can use the interruptible strike. Multiple strikes must
// snapshot all bonuses together before any lance breaks or death resolves.
fn strike_all(state: &mut GameState, striker: u16, targets: &[u16]) -> Flow {
    match targets {
        [] => Flow::Done,
        &[target] => Flow::Strike { striker, target },
        _ => Flow::Group(crate::engine::strike_units_together(state, striker, targets)),
    }
}

fn step<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    run: &mut Run,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Flow {
    if run.stage == FINISHING {
        return Flow::Finish;
    }

    // A Genesis follows the permanent. The chooser remains the original controller.
    if run.site {
        let source = crate::ecs::site_genesis::Occurrence::at(run.ctx.source_card, run.ctx.sq, run.site_entry);
        let Some(site) = source.find(state).filter(|site| !site.is_rubble) else {
            return Flow::Done;
        };
        run.ctx.sq = site.sq;
    }
    step_ops::<TRACE, R>(state, run, registry, trace, run.kind.plan().ops)
}

// Use the same predicate for existential actor checks, ordered offers and a single commit.
fn related(state: &GameState, controller: PlayerId, ally: &Unit, unit: &Unit, relation: Relation) -> bool {
    match relation {
        Relation::AdjacentEnemy | Relation::AdjacentDisjointEnemy => {
            unit.controller != controller
                && ally_target(state, ally, unit)
                && geometry::in_proximity(state, ally, unit, false)
                && (relation == Relation::AdjacentEnemy || !share_location(state, ally, unit))
        }
        Relation::WeakerMinion => {
            !unit.is_avatar
                && ally_target(state, ally, unit)
                && !state.unit_protected_from_magic(unit)
                && state.unit_power(unit) < state.unit_power(ally)
                && flight_distance(state, ally, at(ally), &locations(state, unit)).is_some()
        }
        Relation::NearbyEnemyAtSite => {
            unit.controller != ally.controller
                && !unit.is_avatar
                && unit.is_alive()
                && !tempting_steps(state, ally, unit).is_empty()
        }
    }
}

/// Where `ally` can tempt a unit at a nearby site to step. They can be in different regions (FAQ
/// 7deaa843-bdf1-4026-be43-f04865043469, Lure). A unit that can't reach the ally's region gets as close as it can: above
/// or below the ally.
fn tempting_steps(state: &GameState, ally: &Unit, unit: &Unit) -> SmallVec<[Loc; 4]> {
    let near = geometry::surrounding_squares(geometry::occupied_squares(ally), state.edges_connected(), true);
    let at_site = |part: Loc| near & bit(part.sq) != 0 && state.sites[usize::from(part.sq)].is_some();
    let closer = |goals| crate::casting::reactions::closer_steps_from(state, unit, &goals, at_site);
    let steps = closer(crate::casting::reactions::goals(state, ally));
    if steps.is_empty() { closer([geometry::occupied_squares(ally); 4]) } else { steps }
}

fn collect_more(run: &mut Run) -> bool {
    if let Some(id) = picked_unit(run) {
        run.chosen.push(id);
        run.units.retain(|&unit| unit != id);
        if !run.units.is_empty() {
            run.stage -= 1;
            return true;
        }
    }
    false
}
fn artifacts(pile: &[CardId], rarity: Option<crate::cards::Rarity>) -> Vec<CardId> {
    let mut found: Vec<CardId> = Vec::new();
    for &card in pile {
        if card.def().card_type == crate::cards::CardType::Artifact
            && rarity.is_none_or(|rarity| card.def().rarity == rarity)
            && !found.contains(&card)
        {
            found.push(card);
        }
    }
    found
}
fn can_submerge(state: &GameState, run: &Run, water: u8) -> bool {
    let wanted = crate::cards::Thresholds { air: 0, earth: 0, fire: 0, water };
    site_here(state, run)
        && state.thresholds_of(run.ctx.controller).meets(wanted)
        && state.terrain_masks().locations(Region::Underwater) & bit(run.ctx.sq) != 0
        && state.next_id != 0
}

fn road_rifts(state: &GameState, road: u8, hand_idx: usize) -> impl Iterator<Item = Action> + '_ {
    let wrap = state.terrain_masks().wrap;
    // Rift Valley arrives as the sites shift. The Road itself may slide away from the gap.
    geometry::squares(crate::grid::adjacent_area(road, wrap))
        .filter(|&sq| !crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq))
        .flat_map(move |sq| {
            crate::grid::CardinalDirection::ALL.into_iter().filter_map(move |direction| {
                let shift = crate::catalog::rift::RiftShift::plan(state, sq, direction)?;
                let adjacent = crate::grid::adjacent_mask(shift.destination_of(road), wrap);
                (adjacent & bit(sq) != 0).then_some(Action::PullApart {
                    source: PullApartSource::Site { hand_idx: Some(hand_idx), copy_from: None },
                    sq,
                    direction,
                })
            })
        })
}

fn open_for_site(state: &GameState, sq: u8) -> bool {
    state.sites[usize::from(sq)].is_none_or(|site| site.replaceable_rubble())
        && !crate::catalog::site_modifiers::salt_the_earth_blocks_site_play(state, sq)
}

fn choose_hand(state: &GameState, run: &mut Run, filter: HandFilter) -> Flow {
    let controller = run.ctx.controller;
    let cards = match filter {
        HandFilter::KnightSirDame => {
            let Some(mortal) = state.live_unit(run.ally) else { return Flow::Done };
            let dest = at(&mortal);
            let terrain = state.terrain_masks();
            let mut cards: Vec<CardId> = Vec::new();
            for &card in &state.players[usize::from(controller)].hand {
                if card.is_knight_sir_or_dame()
                    && card.def().cast_type() == crate::cards::CardType::Minion
                    && !cards.contains(&card)
                    && crate::casting::minion::summon_allowed(state, controller, card, dest, &terrain)
                {
                    cards.push(card);
                }
            }
            // Capture the destination. The actor is no longer a dependency.
            run.loc = Some(dest);
            run.ally = 0;
            cards
        }
        HandFilter::SubmersibleArtifact(water) => {
            if !can_submerge(state, run, water) {
                return Flow::Done;
            }
            let mut cards: Vec<CardId> = Vec::new();
            for &card in &state.players[usize::from(controller)].hand {
                if card.def().card_type == crate::cards::CardType::Artifact
                    && !cards.contains(&card)
                {
                    cards.push(card);
                }
            }

            cards
        }
        HandFilter::TradableArtifact if !state.can_pay_access(controller, 0) => Vec::new(),
        HandFilter::TradableArtifact => {
            let seat = &state.players[usize::from(controller)];
            artifacts(&seat.hand, None)
                .into_iter()
                .filter(|card| {
                    seat.collection.iter().any(|other| {
                        other.def().card_type == crate::cards::CardType::Artifact
                            && other.def().rarity == card.def().rarity
                    })
                })
                .collect()
        }
    };
    if cards.is_empty() {
        return Flow::Done;
    }
    run.cards = cards;
    run.allow_done = true;
    Flow::Ask(Ask::Card)
}

fn step_ops<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    run: &mut Run,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    ops: &[Op],
) -> Flow {
    let controller = run.ctx.controller;
    let cursor = usize::from(run.stage);
    // A prompted selection binds once, before its first dependent operation.
    match cursor.checked_sub(1).and_then(|prev| ops.get(prev)) {
        Some(Op::ChooseAlly(_)) => {
            let Some(ally) = picked_unit(run).and_then(|id| state.live_unit(id)).filter(|u| u.controller == controller)
            else {
                return Flow::Done;
            };
            run.ally = ally.id;
        }
        Some(Op::ChooseRelative(relation, ward)) => {
            let Some(target) = picked_unit(run) else { return Flow::Done };
            let Some(index) = state.unit_index(target) else { return Flow::Done };
            let Some(actor) = state.live_unit(run.ally) else { return Flow::Done };
            if actor.controller != controller || !related(state, controller, &actor, &state.units[index], *relation) {
                return Flow::Done;
            }
            run.target = target;
            if *ward == Ward::CheckWard && consume_ward(&mut state.units[index]) {
                return Flow::Done;
            }
        }
        _ => {}
    }
    let Some(&op) = ops.get(cursor) else { return Flow::Done };
    run.stage += 1;
    match op {
        Op::ChooseWalker(actors) => {
            let units: Vec<u16> = ally_ids(state, run, |unit| {
                (actors == Actors::One || !run.chosen.contains(&unit.id)) && !own_steps(state, unit).is_empty()
            });
            ask_units(run, units, false)
        }
        Op::StartPath(strikes) => {
            let Some(ally) = picked_unit(run).and_then(|id| state.live_unit(id)).filter(|u| u.controller == controller)
            else {
                return Flow::Done;
            };
            run.ally = ally.id;
            run.taken = 0;
            if matches!(strikes, Strikes::AlongPath(_)) {
                run.path.clear();
                if !geometry::expands(&ally) {
                    run.path.extend(geometry::locations(state, &ally));
                }
            }
            Flow::Again
        }
        Op::OfferStep(limit) => {
            let Some(ally) = state.live_unit(run.ally).filter(|_| run.taken < limit) else {
                run.stage += 2;
                return Flow::Again;
            };
            let steps = own_steps(state, &ally);
            if steps.is_empty() {
                run.stage += 2;
                return Flow::Again;
            }
            ask_locs(run, steps, true)
        }
        Op::TakeStep => match picked_loc(run) {
            Some(dest) => Flow::Step { moves: SmallVec::from_slice(&[(run.ally, dest)]), own: true },
            None => {
                run.stage += 1;
                Flow::Again
            }
        },
        Op::RecordArrival(strikes) => {
            if run.arrived.contains(&run.ally)
                && let Some(ally) = state.live_unit(run.ally)
            {
                run.taken += 1;
                if matches!(strikes, Strikes::AlongPath(_)) && !geometry::expands(&ally) {
                    run.path.extend(geometry::locations(state, &ally));
                }
                run.stage -= 3;
            }
            Flow::Again
        }
        Op::FinishPath(actors, strikes) => {
            if let Strikes::AlongPath(audience) = strikes
                && run.taken > 0
                && state.live_unit(run.ally).is_some()
            {
                let targets: Vec<_> =
                    units_at(audience, state, run.ctx.controller, &run.path).map(|u| u.id).collect();
                if actors == Actors::One {
                    run.stage = FINISHING;
                    return strike_all(state, run.ally, &targets);
                }
                run.chosen.push(run.ally);
                run.stage -= 6;
                return Flow::Group(crate::engine::strike_units_together(state, run.ally, &targets));
            }
            if actors == Actors::One {
                return Flow::Done;
            }
            run.chosen.push(run.ally);
            run.stage -= 6;
            Flow::Again
        }
        Op::ChooseAlly(filter) => {
            let units = ally_ids(state, run, |unit| match filter {
                Actor::AnyAlly => true,
                Actor::With(r) => state.units.iter().any(|other| related(state, controller, unit, other, r)),
                Actor::OrdinaryMortal => {
                    unit.card.def().rarity == crate::cards::Rarity::Ordinary
                        && state.belongs_to(unit, crate::generated_cards::MORTAL_MINION_TYPE)
                }
            });
            ask_units(run, units, false)
        }
        Op::ChooseRelative(r, _) => {
            let Some(ally) = state.live_unit(run.ally) else { return Flow::Done };
            ask_units(
                run,
                state.units.iter().filter(|other| related(state, controller, &ally, other, r)).map(|u| u.id).collect(),
                false,
            )
        }
        Op::MayStep => {
            let Some(ally) = state.live_unit(run.ally) else { return Flow::Done };
            let steps = own_steps(state, &ally);
            if steps.is_empty() {
                run.stage += 1;
                return Flow::Again;
            }
            ask_locs(run, steps, true)
        }
        Op::StepActor => match picked_loc(run) {
            Some(dest) => Flow::Step { moves: SmallVec::from_slice(&[(run.ally, dest)]), own: true },
            None => Flow::Again,
        },
        Op::SelectPortion => {
            let Some(ally) = state.live_unit(run.ally) else { return Flow::Done };
            let here = locations(state, &ally);
            if here.len() > 1 {
                return ask_locs(run, here, false);
            }
            run.loc = here.first().copied();
            run.stage += 1;
            Flow::Again
        }
        Op::BindPortion => {
            run.loc = picked_loc(run);
            Flow::Again
        }
        Op::StrikeHere(audience) => {
            if let Some(loc) =
                run.loc.filter(|&loc| state.live_unit(run.ally).is_some_and(|u| geometry::occupies(state, &u, loc)))
            {
                let targets: Vec<u16> =
                    units_at(audience, state, run.ctx.controller, &[loc]).map(|unit| unit.id).collect();
                run.stage = FINISHING;
                let result = strike_all(state, run.ally, &targets);
                if matches!(result, Flow::Done) {
                    crate::catalog::area_effects::interrupt::<TRACE>(state, trace);
                }
                return result;
            }
            Flow::Done
        }
        Op::ChooseEquipment => {
            let target = run.target;
            let carried: Vec<u16> =
                state.artifacts.iter().filter(|a| a.carried_by == Some(target)).map(|a| a.id).collect();
            if carried.len() > 1 {
                return ask_units(run, carried, false);
            }
            run.units = carried;
            run.answer = run.units.first().map(|&unit_id| Action::ChooseUnit { unit_id });
            Flow::Again
        }
        Op::BreakEquipment => {
            if let Some(id) = picked_unit(run) {
                let Some(index) = state.artifacts.iter().position(|a| a.id == id && a.carried_by == Some(run.target))
                else {
                    return Flow::Done;
                };
                if state.live_unit(run.ally).is_none() || state.live_unit(run.target).is_none() {
                    return Flow::Done;
                }
                use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
                let _ = remove_artifact_at(state, index, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder);
            }
            Flow::Again
        }
        Op::Strike(guard, striker) => {
            let (striker, target) = if striker == crate::generated_rule_permissions::sequence::Striker::DeclaredMover {
                (run.target, run.ally)
            } else {
                (run.ally, run.target)
            };
            let (Some(a), Some(b)) = (state.live_unit(striker), state.live_unit(target)) else { return Flow::Done };
            if guard == StrikeGuard::Together && !share_location(state, &a, &b) {
                return Flow::Done;
            }
            Flow::Strike { striker, target }
        }
        Op::GrantFlight => {
            let Some(ally) = state.unit_index(run.ally) else { return Flow::Done };
            if !run.granted {
                let count = &mut state.units[ally].resolving_flights;
                let active = count.map_or(0, std::num::NonZeroU8::get);
                *count = std::num::NonZeroU8::new(active.checked_add(1).expect("flight nesting limit"));
                run.granted = true;
                state.refresh_ongoing_effects();
            }
            Flow::Again
        }
        Op::Approach => {
            let (Some(ally), Some(target)) = (state.live_unit(run.ally), state.live_unit(run.target)) else {
                return Flow::Done;
            };
            let goals = locations(state, &target);
            if goals.iter().any(|&loc| geometry::occupies(state, &ally, loc)) {
                run.stage += 1;
                return Flow::Again;
            }
            let Some(remaining) = flight_distance(state, &ally, at(&ally), &goals) else { return Flow::Done };
            let steps: Vec<Loc> = own_steps(state, &ally)
                .into_iter()
                .filter(|&step| flight_distance(state, &ally, step, &goals).is_some_and(|d| d + 1 == remaining))
                .collect();
            ask_locs(run, steps, false)
        }
        Op::FlyStep => match picked_loc(run) {
            Some(dest) => {
                run.stage -= 2;
                run.arrived.clear();
                Flow::Step { moves: SmallVec::from_slice(&[(run.ally, dest)]), own: true }
            }
            None => Flow::Done,
        },
        Op::SwapSteps => {
            let target = run.target;
            let (Some(ally), Some(enemy)) = (state.live_unit(run.ally), state.live_unit(target)) else { return Flow::Done };
            let to_enemy = own_steps(state, &ally).into_iter().find(|&step| reaches(state, &ally, step, &enemy));
            let to_ally = own_steps(state, &enemy).into_iter().find(|&step| reaches(state, &enemy, step, &ally));
            let moves: SmallVec<[(u16, Loc); 4]> =
                to_enemy.map(|dest| (ally.id, dest)).into_iter().chain(to_ally.map(|dest| (enemy.id, dest))).collect();
            Flow::Step { moves, own: true }
        }
        Op::FightIfBothArrived => {
            if run.arrived.contains(&run.ally)
                && run.arrived.contains(&run.target)
                && let (Some(ally), Some(enemy)) = (state.live_unit(run.ally), state.live_unit(run.target))
            {
                let here = geometry::locations(state, &enemy);
                let at = here.into_iter().find(|&at| geometry::occupies(state, &ally, at)).unwrap_or(self::at(&enemy));
                return Flow::Fight { target: enemy.id, at };
            }
            Flow::Done
        }
        Op::ChooseCloser => {
            let (Some(ally), Some(enemy)) = (state.live_unit(run.ally), state.live_unit(run.target)) else {
                return Flow::Done;
            };
            let steps: Vec<Loc> = tempting_steps(state, &ally, &enemy).into_iter().collect();
            ask_locs(run, steps, false)
        }
        Op::StepTarget => match picked_loc(run) {
            Some(dest) => {
                run.stage = FINISHING;
                Flow::Step { moves: SmallVec::from_slice(&[(run.target, dest)]), own: true }
            }
            None => Flow::Done,
        },
        Op::CheckCastPair => {
            let (mover, victim) = (run.target, run.ally);
            let (Some(a), Some(b)) = (state.live_unit(mover), state.live_unit(victim)) else { return Flow::Done };
            let origin = Loc { sq: run.ctx.sq, region: run.ctx.region };
            if !b.tapped || [a, b].iter().any(|u| u.is_avatar || state.unit_protected_from_magic(u)
                || !geometry::shares_region(state, origin, u)) {
                return Flow::Done;
            }
            let mut warded = false;
            for unit in [a, b] {
                if unit.controller != controller {
                    let index = state.unit_index(unit.id).expect("live");
                    warded |= consume_ward(&mut state.units[index]);
                }
            }
            if warded {
                return Flow::Done;
            }
            Flow::Again
        }
        Op::ChooseContact => {
            let (Some(a), Some(b)) = (state.live_unit(run.target), state.live_unit(run.ally)) else { return Flow::Done };
            if share_location(state, &a, &b) {
                run.stage += 1;
                return Flow::Again;
            }
            let dests = contact_steps(state, controller, &a, &b);
            ask_locs(run, dests, false)
        }
        Op::PushToContact => match picked_loc(run) {
            Some(dest) => Flow::Step { moves: SmallVec::from_slice(&[(run.target, dest)]), own: false },
            None => Flow::Done,
        },
        Op::FreezeObjects(audience) => {
            let Some(sq) = run.ctx.target_sq else { return Flow::Done };
            let loc = Loc { sq, region: run.ctx.region };
            run.loc = Some(loc);
            run.units = push_items(state, loc, audience, controller).collect();
            Flow::Again
        }
        Op::ChoosePush => {
            let terrain = state.terrain_masks();
            let mut pairs = Vec::new();
            for &id in &run.units {
                if let Some(unit) = state.live_unit(id) {
                    pairs.extend(forced_steps(state, controller, &unit).into_iter().map(|to| (id, to)));
                } else if let Some(artifact) = state.artifacts.iter().find(|a| a.id == id && a.carried_by.is_none()) {
                    let adjacent = crate::grid::adjacent_mask(artifact.sq, terrain.wrap);
                    let open = terrain.locations(artifact.region) & adjacent;
                    pairs.extend(geometry::squares(open).map(|sq| (id, Loc { sq, region: artifact.region })));
                } else if let Some(aura) = state.auras.iter().find(|a| a.id == id) {
                    pairs.extend(AuraShift::steps(aura, terrain).map(|shift| (id, shift.dest)));
                }
            }
            if pairs.is_empty() {
                return Flow::Done;
            }
            run.pairs = pairs;
            run.allow_done = false;
            Flow::Ask(Ask::Pair)
        }
        Op::PushOne => {
            let Some((id, dest)) = picked_pair(run) else { return Flow::Done };
            run.units.retain(|&item| item != id);
            run.stage -= 2;
            if let Some(unit) = state.live_unit(id) {
                if protected_from_forced_move(state, controller, &unit)
                    || !step_legal(state, &unit, dest, state.terrain_masks())
                {
                    return Flow::Again;
                }
                return Flow::Step { moves: SmallVec::from_slice(&[(id, dest)]), own: false };
            }
            if let Some(index) = state.artifacts.iter().position(|a| a.id == id) {
                let artifact = state.artifacts[index];
                let terrain = state.terrain_masks();
                if artifact.carried_by.is_some()
                    || artifact.region != dest.region
                    || crate::grid::adjacent_mask(artifact.sq, terrain.wrap)
                        & terrain.locations(artifact.region)
                        & bit(dest.sq)
                        == 0
                {
                    return Flow::Again;
                }
                if TRACE {
                    trace.push(TraceHit {
                        card: artifact.card,
                        controller: artifact.controller,
                        hook_kind: HookKind::ArtifactStep { from: artifact.sq, to: dest.sq },
                    });
                }
                state.artifacts[index].sq = dest.sq;
                let mut moves = ForcedMoves::new();
                crate::ecs::relocate::relocate_cage_prisoners(state, &artifact, dest, &mut moves);
                if !moves.is_empty() {
                    crate::catalog::cage::Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
                }
            } else if let Some(index) = state.auras.iter().position(|a| a.id == id) {
                let Some(shift) =
                    AuraShift::steps(&state.auras[index], state.terrain_masks()).find(|shift| shift.dest == dest)
                else {
                    return Flow::Again;
                };
                shift.commit::<TRACE>(state, index, trace);
                state.refresh_ongoing_effects();
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
            Flow::Again
        }
        Op::SelectAtTarget(audience) => {
            let Some(sq) = run.ctx.target_sq else { return Flow::Done };
            let loc = Loc { sq, region: run.ctx.region };
            let units: Vec<u16> = units_at(audience, state, controller, &[loc])
                .filter(|u| u.carried_by.is_none())
                .map(|u| u.id)
                .collect();
            if units.is_empty() {
                return Flow::Done;
            }
            ask_units(run, units, true)
        }
        Op::CollectMore => {
            if collect_more(run) {
                Flow::Ask(Ask::Unit)
            } else {
                Flow::Again
            }
        }
        Op::CommonStep => {
            run.chosen.retain(|&id| state.live_unit(id).is_some_and(|unit| !own_steps(state, &unit).is_empty()));
            let mut common: Option<Vec<Loc>> = None;
            for &id in &run.chosen {
                let steps = own_steps(state, &state.live_unit(id).expect("kept"));
                common = Some(match common {
                    None => steps,
                    Some(previous) => previous.into_iter().filter(|loc| steps.contains(loc)).collect(),
                });
            }
            let dests = common.unwrap_or_default();
            if dests.is_empty() {
                return Flow::Done;
            }
            ask_locs(run, dests, false)
        }
        Op::MoveTogether => match picked_loc(run) {
            Some(dest) => {
                run.stage = FINISHING;
                Flow::Step { moves: run.chosen.iter().map(|&id| (id, dest)).collect(), own: true }
            }
            None => Flow::Done,
        },
        Op::ChooseOrigin(offset) => {
            let mut sources: Vec<Loc> = Vec::new();
            for unit in allies(state, controller) {
                for loc in geometry::locations(state, unit) {
                    if !sources.contains(&loc) && !teleport_dests(state, controller, offset, loc).is_empty() {
                        sources.push(loc);
                    }
                }
            }
            ask_locs(run, sources, false)
        }
        Op::ChooseDestination(offset) => {
            let Some(src) = picked_loc(run) else { return Flow::Done };
            run.loc = Some(src);
            let dests = teleport_dests(state, controller, offset, src);
            ask_locs(run, dests, false)
        }
        Op::SelectFits => {
            let (Some(src), Some(dest)) = (run.loc, picked_loc(run)) else { return Flow::Done };
            let terrain = state.terrain_masks();
            let units: Vec<u16> = teleport_movers(state, controller, src)
                .into_iter()
                .filter(|unit| geometry::teleport_anchor(state, unit, src, dest, terrain).is_some())
                .map(|unit| unit.id)
                .collect();
            run.path = vec![dest];
            ask_units(run, units, true)
        }
        Op::TeleportTogether => {
            if collect_more(run) {
                return Flow::Ask(Ask::Unit);
            }
            let (Some(&dest), Some(src)) = (run.path.first(), run.loc) else { return Flow::Done };
            let terrain = state.terrain_masks();
            if run.chosen.iter().any(|&id| {
                state.live_unit(id).is_none_or(|u| {
                    u.controller != controller
                        || u.carried_by.is_some()
                        || !geometry::occupies(state, &u, src)
                        || geometry::teleport_anchor(state, &u, src, dest, terrain).is_none()
                })
            }) {
                return Flow::Done;
            }
            let moves = crate::catalog::site_triggers::leave_together(state, |state| {
                let mut moves = ForcedMoves::new();
                for &id in &run.chosen {
                    if let Some(index) = state.unit_index(id)
                        && let Some(anchor) = geometry::teleport_anchor(state, &state.units[index], src, dest, terrain)
                    {
                        moves.extend_from_slice(&crate::catalog::cage::teleport_unit_with_moves(state, index, anchor));
                    }
                }
                moves
            });
            if !moves.is_empty() {
                crate::catalog::cage::Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
            }
            Flow::Done
        }
        Op::FreezeBurrowed => {
            // The acting allies and their optional targets were fixed before
            // casting. Never substitute another ally if one has disappeared.
            for (actor, target) in crate::casting::costs::take_assignments(state, controller, run.ctx.source_card) {
                run.units.push(actor);
                run.chosen.push(target);
            }
            Flow::Again
        }
        Op::ChooseAbove => {
            // Recheck all targets before moving any of them. Several allies
            // may have chosen the same card, which can be dragged only once.
            let mut valid = Vec::new();
            for (actor, target) in run.units.drain(..).zip(run.chosen.drain(..)) {
                if !valid.contains(&target) && drag_targets(state, &run.ctx, actor).contains(&target) {
                    valid.push(target);
                }
            }
            run.chosen = valid;
            Flow::Again
        }
        Op::Drag(ward) => {
            crate::movement::subsurface::drag_below::<TRACE, R>(
                state, controller, &run.chosen, ward == Ward::CheckWard, registry, trace,
            );
            Flow::Done
        }
        Op::ChooseArea => {
            let wrap = state.terrain_masks().wrap;
            let anchors: Vec<Loc> = (0..crate::grid::NUM_SQUARES as u8)
                .filter(|&anchor| {
                    square_area(anchor, wrap)
                        .is_some_and(|area| area.iter().any(|&sq| state.sites[usize::from(sq)].is_some()))
                })
                .map(|sq| Loc { sq, region: crate::grid::Region::Surface })
                .collect();
            ask_locs(run, anchors, false)
        }
        Op::BindSites => {
            let Some(anchor) = picked_loc(run) else { return Flow::Done };
            let wrap = state.terrain_masks().wrap;
            let Some(area) = square_area(anchor.sq, wrap) else { return Flow::Done };
            let mut sites: Vec<u8> = area.into_iter().filter(|&sq| state.sites[usize::from(sq)].is_some()).collect();
            sites.sort_unstable();
            sites.reverse();
            run.locs = sites.into_iter().map(|sq| Loc { sq, region: crate::grid::Region::Surface }).collect();
            Flow::Again
        }
        Op::ChooseCorpseSite => {
            // FAQ 0952f32e-df25-4a75-8c17-a9f9bc93909e: "You choose which minions you deal to each site." With fewer
            // corpses than sites, that includes which sites go without one.
            let corpses = crate::cemetery::dead_minions(state, controller).count();
            let owes = run.dealt.is_empty() && state.cemetery_access(controller) == Access::Unavailable;
            if corpses == 0 || corpses >= run.locs.len() || owes {
                return Flow::Again;
            }
            run.allow_done = false;
            Flow::Ask(Ask::Loc)
        }
        Op::ChooseDeadMinion => {
            if let Some(dest) = picked_loc(run) {
                run.locs.retain(|site| *site != dest);
                run.locs.push(dest);
            }
            let Some(site) = run.locs.last().copied() else {
                run.stage += 1;

                return Flow::Again;
            };
            // The first corpse pays for all of them, so only it can be declined.
            let access = state.cemetery_access(controller);
            let owes = run.dealt.is_empty() && access != Access::Free;
            if owes && (access == Access::Unavailable || crate::cemetery::dead_minions(state, controller).next().is_none()) {
                run.stage += 1;
                return Flow::Again;
            }
            run.loc = Some(site);
            run.allow_done = owes;
            Flow::Ask(Ask::CemeteryMinion)
        }
        Op::HoldForSite => {
            // An empty domain advances to damage. Each successful reservation
            // removes the selected copy before constructing the next domain.
            if let (Some(Action::ChooseCemeteryCard { card: Some(source) }), Some(site)) = (run.answer.take(), run.loc) {
                let fee = if run.dealt.is_empty() { state.pay_access(controller) } else { Some(Fee::PAID) };
                let Some(fee) = fee else { return Flow::Again };
                let card = state.players[usize::from(source.owner)].remove_cemetery_card(source.index, fee);
                run.dealt.push((site.sq, card, source.owner));
                run.locs.pop();
                run.stage -= 3;
            }
            Flow::Again
        }
        Op::DamageSites(amount, audience) => {
            // A site's "there" covers its surface and its subsurface.
            let mut hits: Vec<(u16, i16)> = Vec::new();
            for &(sq, card, _) in &run.dealt {
                let power = match amount {
                    Damage::Fixed(n) => n,
                    Damage::PrintedPower => {
                        (i16::from(card.def().attack.unwrap_or(0)) + i16::from(card.def().defence.unwrap_or(0))) / 2
                    }
                };
                hits.extend(
                    state
                        .units
                        .iter()
                        .filter(|unit| {
                            unit.is_alive()
                                && audience.includes(controller, unit.controller)
                                && geometry::locations(state, unit)
                                    .any(|at| at.sq == sq && at.region != Region::Void)
                        })
                        .map(|unit| (unit.id, power.max(0))),
                );
            }
            Flow::Damage(hits)
        }
        Op::ChooseHand(filter) => choose_hand(state, run, filter),
        Op::SummonAtAlly => match (run.answer.take(), run.loc) {
            (Some(Action::ChooseCard { card: Some(card) }), Some(dest))
                if run.cards.contains(&card)
                    && state.players[usize::from(controller)].hand.contains(&card)
                    && crate::casting::minion::summon_allowed(state, controller, card, dest, &state.terrain_masks()) =>
            {
                Flow::Enter { card, dest }
            }
            _ => Flow::Done,
        },
        Op::ChooseSummonLocation(token) => {
            let locs = if state.next_id == 0 {
                Vec::new()
            } else {
                let allowed = effect_locations(state, controller, token, &state.terrain_masks());
                REGIONS
                    .into_iter()
                    .zip(allowed)
                    .flat_map(|(region, mask)| geometry::squares(mask).map(move |sq| Loc { sq, region }))
                    .collect()
            };
            ask_locs(run, locs, false)
        }
        Op::SummonTokens(token, count) => {
            let mut batch = crate::summon::EntryBatch::default();
            if let Some(Loc { sq, region }) = picked_loc(run) {
                super::targeted_magic::summon_tokens_at(state, &mut batch, token, controller, sq, region, count);
            }
            Flow::Tokens(batch)
        }
        Op::SubmergeHere => {
            let Op::ChooseHand(HandFilter::SubmersibleArtifact(water)) = ops[cursor - 1] else { return Flow::Done };
            if !can_submerge(state, run, water) {
                return Flow::Done;
            }
            let here = Loc { sq: run.ctx.sq, region: Region::Underwater };
            let (card, facing) = match run.answer.take() {
                Some(Action::ChooseCard { card: Some(card) }) => (card, None),
                Some(Action::ChooseDirection { direction }) => {
                    let [card] = run.cards[..] else { return Flow::Done };
                    (card, Some(crate::casting::artifact::facing_index(direction)))
                }
                _ => return Flow::Done,
            };
            if card.def().cast_type() == crate::cards::CardType::Minion && run.cards.contains(&card) {
                return Flow::Enter { card, dest: here };
            }
            if facing.is_none() && crate::casting::artifact::uses_facing(card) && run.cards.contains(&card) {
                // Its facing is part of the same choice, so this operation runs again with the answer.
                run.cards = vec![card];
                run.allow_done = false;
                run.stage -= 1;
                return Flow::Ask(Ask::Facing);
            }
            let seat = &mut state.players[usize::from(controller)];
            let Some(slot) = seat.hand.iter().position(|&held| held == card).filter(|_| run.cards.contains(&card))
            else {
                return Flow::Done;
            };
            seat.remove_hand_card(slot);
            let row = crate::state::Artifact {
                id: 0,
                card,
                owner: controller,
                controller,
                sq: here.sq,
                region: here.region,
                carried_by: None,
                facing: facing.unwrap_or(0),
                tapped: false,
            };
            match crate::ecs::lifecycle::SpawnPlan::prepare(state, crate::ecs::lifecycle::NewEntity::Artifact(row)) {
                Ok(plan) => crate::casting::artifact::enter::<TRACE, R>(state, plan, here, false, registry, trace),
                Err(_) => state.players[usize::from(controller)].banished.push(card),
            }
            Flow::Done
        }
        Op::EqualRarity => {
            let Some(Action::ChooseCard { card: Some(give) }) = run.answer.take() else { return Flow::Done };
            if !run.cards.contains(&give) {
                return Flow::Done;
            }
            run.loc = None;
            run.target = 0;
            let seat = &mut state.players[usize::from(controller)];
            if !seat.hand.contains(&give) {
                return Flow::Done;
            }
            // FAQ, Trade Encampment: both artifacts are revealed, to show that it's a fair trade.
            seat.reveal_hand_card(give);
            run.cards = artifacts(&seat.collection, Some(give.def().rarity));
            run.chosen.clear();
            run.chosen.push(give.0);
            run.allow_done = false;
            Flow::Ask(Ask::Card)
        }
        Op::Exchange => {
            let Some(Action::ChooseCard { card: Some(take) }) = run.answer.take() else { return Flow::Done };
            let Some(&give) = run.chosen.first() else { return Flow::Done };
            let give = CardId(give);
            let seat = &state.players[usize::from(controller)];
            let (Some(from_hand), Some(from_collection)) = (
                seat.hand.iter().position(|&held| held == give),
                seat.collection.iter().position(|&held| held == take),
            ) else {
                return Flow::Done;
            };
            let Some(fee) = state.pay_access(controller) else { return Flow::Done };
            let seat = &mut state.players[usize::from(controller)];
            // Choices identify definitions. Move the actual copies, preserving marks
            // and archive identity, and consume the known hand occurrence.
            let given = seat.remove_hand_card(from_hand);
            let taken = seat.remove_collection_card(from_collection, fee);
            seat.collection.push(given);
            seat.reveal_into_hand(taken);
            Flow::Done
        }
        Op::OfferAdjacent(order) => {
            let Some(&side) = order.get(usize::from(run.taken)) else { return Flow::Done };
            if !site_here(state, run) {
                return Flow::Done;
            }
            let player = match side {
                Side::Opponent => 1 - controller,
                Side::Controller => controller,
            };
            run.taken += 1;
            let wrap = state.terrain_masks().wrap;
            let open: Vec<u8> =
                geometry::squares(crate::grid::adjacent_mask(run.ctx.sq, wrap) & !crate::grid::bit(run.ctx.sq))
                    .filter(|&sq| open_for_site(state, sq))
                    .collect();
            let mut ask = Ask::Pair;
            let mut pairs: Vec<(u16, Loc)> = Vec::new();
            let hand = &state.players[usize::from(player)].hand;
            for (index, &card) in hand.iter().enumerate() {
                if card.def().card_type != crate::cards::CardType::Site
                    || hand[..index].contains(&card)
                    || !plain_site(card)
                {
                    continue;
                }
                if card.placement() == Some(crate::generated_rule_permissions::SitePlacement::OpenRift)
                    && road_rifts(state, run.ctx.sq, index).next().is_some()
                {
                    ask = Ask::PairWithRifts { hand_idx: index };
                }
                pairs.extend(open.iter()
                    .filter(|&&sq| crate::sites::play::preserves_void(state, card, sq))
                    .map(|&sq| (index as u16, Loc { sq, region: crate::grid::Region::Surface })));
            }
            if pairs.is_empty() && matches!(ask, Ask::Pair) {
                run.stage -= 1;
                return Flow::Again;
            }
            run.pairs = pairs;
            run.asker = player;
            run.allow_done = true;
            run.target = u16::from(player);
            Flow::Ask(ask)
        }
        Op::PlayAdjacent => {
            run.stage -= 2;
            let player = run.target as PlayerId;
            // The prompt accepted only the offered hand slot, square and direction.
            let (index, sq, shift) = match run.answer.take() {
                Some(Action::PullApart {
                    source: PullApartSource::Site { hand_idx: Some(index), copy_from: None },
                    sq,
                    direction,
                }) => {
                    let Some(shift) = crate::catalog::rift::RiftShift::plan(state, sq, direction) else {
                        return Flow::Again;
                    };
                    (index, sq, Some(shift))
                }
                Some(Action::ChooseGenesisTarget { id: Some(index), at: Some(at) }) => {
                    (usize::from(index), at.sq, None)
                }
                _ => return Flow::Again,
            };
            let Some(&card) = state.players[usize::from(player)].hand.get(index) else { return Flow::Again };
            if !site_here(state, run) || card.def().card_type != crate::cards::CardType::Site || !plain_site(card) {
                return Flow::Again;
            }
            if shift.is_some() {
                if card.placement() != Some(crate::generated_rule_permissions::SitePlacement::OpenRift) {
                    return Flow::Again;
                }
            } else if !open_for_site(state, sq)
                || crate::grid::adjacent_mask(run.ctx.sq, state.terrain_masks().wrap) & bit(sq) == 0
                || !crate::sites::play::preserves_void(state, card, sq)
            {
                return Flow::Again;
            }
            let seat = &mut state.players[usize::from(player)];
            let site = crate::state::Site::played(card, player, sq);
            crate::sites::play::take_site_from_hand(seat, index, &site);
            if let Some(shift) = shift {
                shift.apply::<TRACE>(state, player, trace);
            }
            crate::sites::play::install_site::<TRACE, R>(state, site, false, registry, trace);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
            Flow::Again
        }
    }
}
fn ally_ids(state: &GameState, run: &Run, keep: impl Fn(&Unit) -> bool) -> Vec<u16> {
    allies(state, run.ctx.controller).filter(|unit| keep(unit)).map(|unit| unit.id).collect()
}

/// Distance in own steps with Airborne from `from` to any of `goals`.
fn flight_distance(state: &GameState, unit: &Unit, from: Loc, goals: &[Loc]) -> Option<u32> {
    let terrain = state.terrain_masks();
    let mut flier = *unit;
    flier.temp_keywords.0 |= Keywords::AIRBORNE;
    let mut seen: Vec<Loc> = vec![from];
    let mut frontier = vec![from];
    let mut distance = 0;
    while !frontier.is_empty() {
        if frontier.iter().any(|loc| goals.contains(loc)) {
            return Some(distance);
        }
        let mut next = Vec::new();
        for loc in frontier {
            for step in steps_from(state, &placed(&flier, loc), terrain) {
                if !seen.contains(&step) {
                    seen.push(step);
                    next.push(step);
                }
            }
        }
        frontier = next;
        distance += 1;
    }
    None
}

fn picked_pair(run: &mut Run) -> Option<(u16, Loc)> {
    match run.answer.take() {
        Some(Action::ChooseGenesisTarget { id: Some(id), at: Some(at) }) => Some((id, at)),
        _ => None,
    }
}

/// Freeze the participants once. An animated aura moves as its unit, and
/// equipment and riders follow the carrier through the relocation system.
fn push_items(state: &GameState, loc: Loc, audience: Audience, controller: PlayerId) -> impl Iterator<Item = u16> + '_ {
    let units = state
        .units
        .iter()
        .filter(move |u| {
            audience.includes(controller, u.controller)
                && u.is_alive()
                && u.carried_by.is_none()
                && geometry::occupies(state, u, loc)
        })
        .map(|u| u.id);
    let artifacts = state
        .artifacts
        .iter()
        .filter(move |a| {
            audience.includes(controller, a.controller)
                && a.carried_by.is_none()
                && (a.sq, a.region) == (loc.sq, loc.region)
        })
        .map(|a| a.id);
    let auras = state
        .auras
        .iter()
        .filter(move |a| {
            audience.includes(controller, a.controller)
                && a.animation.is_none()
                && matches!(loc.region, Region::Surface | Region::Void)
                && a.sq_mask & bit(loc.sq) != 0
        })
        .map(|a| a.id);
    units.chain(artifacts).chain(auras)
}

/// The squares a chess knight reaches from `sq`.
fn leaper_squares(sq: u8, wrap: bool, offset: [u8; 2]) -> Vec<u8> {
    let (x, y) = xy_of(sq);
    let mut out = Vec::new();
    let [a, b] = offset.map(|v| v as isize);
    for (dx, dy) in [(a, b), (b, a), (-a, b), (-b, a), (a, -b), (b, -a), (-a, -b), (-b, -a)] {
        let (nx, ny) = (x as isize + dx, y as isize + dy);
        let (w, h) = (GRID_W as isize, GRID_H as isize);
        let square = if wrap {
            Some(sq_of(nx.rem_euclid(w) as usize, ny.rem_euclid(h) as usize))
        } else if (0..w).contains(&nx) && (0..h).contains(&ny) {
            Some(sq_of(nx as usize, ny as usize))
        } else {
            None
        };
        if let Some(square) = square
            && !out.contains(&square)
        {
            out.push(square);
        }
    }
    out
}

/// Allies at `src` that can be teleported. A carried ally goes with its carrier.
fn teleport_movers(state: &GameState, controller: PlayerId, src: Loc) -> Vec<Unit> {
    allies(state, controller)
        .filter(|unit| unit.carried_by.is_none() && geometry::occupies(state, unit, src))
        .copied()
        .collect()
}

fn teleport_dests(state: &GameState, controller: PlayerId, offset: [u8; 2], src: Loc) -> Vec<Loc> {
    let terrain = state.terrain_masks();
    let movers = teleport_movers(state, controller, src);
    let mut out = Vec::new();
    for sq in leaper_squares(src.sq, terrain.wrap, offset) {
        for region in REGIONS {
            let dest = Loc { sq, region };
            if movers.iter().any(|unit| geometry::teleport_anchor(state, unit, src, dest, terrain).is_some()) {
                out.push(dest);
            }
        }
    }
    out
}

/// Grasping Ground FAQ. Its caster targets the card above any underground
/// portion of the ally. Two overlapping portions still identify one target.
pub(crate) fn drag_targets(state: &GameState, ctx: &EffectCtx, actor: u16) -> SmallVec<[u16; 8]> {
    let mut found = SmallVec::new();
    let Some(ally) = state.live_unit(actor).filter(|u| crate::catalog::magic::ally_can_act(ctx.controller, u)) else {
        return found;
    };
    let origin = Loc { sq: ctx.sq, region: ctx.region };
    let land = state.terrain_masks().land;
    let above = geometry::locations(state, &ally)
        .filter(|at| at.region == Region::Underground && land & bit(at.sq) != 0)
        .filter(|at| geometry::locations_share_region(state, origin, Loc { sq: at.sq, region: Region::Surface }))
        .fold(0, |mask, at| mask | bit(at.sq));
    if above == 0 { return found; }
    let caster = ctx.source_unit.unwrap_or(0);
    for unit in &state.units {
        if !unit.is_avatar && unit.is_alive()
            && geometry::locations(state, unit).any(|at| at.region == Region::Surface && above & bit(at.sq) != 0)
            && crate::catalog::magic::can_target_unit_from(state, caster, ctx.controller, ctx.source_card, unit)
        {
            found.push(unit.id);
        }
    }
    for item in &state.artifacts {
        if item.region == Region::Surface && above & bit(item.sq) != 0
            && item.carried_by.and_then(|id| state.live_unit(id))
                .is_none_or(|bearer| state.sees_past_stealth(caster, ctx.controller, &bearer))
        {
            found.push(item.id);
        }
    }
    found
}

/// The four squares of the two-by-two area whose south-west corner is `anchor`.
fn square_area(anchor: u8, wrap: bool) -> Option<[u8; 4]> {
    use crate::grid::CardinalDirection::{East, North};
    let east = East.adjacent(anchor, wrap)?;
    let north = North.adjacent(anchor, wrap)?;
    Some([anchor, east, north, North.adjacent(east, wrap)?])
}

// --- Site Genesis ---

/// Genesis of the sites in this module. Returns whether the card is handled here.
pub(crate) fn site_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let card = ctx.source_card;
    if card.def().card_type != crate::cards::CardType::Site {
        return false;
    }
    let Some(kind) = card.sequence() else { return false };
    if TRACE {
        trace.push(TraceHit { card, controller: ctx.controller, hook_kind: HookKind::Genesis });
    }
    let Some(site) = state.sites[usize::from(ctx.sq)].filter(|s| !s.is_rubble && s.card == card) else {
        return false;
    };
    let mut run = new_run(*ctx, kind, None);
    run.site = true;
    run.site_entry = site.entered_at;
    state.spell_sequences.run = Some(run);
    true
}

fn site_here(state: &GameState, run: &Run) -> bool {
    state.sites[usize::from(run.ctx.sq)].is_some_and(|site| site.card == run.ctx.source_card && !site.is_rubble)
}

/// Sites that can go onto an open square like any other. Most placement rules only add squares, such
/// as Rift Valley's and Cornerstone's. Mirror Realm has to choose a site to copy.
fn plain_site(card: CardId) -> bool {
    card.placement() != Some(crate::generated_rule_permissions::SitePlacement::CopyNearby)
}

#[cfg(test)]
mod tests;
