use std::collections::VecDeque;

use smallvec::SmallVec;

use crate::cards::{CardId, CardType};
use crate::ecs::prompt::PromptFrame;
use crate::effects::{
    EffectCtx, EffectOp, HookKind, ScriptRegistry, TraceHit, discard_at,
};
use crate::engine::{Action, PromptReply, Spellcaster, DeckChoice, check_state_based_with, Activation};
use crate::grid::{Loc, NUM_SQUARES, Region, bit};
use crate::damage::scripted::{self as scripted_damage, Return as DamageReturn};
use crate::state::{GameState, Mutation, PlayerId, Unit};
use crate::summon::{Arrival, EntryBatch};

use crate::generated_rule_permissions::RandomEvent;
pub(crate) const D6: [u16; 6] = [1, 2, 3, 4, 5, 6];
pub(crate) const SQUARES: [u16; NUM_SQUARES] = {
    let mut squares = [0; NUM_SQUARES];
    let mut sq = 0;
    while sq < NUM_SQUARES {
        squares[sq] = sq as u16;
        sq += 1;
    }
    squares
};
pub(crate) const D20: [u16; 20] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
];

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Continuation {
    Raise(EffectCtx),
    Jester {
        ctx: EffectCtx,
        victim: PlayerId,
        remaining: u8,
    },
    Pookas(EffectCtx),
    Salmon(EffectCtx),
    DamageUnit { ctx: EffectCtx, amount: i16 },
    Chaoswish { ctx: EffectCtx, caster: Spellcaster },
    Pith(EffectCtx),
    TeleportSource(EffectCtx),
    MutateSource(EffectCtx),
    Effect {
        ctx: EffectCtx,
        outcome: EffectOutcome,
    },
    CatalogD6(EffectCtx),
    TeleportArtifact { ctx: EffectCtx, id: u16 },
    Hunt(EffectCtx),
    Landing { ctx: EffectCtx, include_self: bool },
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum EffectOutcome {
    Site,
    Artifact,
    Discard { victim: PlayerId },
}

impl Continuation {
    pub(crate) fn ctx(self) -> EffectCtx {
        match self {
            Self::Raise(ctx)
            | Self::Jester { ctx, .. }
            | Self::Pookas(ctx)
            | Self::Salmon(ctx)
            | Self::DamageUnit { ctx, .. }
            | Self::Chaoswish { ctx, .. }
            | Self::Pith(ctx)
            | Self::TeleportSource(ctx)
            | Self::MutateSource(ctx)
            | Self::CatalogD6(ctx)
            | Self::TeleportArtifact { ctx, .. }
            | Self::Hunt(ctx)
            | Self::Landing { ctx, .. }
            | Self::Effect { ctx, .. } => ctx,
        }
    }

    pub(crate) fn discard_victim(self) -> Option<PlayerId> {
        match self {
            Self::Jester { victim, .. } => Some(victim),
            Self::Pookas(ctx) => Some(discard_victim(&ctx)),
            Self::Effect {
                outcome: EffectOutcome::Discard { victim },
                ..
            } => Some(victim),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RandomChoice {
    Outcome(u16),
    DiscardKind(bool),
}

impl RandomChoice {
    pub(crate) fn parse(action: Action) -> Option<Self> {
        match action {
            Action::ChooseRandomOutcome { outcome } => Some(Self::Outcome(outcome)),
            Action::ChooseRandomDiscardKind { site } => Some(Self::DiscardKind(site)),
            _ => None,
        }
    }

    fn action(self) -> Action {
        match self {
            Self::Outcome(outcome) => Action::ChooseRandomOutcome { outcome },
            Self::DiscardKind(site) => Action::ChooseRandomDiscardKind { site },
        }
    }
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for RandomChoice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Preserve the established replay representation of ordered offers.
        self.action().serialize(serializer)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RandomPrompt {
    decision: Box<PromptFrame<Continuation, RandomChoice>>,
    follow_ups: Option<Box<RandomFollowUps>>,
}

#[derive(Clone, Debug, Default)]
struct RandomFollowUps {
    entries: Option<EntryBatch>,
    effect: Option<Box<[EffectOp]>>,
    arrival: Option<Arrival>,
    draw: Option<VecDeque<crate::resolution::draw::FollowUp>>,
    damage_return: Option<DamageReturn>,
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for RandomPrompt {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let frame = self.decision.archived();
        let entries = self
            .follow_ups
            .as_deref()
            .and_then(|tail| tail.entries.as_ref());
        let effect = self
            .follow_ups
            .as_deref()
            .and_then(|tail| tail.effect.as_ref());
        let arrival = self
            .follow_ups
            .as_deref()
            .and_then(|tail| tail.arrival.as_ref());
        let draw = self
            .follow_ups
            .as_deref()
            .and_then(|tail| tail.draw.as_ref());
        let damage_return = self.follow_ups.as_deref().and_then(|tail| tail.damage_return.as_ref());
        let fields = 3
            + usize::from(frame.is_some())
            + usize::from(entries.is_some())
            + usize::from(effect.is_some())
            + usize::from(arrival.is_some())
            + usize::from(draw.is_some())
            + usize::from(damage_return.is_some());
        let mut record = serializer.serialize_struct("RandomPrompt", fields)?;
        let chooser = self.chooser();
        record.serialize_field("chooser", &chooser)?;
        record.serialize_field("continuation", &self.continuation())?;
        record.serialize_field("choices", self.choices(chooser))?;
        if let Some(frame) = frame {
            record.serialize_field("frame", frame)?;
        }
        if let Some(entries) = entries {
            record.serialize_field("entries", entries)?;
        }
        if let Some(effect) = effect {
            record.serialize_field("effect", effect)?;
        }
        if let Some(arrival) = arrival {
            record.serialize_field("arrival", arrival)?;
        }
        if let Some(draw) = draw {
            record.serialize_field("draw_followups", draw)?;
        }
        if let Some(damage_return) = damage_return {
            record.serialize_field("damage_return", damage_return)?;
        }
        record.end()
    }
}

impl RandomPrompt {
    pub(crate) fn defer_draw_followups(&mut self, followups: VecDeque<crate::resolution::draw::FollowUp>) {
        self.follow_ups
            .get_or_insert_default()
            .draw
            .get_or_insert_default()
            .extend(followups);
    }

    pub(crate) fn defer_entries(&mut self, entries: EntryBatch) {
        let follow_ups = self.follow_ups.get_or_insert_default();
        assert!(
            follow_ups.entries.is_none(),
            "random prompt already has a summon batch"
        );
        follow_ups.entries = Some(entries);
    }

    pub(crate) fn defer_arrival(&mut self, arrival: Arrival) {
        // Pith's historical prompt reconstructs its arrival from the source context.
        if !matches!(self.continuation(), Continuation::Pith(_)) {
            let follow_ups = self.follow_ups.get_or_insert_default();
            assert!(
                follow_ups.arrival.is_none(),
                "random prompt already has an arrival"
            );
            follow_ups.arrival = Some(arrival);
        }
    }

    pub(crate) fn defer_effect(&mut self, instructions: Box<[EffectOp]>) {
        let follow_ups = self.follow_ups.get_or_insert_default();
        assert!(
            follow_ups.effect.is_none(),
            "random prompt already has effects"
        );
        follow_ups.effect = Some(instructions);
    }

    pub(crate) fn take_for_settlement(
        slot: &mut Option<Self>,
    ) -> Option<(PlayerId, Continuation, SmallVec<[RandomChoice; 4]>)> {
        // A prompt with queued entries owns those entries through its return.
        let prompt =
            slot.take_if(|prompt| prompt.follow_ups.is_none() && prompt.decision.is_local())?;
        Some(prompt.decision.into_local_domain())
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.decision.chooser()
    }

    fn choices(&self, player: PlayerId) -> &[RandomChoice] {
        self.decision.choices(player)
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend(
            self.choices(player)
                .iter()
                .copied()
                .map(RandomChoice::action),
        );
    }

    fn continuation(&self) -> Continuation {
        self.decision.continuation()
    }

    fn accept(&mut self, player: PlayerId, choice: RandomChoice) -> Result<(), &'static str> {
        self.decision
            .accept(player, &choice)
            .map_err(|_| "invalid random outcome choice")
    }
}

pub(crate) enum Pending<'a> {
    Standalone(&'a RandomPrompt),
    Death(&'a crate::resolution::death::DeathFlow, Continuation),
}

impl Pending<'_> {
    pub(crate) fn chooser(&self) -> PlayerId {
        match self {
            Self::Standalone(prompt) => prompt.chooser(),
            Self::Death(flow, _) => flow.random_chooser(),
        }
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        match self {
            Self::Standalone(prompt) => prompt.actions(player, out),
            Self::Death(flow, _) => {
                out.extend(flow.random_choices(player).map(RandomChoice::action))
            }
        }
    }

    pub(crate) fn continuation(&self) -> Continuation {
        match self {
            Self::Standalone(prompt) => prompt.continuation(),
            Self::Death(_, continuation) => *continuation,
        }
    }

    pub(crate) fn source(&self) -> crate::cards::CardId {
        self.continuation().ctx().source_card
    }
}

pub(crate) fn pending(state: &GameState) -> Option<Pending<'_>> {
    if let Some(prompt) = &state.random_prompt {
        return Some(Pending::Standalone(prompt));
    }
    let flow = state.death_flow.as_ref()?;
    Some(Pending::Death(flow, flow.random()?))
}

fn controller_override(state: &GameState, natural: PlayerId) -> Option<PlayerId> {
    let machines = state.artifacts.iter().filter_map(|artifact| {
        if artifact.card.controls_all_random() && !state.artifact_silenced_by_acid_rain(artifact) {
            state
                .artifact_controller(artifact)
                .map(|controller| (artifact.id, controller))
        } else {
            None
        }
    });
    let cats = state
        .units
        .iter()
        .filter(|unit| {
            unit.controller != natural
                && !unit.is_disabled()
                && !unit.silenced
                && unit.card.controls_opponent_random()
        })
        .map(|unit| (unit.id, unit.controller));
    // Object IDs are assigned at entry and survive dropping and picking up.
    machines
        .chain(cats)
        .min_by_key(|&(id, _)| state.next_id.wrapping_sub(id))
        .map(|(_, player)| player)
}

fn extra_rolls(state: &GameState, player: PlayerId) -> usize {
    state
        .artifacts
        .iter()
        .filter_map(|artifact| {
            let RandomEvent::BearerExtraRolls{extra}=artifact.card.random_event()? else{return None};
            (!state.artifact_silenced_by_acid_rain(artifact) && state.artifact_controller(artifact)==Some(player)).then_some(usize::from(extra))
        })
        .sum()
}

pub(crate) fn sample(state: &mut GameState, count: usize) -> usize {
    ((u64::from(state.next_rand()) * count as u64) >> 32) as usize
}

pub(crate) fn determine(
    state: &mut GameState,
    natural: PlayerId,
    candidates: &[u16],
    continuation: Continuation,
) -> Option<u16> {
    if candidates.is_empty() {
        return None;
    }
    // Object IDs survive storage compaction. Give a draw the same meaning
    // after a reorder, retaining repeated IDs as weights. Hand, pile and
    // other ordinal choices already have an order defined by their caller.
    let mut ids;
    let candidates = if matches!(continuation,
        Continuation::DamageUnit { .. }
        | Continuation::Hunt(_)
        | Continuation::Effect { outcome: EffectOutcome::Artifact, .. }
    ) && !candidates.is_sorted() {
        ids = SmallVec::<[u16; 4]>::from_slice(candidates);
        ids.sort_unstable();
        ids.as_slice()
    } else {
        candidates
    };
    let mut choices = SmallVec::<[RandomChoice; 4]>::new();
    let chooser = if let Some(chooser) = controller_override(state, natural) {
        if let Some(victim) = continuation.discard_victim()
            && chooser != victim
        {
            for site in [true, false] {
                if state.players[victim as usize]
                    .hand
                    .iter()
                    .any(|card| (card.def().card_type == CardType::Site) == site)
                {
                    choices.push(RandomChoice::DiscardKind(site));
                }
            }
            if choices.len() == 1
                && let RandomChoice::DiscardKind(site) = choices[0]
            {
                return Some(discard_index_of_kind(state, victim, site));
            }
        } else {
            for &candidate in candidates {
                let choice = RandomChoice::Outcome(candidate);
                if !choices.contains(&choice) {
                    choices.push(choice);
                }
            }
        }
        chooser
    } else {
        let rolls = 1 + extra_rolls(state, natural);
        for _ in 0..rolls {
            let choice = RandomChoice::Outcome(candidates[sample(state, candidates.len())]);
            if !choices.contains(&choice) {
                choices.push(choice);
            }
        }
        natural
    };
    if let [RandomChoice::Outcome(outcome)] = choices.as_slice() {
        return Some(*outcome);
    }
    let decision = if state.settling_deaths {
        PromptFrame::local(chooser, continuation, choices)
    } else {
        PromptFrame::open(state, chooser, continuation, choices)
    };
    state.random_prompt = Some(RandomPrompt {
        decision: Box::new(decision),
        follow_ups: None,
    });
    None
}

pub(crate) fn determine_effect(
    state: &mut GameState,
    ctx: EffectCtx,
    outcome: EffectOutcome,
    candidates: &[u16],
    instructions: &[EffectOp],
) -> Option<u16> {
    let selected = determine(
        state,
        ctx.controller,
        candidates,
        Continuation::Effect { ctx, outcome },
    );
    if selected.is_none() && !candidates.is_empty() {
        state
            .random_prompt
            .as_mut()
            .expect("pending IR random effect")
            .defer_effect(instructions.into());
    }
    selected
}

pub(crate) fn has_start_teleport(card: CardId) -> bool {
    matches!(card.random_event(),Some(RandomEvent::StartTeleport{..}))
}

pub(crate) fn teleport_at_random<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(RandomEvent::StartTeleport{include_void})=ctx.source_card.random_event() else {return};
    let void=state.terrain_masks().void;
    let squares:SmallVec<[u16;NUM_SQUARES]>=(0..NUM_SQUARES as u16).filter(|sq|include_void||void&bit(*sq as u8)==0).collect();
    if let Some(square) = determine(state, ctx.controller, &squares, Continuation::TeleportSource(ctx)) {
        teleport_source::<TRACE, R>(state, ctx, square, registry, trace);
    }
}

fn teleport_source<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    square: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = ctx.source_unit.and_then(|id| state.unit_index(id)) else {
        return;
    };
    let unit = state.units[index];
    if unit.card != ctx.source_card || unit.marked_for_death {
        return;
    }
    let sq = square as u8;
    let terrain = state.terrain_masks();
    let dest = Loc {
        sq,
        region: if terrain.void & bit(sq) != 0 { Region::Void } else { Region::Surface },
    };
    let from = Loc { sq: unit.sq, region: unit.region };
    if from == dest
        || crate::movement::protected_from_forced_move(state, ctx.controller, &unit)
        || !crate::ecs::geometry::legal_placement(state, &unit, dest, terrain)
    {
        return;
    }
    let moves = crate::catalog::cage::teleport_unit_with_moves(state, index, dest);
    crate::catalog::cage::Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
}

pub(crate) fn mutate_at_random(state: &mut GameState, ctx: EffectCtx) {
    let Some(RandomEvent::StartMutation{airborne,ranged,lethal,power})=ctx.source_card.random_event() else {return};
    let choices:SmallVec<[u16;4]>=[airborne,ranged,lethal,power!=0].into_iter().enumerate().filter_map(|(i,enabled)|enabled.then_some(i as u16)).collect();
    if let Some(outcome) = determine(state, ctx.controller, &choices, Continuation::MutateSource(ctx)) {
        mutate_source(state, ctx, outcome);
    }
}

fn mutate_source(state: &mut GameState, ctx: EffectCtx, outcome: u16) {
    if let Some(index) = ctx.source_unit.and_then(|id| state.unit_index(id)) {
        let unit = &state.units[index];
        if unit.card == ctx.source_card && !unit.marked_for_death && !state.unit_cannot_be_modified(unit) {
            state.units[index].mutation = Mutation::OPTIONS.get(usize::from(outcome)).copied();
        }
    }
}

fn discard_index_of_kind(state: &mut GameState, victim: PlayerId, site: bool) -> u16 {
    let hand = &state.players[victim as usize].hand;
    let matching = |card: crate::cards::CardId| (card.def().card_type == CardType::Site) == site;
    let count = hand.iter().filter(|&&card| matching(card)).count();
    let ordinal = sample(state, count);
    state.players[victim as usize]
        .hand
        .iter()
        .enumerate()
        .filter(|&(_, &card)| matching(card))
        .nth(ordinal)
        .expect("validated discard kind")
        .0 as u16
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let choice = RandomChoice::parse(action).ok_or("invalid random outcome choice")?;
    let shared = state.random_prompt.is_none();
    let (continuation, mut entries, effect, arrival, draw_followups, damage_return) =
        if let Some(prompt) = state.random_prompt.as_mut() {
            prompt.accept(player, choice)?;
            let RandomPrompt {
                decision,
                follow_ups,
            } = state.random_prompt.take().unwrap();
            let RandomFollowUps {
                entries,
                effect,
                arrival,
                draw,
                damage_return,
            } = follow_ups.map_or_else(RandomFollowUps::default, |tail| *tail);
            (decision.finish(), entries, effect, arrival, draw, damage_return)
        } else {
            let continuation = state
                .death_flow
                .as_mut()
                .expect("random choice owner")
                .take_random(player, choice)?;
            (continuation, None, None, None, None, None)
        };
    let outcome = match choice {
        RandomChoice::Outcome(outcome) => outcome,
        RandomChoice::DiscardKind(site) => {
            let victim = continuation
                .discard_victim()
                .expect("validated discard choice");
            discard_index_of_kind(state, victim, site)
        }
    };
    match continuation {
        Continuation::Raise(ctx) => crate::cemetery::pick_raise_candidate(state, ctx, outcome),
        Continuation::Jester {
            ctx,
            victim,
            remaining,
        } => {
            discard_jester::<TRACE>(state, ctx, victim, outcome, trace);
            jester_discards::<TRACE>(state, ctx, remaining, trace);
        }
        Continuation::Pookas(ctx) => {
            discard_chosen::<TRACE>(state, discard_victim(&ctx), outcome, trace);
        }
        Continuation::Salmon(ctx) => {
            finish_fishing::<TRACE, R>(state, ctx, outcome, registry, trace)
        }
        Continuation::Chaoswish { ctx, caster } => {
            crate::catalog::chaoswish::sampled(state, ctx, caster, CardId(outcome), registry);
        }
        Continuation::DamageUnit { ctx, amount } => {
            scripted_damage::start_effect::<TRACE, R>(
                state, ctx, [(outcome, amount)], damage_return.unwrap_or(DamageReturn::Settlement),
                registry, trace,
            );
        }
        Continuation::Pith(ctx) => {
            crate::catalog::pith_imp::steal::<TRACE>(state, ctx, outcome, trace);
            if let Some(id) = ctx.source_unit {
                let batch = entries.take().unwrap_or_default();
                let arrival = crate::summon::Arrival {
                    id,
                    loc: crate::grid::Loc {
                        sq: ctx.sq,
                        region: ctx.region,
                    },
                };
                let arrival = (!batch.has_ordered_sites()).then_some(arrival);
                batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
            }
        }
        Continuation::TeleportSource(ctx) => {
            teleport_source::<TRACE, R>(state, ctx, outcome, registry, trace);
        }
        Continuation::MutateSource(ctx) => mutate_source(state, ctx, outcome),
        Continuation::CatalogD6(ctx) => crate::catalog::minion_entry::finish_d6::<TRACE, R>(state, ctx, outcome, registry, trace),
        Continuation::TeleportArtifact { id, .. } => {
            crate::catalog::equipment_rules::land_artifact(state, id, outcome as u8);
        }
        Continuation::Hunt(ctx) => {
            if let Some(unit) = ctx.source_unit.and_then(|id| state.live_unit(id)) {
                crate::turn::start::hunt_down::<TRACE, R>(state, unit, outcome, registry, trace);
            }
        }
        Continuation::Landing { ctx, include_self } => crate::catalog::targeted_magic::land::<TRACE, R>(
            state, ctx, outcome as u8, include_self,
            damage_return.expect("a landing spell returns to its zone"), registry, trace,
        ),
        Continuation::Effect { ctx, outcome: kind } => {
            let effect = effect.expect("random IR effect retained its instructions");
            let selected = if let EffectOutcome::Discard { victim } = kind {
                discard_chosen::<TRACE>(state, victim, outcome, trace);
                None
            } else {
                Some(outcome)
            };
            crate::ecs::program::resume_hook::<TRACE>(state, &ctx, &effect, selected, trace);
        }
    }
    if let Some(arrival) = arrival {
        if let Some(prompt) = state.random_prompt.as_mut() {
            prompt.defer_arrival(arrival);
        } else if crate::resolution::draw::pending(state).is_some() {
            crate::resolution::draw::defer(
                state,
                crate::resolution::draw::FollowUp::Arrival {
                    id: arrival.id,
                    loc: arrival.loc,
                },
            );
        } else {
            let batch = entries.take().unwrap_or_default();
            batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
        }
    } else if matches!(continuation, Continuation::Effect { .. } | Continuation::TeleportArtifact { .. })
        && draw_followups.is_none()
        && pending(state).is_none()
        && crate::resolution::draw::pending(state).is_none()
        && state.phase != crate::state::Phase::Over
        && state.death_flow.is_none()
        && state.end_triggers.is_none()
        && state.start_triggers.is_none()
    {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    if let Some(entries) = entries {
        entries.resume::<TRACE, R>(state, registry, trace);
    }
    if let Some(followups) = draw_followups {
        crate::resolution::draw::resume_after_random::<TRACE, R>(state, followups, registry, trace);
    }
    if matches!(continuation, Continuation::Pith(_)) {
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
    if shared {
        crate::resolution::death::park_resumed_random(state);
    }
    Ok(())
}

pub(crate) fn fishing_actions(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for salmon in state
        .units
        .iter()
        .filter(|unit| grants_fishing(state, unit))
    {
        for fisher in state.units.iter().filter(|unit| {
            shares_site(unit, salmon) && unit.id != salmon.id && can_fish(state, unit, player)
        }) {
            out.push(Action::activate(fisher.id, Activation::TapForRoll { grantor_id: salmon.id }));
        }
    }
}

fn shares_site(fisher: &Unit, salmon: &Unit) -> bool {
    crate::ecs::geometry::occupied_squares(fisher) & bit(salmon.sq) != 0
}

fn grants_fishing(state: &GameState, unit: &Unit) -> bool {
    matches!(unit.card.random_event(),Some(RandomEvent::TapOtherHereD20{..}))
        && !unit.silenced
        && !unit.is_disabled()
        && !unit.marked_for_death
        && state.sites[usize::from(unit.sq)].is_some()
}

fn can_fish(state: &GameState, fisher: &Unit, player: PlayerId) -> bool {
    fisher.controller == player && !fisher.marked_for_death && state.can_pay_tap_cost(fisher)
}

pub(crate) fn fish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    fisher: u16,
    salmon: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let fisher = state.unit_index(fisher).ok_or("no fishing unit")?;
    let salmon = state.units[state.unit_index(salmon).ok_or("no Salmon of Knowledge")?];
    let unit = state.units[fisher];
    if !shares_site(&unit, &salmon)
        || unit.id == salmon.id
        || !can_fish(state, &unit, player)
        || !grants_fishing(state, &salmon)
    {
        return Err("illegal fishing ability");
    }
    state.units[fisher].tapped = true;
    let ctx = EffectCtx {
        source_card: salmon.card,
        source_unit: Some(salmon.id),
        controller: player,
        sq: salmon.sq,
        region: salmon.region,
        target_unit: None,
        target_sq: None,
    };
    if TRACE {
        trace.push(TraceHit {
            card: salmon.card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    if let Some(outcome) = determine(state, player, &D20, Continuation::Salmon(ctx)) {
        finish_fishing::<TRACE, R>(state, ctx, outcome, registry, trace);
    }
    Ok(())
}

fn finish_fishing<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    outcome: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(RandomEvent::TapOtherHereD20{minimum,draw})=ctx.source_card.random_event()
        && outcome >= minimum
        && let Some(id) = ctx.source_unit
        && state
            .unit_index(id)
            .is_some_and(|index| state.units[index].card == ctx.source_card)
    {
        crate::effects::banish_minion(state, id, false);
        crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, draw, trace);
    }
    if crate::resolution::draw::pending(state).is_none() {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

fn discard_victim(ctx:&EffectCtx)->PlayerId{
    if matches!(ctx.source_card.random_event(),Some(RandomEvent::DeathDiscard{opponent:true})){1-ctx.controller}else{ctx.controller}
}

pub(crate) fn has_deathrite(card: CardId) -> bool {
    matches!(card.random_event(),Some(RandomEvent::DeathDiscard{..}))
}

pub(crate) fn deathrite<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_deathrite(ctx.source_card) {
        return false;
    }
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::Deathrite,
        });
    }
    let victim = discard_victim(&ctx);
    if let Some(index) = determine_discard(state, victim, Continuation::Pookas(ctx)) {
        discard_chosen::<TRACE>(state, victim, index, trace);
    }
    true
}

pub(crate) fn discard_chosen<const TRACE: bool>(
    state: &mut GameState,
    victim: PlayerId,
    index: u16,
    trace: &mut Vec<TraceHit>,
) {
    let card = discard_at(state, victim, index as usize);
    if TRACE {
        trace.push(TraceHit {
            card,
            controller: victim,
            hook_kind: HookKind::CardDiscard,
        });
    }
}

pub(crate) fn determine_discard(
    state: &mut GameState,
    victim: PlayerId,
    continuation: Continuation,
) -> Option<u16> {
    let candidates: Vec<_> = (0..state.players[victim as usize].hand.len() as u16).collect();
    determine(state, victim, &candidates, continuation)
}

pub(crate) fn discard_random_direct(state: &mut GameState, victim: PlayerId) {
    let len = state.players[victim as usize].hand.len();
    if len == 0 {
        return;
    }
    let idx = sample(state, len);
    discard_at(state, victim, idx);
}

pub(crate) fn jest<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(RandomEvent::EndDiscardNearbyAvatars{include_self})=ctx.source_card.random_event() else {return false};
    let Some(unit) = ctx
        .source_unit
        .and_then(|id| state.unit_index(id))
        .map(|index| state.units[index])
    else {
        return true;
    };
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::EndOfTurn,
        });
    }
    let mut victims = 0;
    for player in [0, 1] {
        if state
            .avatar_of(player)
            .is_some_and(|av| (include_self || player!=ctx.controller) && crate::ecs::geometry::in_proximity(state, &unit, av, true))
        {
            victims |= 1 << player;
        }
    }
    jester_discards::<TRACE>(state, *ctx, victims, trace);
    true
}

fn jester_discards<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    mut victims: u8,
    trace: &mut Vec<TraceHit>,
) {
    while victims != 0 {
        let victim = victims.trailing_zeros() as PlayerId;
        victims &= victims - 1;
        let effect = Continuation::Jester {
            ctx,
            victim,
            remaining: victims,
        };
        if let Some(index) = determine_discard(state, victim, effect) {
            discard_jester::<TRACE>(state, ctx, victim, index, trace);
        } else if pending(state).is_some() {
            return;
        }
    }
}

fn discard_jester<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    victim: PlayerId,
    index: u16,
    trace: &mut Vec<TraceHit>,
) {
    let card = discard_at(state, victim, index as usize);
    if TRACE {
        trace.push(TraceHit {
            card,
            controller: victim,
            hook_kind: HookKind::TurnHandChange {
                source: ctx.source_card,
                source_controller: ctx.controller,
                turn: state.turn,
                drew: false,
            },
        });
    }
}

pub(crate) fn lightning_bolt<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    after: DamageReturn,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut candidates = SmallVec::<[u16; 4]>::new();
    if let Some(sq) = ctx.target_sq {
        let at = Loc { sq, region: ctx.region };
        candidates.extend(state.units.iter().filter(|unit| {
            crate::ecs::geometry::occupies(state, unit, at)
        }).map(|unit| unit.id));
    }
    let Some(RandomEvent::DamageUnitAtLocation{amount})=ctx.source_card.random_event() else {unreachable!("generated damage route")};
    damage_unit::<TRACE, R>(state, ctx, &candidates, amount, after, registry, trace);
}

pub(crate) fn damage_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    candidates: &[u16],
    amount: i16,
    after: DamageReturn,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let chosen = determine(state, ctx.controller, candidates, Continuation::DamageUnit { ctx, amount });
    if let Some(recipient) = chosen {
        scripted_damage::start_effect::<TRACE, R>(
            state, ctx, [(recipient, amount)], after, registry, trace,
        );
    } else if candidates.is_empty() {
        scripted_damage::start_effect::<TRACE, R>(state, ctx, [], after, registry, trace);
    } else if !matches!(after, DamageReturn::Settlement) {
        state.random_prompt.as_mut().expect("pending random damage")
            .follow_ups.get_or_insert_default().damage_return = Some(after);
    }
}

/// Land a unit on a random square, then finish the spell.
pub(crate) fn landing<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, include_self: bool, after: DamageReturn, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if let Some(sq) = determine(state, ctx.controller, &SQUARES, Continuation::Landing { ctx, include_self }) {
        crate::catalog::targeted_magic::land::<TRACE, R>(state, ctx, sq as u8, include_self, after, registry, trace);
    } else {
        state.random_prompt.as_mut().expect("pending random landing")
            .follow_ups.get_or_insert_default().damage_return = Some(after);
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(after) = state.random_prompt.take()
        .and_then(|prompt| prompt.follow_ups)
        .and_then(|tail| tail.damage_return)
    {
        after.cancel(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::summon_token_at;
    use crate::engine::{DeckSpec, create_game};
    use crate::grid::Region;
    use crate::state::Site;

    #[test]
    fn duplicate_candidates_weight_rolls_but_do_not_repeat_override_offers() {
        let deck = || DeckSpec {
            avatar: card_by_name("Avatar of Earth").unwrap(),
            collection: vec![],
            atlas: vec![],
            spellbook: vec![],
        };
        let ctx = EffectCtx {
            source_card: card_by_name("Vandal Imp").unwrap(),
            source_unit: None,
            controller: 0,
            sq: 0,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        };
        let effect = Continuation::Effect {
            ctx,
            outcome: EffectOutcome::Site,
        };
        let candidates = [11, 11, 19];
        let mut state = create_game([deck(), deck()], 1);
        let samples = std::array::from_fn::<_, 3, _>(|ordinal| {
            (1..)
                .find(|&seed| {
                    state.seed = seed;
                    sample(&mut state, 3) == ordinal
                })
                .unwrap()
        });
        for (seed, expected) in samples.into_iter().zip(candidates) {
            state.seed = seed;
            assert_eq!(
                determine(&mut state, 0, &candidates, effect),
                Some(expected)
            );
            assert!(pending(&state).is_none());
        }
        state.sites[0] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 0));
        summon_token_at(&mut state, "Black Cat", 1, 0, Region::Surface).unwrap();
        let seed = state.seed;
        assert!(determine(&mut state, 0, &candidates, effect).is_none());
        let mut offers = vec![];
        pending(&state).unwrap().actions(1, &mut offers);
        assert_eq!(
            offers,
            [11, 19].map(|outcome| Action::ChooseRandomOutcome { outcome })
        );
        assert_eq!(state.seed, seed);
    }
}
