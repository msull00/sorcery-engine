//! Validated cast instructions and their settlement continuations.

use crate::cards::CardId;
use crate::damage::prevention::{Impact, advance_prevention, choose_prevention, prevention_choices};
use crate::resolution::death::Continuation;
use crate::ecs::driver::Decision;
use crate::ecs::frame::FrameId;
use crate::ecs::world::UnitId;
use crate::effects::{
    AreaHits, EffectCtx, HookKind, NativeCast, OpTarget, ScriptRegistry, TraceHit, collect_targets, gain_avatar_life,
    native_damage_hits, prepare_damage_totals,
};
use crate::engine::{Action, PromptReply, check_state_based_with};
use crate::generated_effects::cast_program;
use crate::grid::Loc;
use crate::search::{self, Selection};
use crate::stackvec::StackVec;
use crate::state::{GameState, Phase, PlayerId, UNIT_CAPACITY};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Operation {
    DamageChosen(i16),
    DamageGroup { amount: i16, target: OpTarget },
    ShrinkChosen,
    ControlChosen,
    TransformChosen(CardId),
    HealController(i16),
    DispelAtChosenLocation,
    Native(NativeCast),
    FinishOrdinarySearch,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Window {
    AfterInstruction,
    AfterGroup,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Instruction {
    DecideOrdinarySearch,
    Apply { op: Operation, window: Window },
    Return,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CastProgram {
    #[cfg_attr(not(feature = "ecs-replay"), allow(dead_code))]
    id: u32,
    #[cfg_attr(feature = "ecs-replay", serde(skip))]
    instructions: &'static [Instruction],
}

impl CastProgram {
    pub(crate) const fn new(id: u32, instructions: &'static [Instruction]) -> Self {
        assert!(
            instructions.len() <= u32::MAX as usize,
            "program counter width"
        );
        assert!(
            instructions.len() > 1,
            "cast program must apply an effect and return"
        );
        let mut pc = 0;
        while pc < instructions.len() {
            match instructions[pc] {
                Instruction::DecideOrdinarySearch => {
                    assert!(
                        pc + 1 < instructions.len()
                            && matches!(
                                instructions[pc + 1],
                                Instruction::Apply {
                                    op: Operation::FinishOrdinarySearch,
                                    ..
                                }
                            ),
                        "search decision needs a commit instruction"
                    );
                }
                Instruction::Apply { op, window } => {
                    assert!(pc + 1 < instructions.len(), "cast program must return");
                    match (op, window) {
                        (
                            Operation::ControlChosen
                            | Operation::ShrinkChosen
                            | Operation::TransformChosen(_),
                            Window::AfterInstruction,
                        ) => {}
                        (Operation::DamageChosen(amount), Window::AfterInstruction)
                        | (Operation::DamageGroup { amount, .. }, Window::AfterGroup) => {
                            assert!(amount > 0, "damage must be positive");
                        }
                        (Operation::HealController(amount), Window::AfterInstruction) => {
                            assert!(amount > 0, "healing must be positive");
                        }
                        (
                            Operation::DispelAtChosenLocation | Operation::Native(_),
                            Window::AfterGroup,
                        ) => {}
                        (Operation::FinishOrdinarySearch, Window::AfterInstruction) => {
                            assert!(
                                pc > 0
                                    && matches!(
                                        instructions[pc - 1],
                                        Instruction::DecideOrdinarySearch
                                    ),
                                "search commit requires a choice"
                            );
                        }
                        _ => panic!("operation and settlement window must agree"),
                    }
                }
                Instruction::Return => {
                    assert!(
                        pc + 1 == instructions.len(),
                        "early return hides instructions"
                    );
                }
            }
            pc += 1;
        }
        Self { id, instructions }
    }

    #[cfg(feature = "ecs-replay")]
    fn handler(self) -> &'static str {
        match self.instructions.first() {
            Some(Instruction::DecideOrdinarySearch) => "OrdinarySearch",
            Some(Instruction::Apply {
                op: Operation::HealController(_),
                ..
            }) => "HealController",
            Some(Instruction::Apply {
                op: Operation::DispelAtChosenLocation,
                ..
            }) => "DispelAtChosenLocation",
            Some(Instruction::Apply {
                op: Operation::ControlChosen,
                ..
            }) => "ControlChosen",
            Some(Instruction::Apply {
                op: Operation::ShrinkChosen,
                ..
            }) => "ShrinkChosen",
            Some(Instruction::Apply {
                op: Operation::TransformChosen(_),
                ..
            }) => "TransformChosen",
            Some(Instruction::Apply {
                op: Operation::DamageGroup { .. },
                ..
            }) => "GroupDamage",
            _ => "ChosenUnitDamage",
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ProgramFrame {
    id: FrameId,
    program: CastProgram,
    pc: u32,
    source: EffectCtx,
    chosen_unit: Option<UnitId>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    final_owner: Option<PlayerId>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    original: Option<CardId>,
}

/// Advance one instruction at a time. A suspended child owns its continuation,
/// so only a cursor still held here receives terminal cleanup. Hooks settle in
/// their parent window. Cast instructions carry their own settlement windows.
fn drive<C>(
    state: &mut GameState,
    mut cursor: C,
    mut step: impl FnMut(&mut GameState, C) -> Option<C>,
    terminal: impl FnOnce(&mut GameState, C),
) {
    while state.phase != Phase::Over {
        let Some(next) = step(state, cursor) else { return };
        cursor = next;
    }
    terminal(state, cursor);
}

/// Enter a hook once. A suspension resumes the remaining instructions below,
/// without crediting the source or emitting the same trace a second time.
pub fn execute_hook<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    ops: &[crate::effects::EffectOp],
    kind: HookKind,
    trace: &mut Vec<TraceHit>,
) {
    dispatch_hook::<TRACE>(state, ctx, kind, None, ops, trace);
}

pub(crate) fn dispatch_hook<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    kind: HookKind,
    native: Option<crate::effects::HookFn>,
    ops: &[crate::effects::EffectOp],
    trace: &mut Vec<TraceHit>,
) {
    if native.is_none() && (ops.is_empty() || state.phase == Phase::Over) {
        return;
    }
    if TRACE {
        trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: kind });
    }
    if (native.is_none() && ctx.source_card.def().card_type != crate::cards::CardType::Magic)
        || (native.is_some() && kind == HookKind::Genesis)
    {
        state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    }
    if let Some(hook) = native {
        hook(state, ctx);
    } else {
        resume_hook::<TRACE>(state, ctx, ops, None, trace);
    }
}

pub(crate) fn resume_hook<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    ops: &[crate::effects::EffectOp],
    mut selected: Option<u16>,
    trace: &mut Vec<TraceHit>,
) {
    drive(state, ops, |state, remaining| {
        let (_, tail) = remaining.split_first()?;
        crate::effects::apply_hook_instruction::<TRACE>(
            state, ctx, remaining, selected.take(), trace,
        ).then_some(tail)
    }, |_, _| {});
}

impl ProgramFrame {
    fn start(state: &mut GameState, program: CastProgram, source: EffectCtx) -> Self {
        let id = state
            .frame_ids
            .allocate_frame().expect("available program frame ID");
        Self {
            id,
            program,
            pc: 0,
            source,
            chosen_unit: chosen_unit(&source),
            final_owner: None,
            original: None,
        }
    }

    #[cfg(feature = "ecs-replay")]
    pub(crate) fn is_returning(&self) -> bool {
        self.final_owner.is_none()
            && matches!(
                self.program.instructions[self.pc as usize],
                Instruction::Return
            )
    }

    fn hold_payment(&mut self, physical: Option<(CardId, PlayerId)>) {
        if let Some((card, owner)) = physical {
            self.final_owner = Some(owner);
            self.original = (card != self.source.source_card).then_some(card);
        }
    }

    pub(crate) fn finish(&self, state: &mut GameState) {
        if let Some(owner) = self.final_owner {
            state.put_in_cemetery(owner, self.original.unwrap_or(self.source.source_card));
        }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        self.run::<TRACE, R>(state, None, registry, trace);
    }

    fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        mut selection: Option<Selection>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        assert!(
            !state.settling_deaths,
            "program can only resume after settling its child"
        );
        drive(state, self, |state, frame| {
            frame.step::<TRACE, R>(state, &mut selection, registry, trace)
        }, |state, frame| frame.finish(state));
    }

    fn step<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        selection: &mut Option<Selection>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> Option<Self> {
        let instruction = self.program.instructions[self.pc as usize];
        self.pc += 1;
        let (op, window) = match instruction {
            Instruction::Return => {
                self.finish(state);
                return None;
            }
            Instruction::DecideOrdinarySearch => {
                let player = self.source.controller;
                let mut choices = search::ordinary_choices(state, player);
                // With no eligible cards, fail to find without asking.
                if let Some(first @ Some(_)) = choices.next() {
                    let choices = std::iter::once(first).chain(choices).collect();
                    let decision = state.frame_ids
                        .ask(self.id, player.try_into().expect("valid chooser"), choices)
                        .expect("available search decision");
                    state.pending_search = Some(Box::new(SearchDecision {
                        frame: SearchFrame::Program(self),
                        decision,
                    }));
                    return None;
                }
                return Some(self);
            }
            Instruction::Apply { op, window } => (op, window),
        };
        state.kill_credit.record(
            crate::ecs::credit::Cause::Magic,
            self.source.source_unit,
            None,
        );
        let damage = match op {
            Operation::DamageChosen(amount) => {
                let mut hits = DamageHits::new();
                if let Some(id) = self.chosen_damage_target(state) {
                    if crate::damage::redirect::has_replacements(state) {
                        use crate::damage::redirect::{After, Redirect};
                        Redirect::start::<TRACE, R>(
                            state, [(id, amount)], After::Program(self), registry, trace,
                        );
                        return None;
                    }
                    if let Some(hit) = prepare_spell_hit(state, &self.source, id, amount) {
                        hits.push(Some(hit));
                    }
                }
                Some(hits)
            }
            Operation::Native(_) | Operation::DamageGroup { .. } => {
                let mut incoming = match op {
                    Operation::Native(native) => native_damage_hits(state, &self.source, native),
                    Operation::DamageGroup { amount, target } => {
                        let mut hits = AreaHits::new();
                        for id in collect_targets(state, &self.source, target) {
                            hits.push((id, amount));
                        }
                        hits
                    }
                    _ => unreachable!(),
                };
                incoming.as_mut_slice().sort_by_key(|&(id, _)| id);
                if crate::damage::redirect::has_replacements(state) {
                    use crate::damage::redirect::{After, Redirect};
                    Redirect::start::<TRACE, R>(
                        state, incoming.iter().copied(), After::Program(self), registry, trace,
                    );
                    return None;
                }
                let unit_source = self.source.damage_unit_source(state);
                let totals = prepare_damage_totals(
                    state,
                    Some(self.source.source_card),
                    unit_source,
                    incoming.iter().map(|&(id, amount)| crate::damage::redirect::Hit::direct(id, amount)),
                );
                let mut hits = DamageHits::new();
                for (unit, amount) in state.units.iter().zip(totals) {
                    if let Some(hit) = Impact::new(state, unit.id, amount) {
                        hits.push(Some(hit));
                    }
                }
                Some(hits)
            }
            _ => {
                apply_operation::<TRACE>(
                    state,
                    &self.source,
                    self.chosen_unit,
                    op,
                    selection,
                    trace,
                );
                None
            }
        };
        if let Some(mut hits) = damage {
            if let Some(player) = advance_prevention(state, &mut hits) {
                state.program_damage =
                    Some(Box::new(DamageDecision::open(state, player, self, hits)));
                return None;
            }
            apply_damage(state, self.source.source_card, &hits);
        }
        if let Some(transform) = &mut state.transform_location {
            transform.program = Some(Box::new(self));
            return None;
        }
        match window {
            Window::AfterInstruction | Window::AfterGroup => {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        self.after_instruction(state)
    }

    fn chosen_damage_target(&self, state: &mut GameState) -> Option<u16> {
        let id = self.chosen_unit?.into();
        let index = state.unit_index(id)?;
        if state.unit_protected_from_magic(&state.units[index]) {
            return None;
        }
        if state.units[index].controller != self.source.controller
            && crate::effects::consume_ward(&mut state.units[index])
        {
            return None;
        }
        Some(id)
    }

    pub(crate) fn damage_source(&self) -> CardId {
        self.source.source_card
    }

    pub(crate) fn damage_unit_source(&self, state: &GameState) -> Option<crate::damage::prevention::UnitSource> {
        self.source.damage_unit_source(state)
    }

    pub(crate) fn after_redirect<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, incoming: &[crate::damage::redirect::Hit],
        registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let mut totals = [crate::damage::prevention::DamageAmount::default(); UNIT_CAPACITY];
        let unit_source = self.source.damage_unit_source(state);
        let mut group = crate::damage::prevention::DamageGroup::default();
        for hit in incoming {
            if let Some(index) = state.unit_index(hit.recipient) {
                let mut amount = crate::damage::prevention::prepare_effect_in_group(
                    state, index, Some(self.source.source_card), hit.amount, unit_source, &mut group,
                );
                amount.draw_on_death = hit.draw_on_death && amount.reduced > 0;
                totals[index].add(amount);
            }
        }
        group.finish(state);
        let mut hits = DamageHits::new();
        for (unit, amount) in state.units.iter().zip(totals) {
            if let Some(hit) = Impact::new(state, unit.id, amount) {
                hits.push(Some(hit));
            }
        }
        finish_damage::<TRACE, R>(state, self, hits, registry, trace);
    }

    fn after_instruction(self, state: &mut GameState) -> Option<Self> {
        if state.death_flow.is_none() {
            return Some(self);
        }
        crate::resolution::death::suspend_caller(state, self.id, Continuation::Program(Box::new(self)));
        None
    }

    pub(crate) fn after_transform<const TRACE: bool, R: ScriptRegistry>(
        self: Box<Self>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_caller(state, self.id, Continuation::Program(self));
            return;
        }
        self.resume::<TRACE, R>(state, registry, trace);
    }
}

type DamageHits = StackVec<Option<Impact>, UNIT_CAPACITY>;

fn prepare_spell_hit(
    state: &mut GameState,
    source: &EffectCtx,
    id: u16,
    amount: i16,
) -> Option<Impact> {
    let index = state.unit_index(id)?;
    let unit_source = source.damage_unit_source(state);
    let amount = crate::damage::prevention::prepare_effect_contribution(
        state, index, Some(source.source_card), amount, unit_source,
    );
    Impact::new(state, id, amount)
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct DamageDecision {
    frame: ProgramFrame,
    hit: DamageHits,
    decision: Decision<Action>,
}

impl DamageDecision {
    fn open(state: &mut GameState, player: PlayerId, frame: ProgramFrame, hit: DamageHits) -> Self {
        let choices = prevention_choices(&hit, player)
            .flat_map(|choice| {
                choice
                    .effects(state)
                    .map(move |effect| Action::ChooseDamagePrevention {
                        unit_id: choice.unit_id,
                        effect,
                    })
            })
            .collect();
        let decision = state.frame_ids
            .ask(frame.id, player.try_into().expect("valid chooser"), choices)
            .expect("available damage prevention decision");
        Self {
            frame,
            hit,
            decision,
        }
    }

    pub(crate) fn player(&self) -> PlayerId {
        self.decision.player().into()
    }

    pub(crate) fn card(&self) -> CardId {
        self.frame.source.source_card
    }

    fn still_eligible(&self, state: &GameState, action: Action) -> bool {
        let Action::ChooseDamagePrevention { unit_id, effect } = action else { return false };
        prevention_choices(&self.hit, self.player()).any(|choice| {
            choice.unit_id == unit_id && choice.effects(state).any(|candidate| candidate == effect)
        })
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if let Ok(player) = player.try_into() {
            out.extend(self.decision.offers(player).iter().copied().filter(|&a| self.still_eligible(state, a)));
        }
    }

    pub(crate) fn cancel(self, state: &mut GameState) {
        self.frame.finish(state);
    }
}

pub(crate) fn respond_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Action::ChooseDamagePrevention { unit_id, effect } = action else {
        return Err("choose a damage prevention effect");
    };
    let pending = state.program_damage.as_ref().expect("pending damage");
    let seat = player
        .try_into()
        .map_err(|_| "illegal spell damage prevention")?;
    pending
        .decision
        .validate(pending.decision.id(), seat, &action)
        .map_err(|_| "illegal spell damage prevention")?;
    if !pending.still_eligible(state, action) {
        return Err("illegal spell damage prevention");
    }
    let mut pending = state.program_damage.take().unwrap();
    choose_prevention(state, &mut pending.hit, unit_id, effect);
    finish_damage::<TRACE, R>(state, pending.frame, pending.hit, registry, trace);
    Ok(())
}

fn finish_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, frame: ProgramFrame, mut hits: DamageHits,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    if let Some(player) = advance_prevention(state, &mut hits) {
        state.program_damage = Some(Box::new(DamageDecision::open(state, player, frame, hits)));
        return;
    }
    apply_damage(state, frame.source.source_card, &hits);
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if let Some(frame) = frame.after_instruction(state) {
        frame.resume::<TRACE, R>(state, registry, trace);
    }
}

fn apply_damage(state: &mut GameState, source: CardId, hits: &[Option<Impact>]) {
    let lethal = source.def().keywords.has(crate::cards::Keywords::LETHAL);
    let mut death_blows = 0;
    for hit in hits.iter().flatten().filter(|hit| hit.amount > 0) {
        if let Some(index) = state.unit_index(hit.unit_id) {
            if hit.draw_on_death {
                state.kill_credit.record_redirect_death_draw(hit.unit_id);
            }
            death_blows |= crate::effects::apply_resolved_damage(state, index, hit.amount, lethal);
        }
    }
    crate::effects::finish_death_blows(state, death_blows);
}

/// Damage programs own the spell through prevention, settlement, and return.
pub(crate) fn execute_damage_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    physical: Option<(CardId, PlayerId)>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let program = if let Some(native) = registry.native_cast(ctx.source_card) {
        const AREA: [Instruction; 2] = native_group(NativeCast::AreaDamage);
        if native != NativeCast::AreaDamage {
            return false;
        }
        #[cfg(feature = "ecs-replay")]
        if state.phase != Phase::Over {
            super::snapshot::cast_route(ctx.source_card, "Native", "AreaDamage");
        }
        CastProgram::new(u32::from(ctx.source_card.0), &AREA)
    } else {
        if registry.on_cast(ctx.source_card).is_some() {
            return false;
        }
        let Some(program) = cast_program(ctx.source_card).filter(|program| {
            matches!(
                program.instructions.first(),
                Some(Instruction::Apply {
                    op: Operation::DamageChosen(_) | Operation::DamageGroup { .. },
                    ..
                })
            )
        }) else {
            return false;
        };
        #[cfg(feature = "ecs-replay")]
        if state.phase != Phase::Over {
            super::snapshot::cast_route(ctx.source_card, "Program", program.handler());
        }
        program
    };
    cast_trace::<TRACE>(&ctx, trace);
    let mut frame = ProgramFrame::start(state, program, ctx);
    frame.hold_payment(physical);
    frame.resume::<TRACE, R>(state, registry, trace);
    true
}

pub(crate) fn resolve_declared_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    physical: Option<(CardId, PlayerId)>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    const MOST_IMPACTS: usize = 64;
    // Each impact settles its deaths before the next one looks for targets.
    static IMPACTS: [Instruction; MOST_IMPACTS + 1] = {
        let [impact, end] = native_group(NativeCast::DeclaredDamage);
        let mut impacts = [impact; MOST_IMPACTS + 1];
        impacts[MOST_IMPACTS] = end;
        impacts
    };
    let count = (1 + crate::catalog::targeted_magic::damage_repeats(state, &ctx)).min(MOST_IMPACTS);
    let program = CastProgram::new(u32::from(ctx.source_card.0), &IMPACTS[MOST_IMPACTS - count..]);
    let mut frame = ProgramFrame::start(state, program, ctx);
    frame.hold_payment(physical);
    frame.resume::<TRACE, R>(state, registry, trace);
}

#[derive(Clone, Debug)]
enum SearchFrame {
    Program(ProgramFrame),
    Filtered(search::Filtered),
}

#[derive(Clone, Debug)]
pub(crate) struct SearchDecision {
    frame: SearchFrame,
    decision: Decision<Option<CardId>>,
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for SearchDecision {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct ProgramSearch<'a> {
            frame: &'a ProgramFrame,
            decision: &'a Decision<Option<CardId>>,
        }

        let SearchFrame::Program(frame) = &self.frame else {
            let SearchFrame::Filtered(filtered) = &self.frame else {
                unreachable!()
            };
            use serde::ser::SerializeStruct;
            let mut prompt = serializer.serialize_struct("SearchPrompt", 3)?;
            prompt.serialize_field("player", &self.chooser())?;
            prompt.serialize_field("filtered_search", filtered)?;
            prompt.serialize_field("decision", &self.decision)?;
            return prompt.end();
        };
        use serde::ser::SerializeStruct;
        let mut prompt = serializer.serialize_struct("SearchPrompt", 2)?;
        prompt.serialize_field("player", &self.chooser())?;
        prompt.serialize_field(
            "program_search",
            &ProgramSearch {
                frame,
                decision: &self.decision,
            },
        )?;
        prompt.end()
    }
}

impl SearchDecision {
    pub(crate) fn filtered(
        state: &mut GameState,
        search: search::Filtered,
        choices: Vec<Option<CardId>>,
    ) -> Self {
        let ids = &mut state.frame_ids;
        let owner = ids.allocate_frame().expect("available search frame");
        let decision = ids
            .ask(
                owner,
                search.player.try_into().expect("valid search player"),
                choices,
            )
            .expect("available search decision");
        Self {
            frame: SearchFrame::Filtered(search),
            decision,
        }
    }

    pub(crate) fn search(&mut self) -> Option<&mut search::Filtered> {
        match &mut self.frame {
            SearchFrame::Filtered(search) => Some(search),
            _ => None,
        }
    }

    pub(crate) fn filter(&self) -> search::Filter {
        match &self.frame {
            SearchFrame::Filtered(search) => search.filter,
            SearchFrame::Program(_) => search::Filter::Ordinary,
        }
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.decision.player().into()
    }

    pub(crate) fn choices(&self, player: PlayerId) -> &[Option<CardId>] {
        player
            .try_into()
            .map_or(&[], |player| self.decision.offers(player))
    }

    pub(crate) fn validate(
        &self,
        player: PlayerId,
        choice: Option<CardId>,
    ) -> Result<(), &'static str> {
        let player = player
            .try_into()
            .map_err(|_| "waiting for the searching player")?;
        self.decision
            .validate(self.decision.id(), player, &choice)
            .map_err(|_| "card not in spellbook")
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        selection: Option<Selection>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self.frame {
            SearchFrame::Program(frame) => frame.run::<TRACE, R>(state, selection, registry, trace),
            SearchFrame::Filtered(search) => {
                search.finish::<TRACE, R>(state, selection, registry, trace)
            }
        }
    }
}

/// When an effect is handled, report whether this path also owns settlement.
pub(crate) fn execute_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    has_hook: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Option<bool> {
    let program = cast_program(ctx.source_card)?;
    // Searches own a suspended decision even when a custom registry supplies a hook.
    if has_hook && !matches!(program.instructions.first(), Some(Instruction::DecideOrdinarySearch)) {
        return None;
    }
    #[cfg(feature = "ecs-replay")]
    if state.phase != Phase::Over {
        super::snapshot::cast_route(ctx.source_card, "Program", program.handler());
    }
    if state.phase != Phase::Over {
        cast_trace::<TRACE>(&ctx, trace);
        ProgramFrame::start(state, program, ctx).resume::<TRACE, R>(state, registry, trace);
    } else {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    Some(true)
}

fn chosen_unit(ctx: &EffectCtx) -> Option<UnitId> {
    ctx.target_unit.and_then(|id| UnitId::try_from(id).ok())
}

fn apply_operation<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    unit: Option<UnitId>,
    op: Operation,
    selection: &mut Option<Selection>,
    trace: &mut Vec<TraceHit>,
) {
    match op {
        Operation::TransformChosen(form) => {
            if let Some(id) = unit.map(u16::from)
                && let Some(index) = state.unit_index(id)
            {
                if state.units[index].controller != ctx.controller
                    && crate::effects::consume_ward(&mut state.units[index])
                {
                    return;
                }
                crate::ecs::identity::transform_minion(state, ctx.controller, id, form);
            }
        }
        Operation::ControlChosen | Operation::ShrinkChosen => {
            if let Some(index) = unit.and_then(|id| state.unit_index(id.into())) {
                if state.units[index].controller != ctx.controller
                    && crate::effects::consume_ward(&mut state.units[index])
                {
                    return;
                }
                if state.unit_cannot_be_modified(&state.units[index]) {
                    return;
                }
                if matches!(op, Operation::ControlChosen) {
                    // Successive unconditional grants on this target supersede each other.
                    let began = state.control_timestamp();
                    state.units[index].mesmerism = Some((ctx.controller, began));
                } else {
                    state.units[index].add_shrink_until(1 << ctx.controller);
                }
            }
        }
        Operation::DamageChosen(_) | Operation::DamageGroup { .. } | Operation::Native(_) => {
            unreachable!("damage belongs to the program reducer")
        }
        Operation::HealController(amount) => {
            if !ctx.avatar_is_protected(state, ctx.controller) {
                gain_avatar_life(state, ctx.controller, amount);
            }
        }
        Operation::DispelAtChosenLocation => {
            if let Some(sq) = ctx.target_sq {
                crate::ecs::lifecycle::dispel_at(
                    state,
                    Loc {
                        sq,
                        region: ctx.region,
                    },
                )
                .expect("Dispel must have capacity for its cemetery transfers");
            }
        }
        Operation::FinishOrdinarySearch => {
            search::commit_source::<TRACE>(
                state, ctx.controller, ctx.source_card, selection.take(), trace,
            );
        }
    }
}

const fn native_group(native: NativeCast) -> [Instruction; 2] {
    [
        Instruction::Apply {
            op: Operation::Native(native),
            window: Window::AfterGroup,
        },
        Instruction::Return,
    ]
}

fn cast_trace<const TRACE: bool>(ctx: &EffectCtx, trace: &mut Vec<TraceHit>) {
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::Cast,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{CardId, card_by_name};
    use crate::effects::{HookFn, NoopRegistry, summon_token_at};
    use crate::engine::{
        Action, DeckSpec, apply_action_with, create_game_in_format,
    };
    use crate::grid::Region;
    use crate::state::{GameFormat, Site};

    #[cfg(feature = "ecs-replay")]
    #[test]
    fn cast_handlers_match_the_standalone_index() {
        use std::collections::BTreeMap;

        let mut expected = BTreeMap::new();
        for line in include_str!("../../spec/clauses.tsv").lines().skip(1) {
            // Only the first seven fields of typed cast entries are needed here.
            let mut fields = line.split('\t');
            let [name, hook, _, route, file, _, handler] =
                std::array::from_fn(|_| fields.next().expect("missing clause field"));
            if (hook, route, file) != ("Cast", "Program", "src/ecs/program.rs") {
                continue;
            }
            if let Some(previous) = expected.insert(name, handler) {
                assert_eq!(previous, handler, "conflicting cast handlers for {name}");
            }
        }
        for (index, card) in crate::generated_cards::CARDS.iter().enumerate() {
            let id = CardId(index.try_into().unwrap());
            let program = cast_program(id);
            if let Some(program) = program {
                assert_eq!(program.id, u32::from(id.0), "wrong program id for {}", card.name);
            }
            assert_eq!(
                program.map(CastProgram::handler), expected.remove(card.name),
                "cast handler for {}", card.name,
            );
        }
        assert!(expected.is_empty(), "unknown cast cards: {expected:?}");
    }

    fn realm() -> GameState {
        let deck = || DeckSpec {
            collection: Vec::new(),
            avatar: card_by_name("Avatar of Fire").unwrap(),
            spellbook: Vec::new(),
            atlas: Vec::new(),
        };
        let mut state = create_game_in_format(
            [deck(), deck()],
            1,
            0,
            GameFormat::Constructed,
        );
        state.phase = Phase::Main;
        state.turn = 3;
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq as u8));
        }
        state
    }

    #[test]
    fn summon_instruction_uses_the_requested_token_count_and_square() {
        use crate::cards::named;
        use crate::effects::{EffectOp, OpLoc, apply_hook_instruction};

        let mut state = realm();
        let ctx = EffectCtx {
            source_card: card_by_name("Four Fat Frogs").unwrap(),
            source_unit: None,
            controller: 0,
            sq: 1,
            region: Region::Surface,
            target_unit: None,
            target_sq: Some(6),
        };
        let op = EffectOp::SummonToken { token: named::Frog, count: 4, at: OpLoc::ChosenSq };
        apply_hook_instruction::<false>(&mut state, &ctx, &[op], None, &mut Vec::new());
        let mut frogs = state.units.iter().filter(|u| u.card == named::Frog);
        assert_eq!(frogs.clone().count(), 4);
        assert!(frogs.all(|u| u.sq == 6 && u.controller == 0 && u.card.def().is_token));
    }

    #[test]
    fn missing_bound_unit_skips_damage_without_retargeting() {
        let mut state = realm();
        let victim = *state.avatar_of(1).unwrap();
        let ctx = EffectCtx {
            source_card: card_by_name("Arc Lightning").unwrap(),
            source_unit: Some(state.players[0].avatar_unit_id),
            controller: 0,
            sq: victim.sq,
            region: victim.region,
            target_unit: Some(u16::MAX),
            target_sq: Some(victim.sq),
        };
        let program = cast_program(ctx.source_card).unwrap();
        ProgramFrame::start(&mut state, program, ctx).resume::<false, _>(
            &mut state,
            &NoopRegistry,
            &mut Vec::new(),
        );
        let after = state.avatar_of(1).unwrap();
        assert_eq!(after.life, victim.life);
        assert_eq!(after.damage, victim.damage);
        assert!(state.death_flow.is_none());
    }

    #[test]
    fn suspended_program_resumes_the_next_instruction_once_in_each_clone() {
        struct Deathrites;
        impl ScriptRegistry for Deathrites {
            fn deathrite(&self, _card: CardId) -> Option<HookFn> {
                fn trigger(state: &mut GameState, _ctx: &EffectCtx) {
                    let avatar = state.avatar_of(0).unwrap();
                    if avatar.deaths_door {
                        crate::effects::deal_damage_to_unit_id(state, avatar.id, 1);
                    }
                }
                Some(trigger)
            }
        }

        const PROGRAM: CastProgram = CastProgram::new(
            u32::MAX,
            &[
                Instruction::Apply {
                    op: Operation::Native(NativeCast::AreaDamage),
                    window: Window::AfterGroup,
                },
                Instruction::Apply {
                    op: Operation::DamageChosen(4),
                    window: Window::AfterInstruction,
                },
                Instruction::DecideOrdinarySearch,
                Instruction::Apply {
                    op: Operation::FinishOrdinarySearch,
                    window: Window::AfterInstruction,
                },
                Instruction::Return,
            ],
        );
        let mut state = realm();
        let ordinary = card_by_name("Bone Spear").unwrap();
        state.players[0].spellbook.push(ordinary);
        let anchor =
            summon_token_at(&mut state, "Greater Blood Demon", 0, 12, Region::Surface).unwrap();
        let victims = [11, 13].map(|sq| {
            summon_token_at(&mut state, "Field Laborers", 1, sq, Region::Surface).unwrap()
        });
        let protected =
            summon_token_at(&mut state, "Field Laborers", 1, 17, Region::Surface).unwrap();
        for id in [anchor, protected] {
            let row = state.unit_index(id).unwrap();
            state.units[row].ward = true;
        }
        let ctx = EffectCtx {
            source_card: card_by_name("Holy Nova").unwrap(),
            source_unit: Some(state.players[0].avatar_unit_id),
            controller: 0,
            sq: 12,
            region: Region::Surface,
            target_unit: Some(anchor),
            target_sq: None,
        };
        ProgramFrame::start(&mut state, PROGRAM, ctx).resume::<true, _>(
            &mut state,
            &Deathrites,
            &mut Vec::new(),
        );
        let Some(Continuation::Program(frame)) =
            state.death_flow.as_ref().unwrap().logical_continuation()
        else {
            panic!("program must wait for the child");
        };
        assert_eq!(frame.pc, 1);
        let program_id = frame.id;
        #[cfg(feature = "ecs-replay")]
        {
            let snapshot = crate::ecs::snapshot::capture(&state);
            let driver = &snapshot["death_flow"]["frames"]["driver"];
            let stack = driver["stack"].as_array().unwrap();
            assert_eq!(stack.len(), 3);
            assert_eq!(stack[0]["payload"]["variant"], "Program");
            assert_eq!(stack[0]["slot"]["fields"], stack[1]["id"]);
            assert_eq!(stack[1]["payload"]["variant"], "Settlement");
            assert_eq!(driver["decision"]["owner"], stack[2]["id"]);
        }
        assert_eq!(state.units[state.unit_index(anchor).unwrap()].damage, 0);
        assert!(!state.units[state.unit_index(protected).unwrap()].ward);
        let waiting = format!("{state:?}");
        for victim in victims {
            let mut branch = state.clone();
            let action = Action::OrderDeathrite { unit_id: victim };
            let mut trace = Vec::new();
            assert!(
                apply_action_with::<true, _>(&mut branch, 0, action, &Deathrites, &mut trace)
                    .is_err()
            );
            assert!(trace.is_empty());
            assert_eq!(format!("{branch:?}"), waiting);
            apply_action_with::<true, _>(&mut branch, 1, action, &Deathrites, &mut trace).unwrap();
            assert_eq!(
                trace
                    .iter()
                    .filter(|hit| hit.hook_kind == HookKind::Deathrite)
                    .count(),
                2
            );
            assert!(branch.death_flow.is_none());
            assert_eq!(branch.units[branch.unit_index(anchor).unwrap()].damage, 4);
            assert_eq!(
                branch.units[branch.unit_index(protected).unwrap()].damage,
                0
            );
            assert!(
                victims
                    .into_iter()
                    .all(|id| branch.unit_index(id).is_none())
            );
            let Some(search) = &branch.pending_search else {
                panic!("resumed program must reach its search");
            };
            let SearchFrame::Program(frame) = &search.frame else {
                panic!("the cast program should own its search");
            };
            assert_eq!(frame.id, program_id);
            assert_eq!(frame.pc, 3);
            assert!(!branch.players[0].hand.contains(&ordinary));
            let choose = Action::ChooseCard {
                card: Some(ordinary),
            };
            apply_action_with::<true, _>(&mut branch, 0, choose, &Deathrites, &mut trace).unwrap();
            assert_eq!(branch.players[0].hand.as_slice(), &[ordinary]);
            assert!(branch.players[0].spellbook.is_empty());
            assert!(branch.pending_search.is_none());
            assert!(!branch.has_pending_response());
            assert!(
                apply_action_with::<true, _>(&mut branch, 0, choose, &Deathrites, &mut trace)
                    .is_err()
            );
            assert_eq!(branch.units[branch.unit_index(anchor).unwrap()].damage, 4);
        }
        let mut terminal = state.clone();
        let avatar = terminal.avatar_of_mut(0).unwrap();
        avatar.deaths_door = true;
        avatar.life = 0;
        avatar.door_turn = 2;
        apply_action_with::<false, _>(
            &mut terminal,
            1,
            Action::OrderDeathrite {
                unit_id: victims[0],
            },
            &Deathrites,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(terminal.phase, Phase::Over);
        assert_eq!(terminal.winner, Some(1));
        assert!(terminal.death_flow.is_none());
        assert!(terminal.pending_search.is_none());
        assert_eq!(
            terminal.units[terminal.unit_index(anchor).unwrap()].damage,
            0
        );
        assert_eq!(format!("{state:?}"), waiting);
    }
}

#[test]
fn reject_invalid_operands_windows_and_control_flow() {
    use Instruction::*;
    use Operation::*;
    use Window::*;
    let invalid: &[&'static [Instruction]] = &[
        &[Apply { op: DamageChosen(0), window: AfterInstruction }, Return],
        &[Apply { op: DamageChosen(1), window: AfterGroup }, Return],
        &[Apply { op: FinishOrdinarySearch, window: AfterInstruction }, Return],
        &[DecideOrdinarySearch, Return],
        &[Return, Return],
    ];
    for code in invalid {
        assert!(std::panic::catch_unwind(|| CastProgram::new(1, code)).is_err());
    }
}
