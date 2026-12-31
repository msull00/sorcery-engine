use crate::engine::HandChoice;
use crate::cards::{CardId, CardType};
use crate::ecs::{geometry, site_genesis::Occurrence};
use crate::ecs::turn::{Choice, TurnProgress};
use crate::ecs::interrupt::Window;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit, discard_at};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with};
use crate::generated_cards::FAERIE_MINION_TYPE;
use crate::generated_effects::CARD_IR;
use crate::grid::Region;
use smallvec::SmallVec;
use crate::state::{GameState, Phase, PlayerId, Site, Unit};
use crate::turn::order::TriggerOrder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartTurnPolicy {
    AttackOrStepTowardClosestMinion,
    PullNearbyEnemyOneStep,
    EachPlayerDrawPerFaerie,
    PeekTopSiteOrSpellMayBottom,
    MaySacrificeSelfAndOtherArtifactDraw { count: u8 },
    EachPlayerDiscardPerFaerie,
    TapNearbyEnemy,
    WinWithGuests { guests: [CardId; 2] },
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(transparent))]
pub(crate) struct StartTriggers(TurnProgress<StartPayload>);

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct StartPayload {
    order: TriggerOrder<StartTrigger, 4>,
    discard: Option<SpellDiscards>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    look: Option<DeckLook>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    lure_step: Option<LureStep>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct LureStep {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    sweep: Option<(CardId, crate::grid::Loc)>,
    target_id: u16,
    steps: smallvec::SmallVec<[crate::grid::Loc; 4]>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(untagged))]
enum StartTrigger {
    Unit(u16, CardId),
    WinAtSite(Occurrence),
    SitePrompt(Occurrence),
    Maelstrom { site: Occurrence },
    GrantedUpkeep { artifact_id: u16, site: Occurrence, grant: CardId },
    Exchange { artifact_id: u16, bearer: u16 },
    DispelAura { aura_id: u16 },
    RiteOfEruption { aura_id: u16 },
    AblazeOrDrowning { aura_id: u16 },
    ToothFaeries { source_id: u16, card: CardId, target_id: Option<u16> },
    GuileSirens { source_id: u16, card: CardId, target_id: Option<u16> },
    Delayed(crate::catalog::zone_choices::StartEffect),
}

impl StartTrigger {
    fn choices(self, state: &GameState) -> impl Iterator<Item = Choice> + '_ {
        let (ordinary, targeted) = match self {
            Self::Unit(id, _) => (Some(Choice::Start(id)), None),
            Self::WinAtSite(site) | Self::SitePrompt(site) => (Some(Choice::StartSite(site.sq)), None),
            Self::Maelstrom { site } => (Some(Choice::StartSite(site.sq)), None),
            Self::GrantedUpkeep { artifact_id, .. } | Self::Exchange { artifact_id, .. } => (Some(Choice::StartArtifact(artifact_id)), None),
            Self::DispelAura { aura_id }
            | Self::RiteOfEruption { aura_id }
            | Self::AblazeOrDrowning { aura_id } => {
                (Some(Choice::StartAura(aura_id)), None)
            }
            Self::Delayed(effect) => (Some(Choice::Start(effect.unit)), None),
            Self::ToothFaeries { source_id, .. } | Self::GuileSirens { source_id, .. } => {
                (None, state.unit_index(source_id))
            }
        };
        ordinary.into_iter().chain(targeted.into_iter().flat_map(move |index| {
            let source = &state.units[index];
            let targets: smallvec::SmallVec<[u16; 8]> = match self {
                Self::ToothFaeries { .. } => tooth_faeries_targets(state, source).collect(),
                Self::GuileSirens { .. } => guile_sirens_targets(state, source).collect(),
                _ => smallvec::SmallVec::new(),
            };
            targets.into_iter().map(move |target_id| Choice::StartTarget {
                source_id: source.id,
                target_id,
            })
        }))
    }

    fn bind(self, state: &GameState, choice: Choice) -> Option<Self> {
        if !self.choices(state).any(|candidate| candidate == choice) {
            return None;
        }
        Some(match (self, choice) {
            (Self::ToothFaeries { source_id, card, .. }, Choice::StartTarget { target_id, .. }) => {
                Self::ToothFaeries { source_id, card, target_id: Some(target_id) }
            }
            (Self::GuileSirens { source_id, card, .. }, Choice::StartTarget { target_id, .. }) => {
                Self::GuileSirens { source_id, card, target_id: Some(target_id) }
            }
            _ => self,
        })
    }
}

impl StartPayload {
    fn complete_declarations(&mut self) -> bool {
        if matches!(
            self.order.remaining(),
            [StartTrigger::ToothFaeries { .. } | StartTrigger::GuileSirens { .. }]
        ) {
            return false;
        }
        self.order.complete_if_forced()
    }
}

fn guile_sirens_targets<'a>(state: &'a GameState, source: &'a Unit) -> impl Iterator<Item = u16> + 'a {
    state.units.iter()
        .filter(move |target| {
            !target.is_avatar
                && target.controller != state.active_player
                && !target.marked_for_death
                && target.region == source.region
                && state.can_see_unit(source, target)
                && geometry::in_proximity(state, source, target, true)
        })
        .map(|target| target.id)
}

fn tooth_faeries_targets<'a>(state: &'a GameState, source: &'a Unit) -> impl Iterator<Item = u16> + 'a {
    state.units.iter()
        .filter(move |target| {
            target.controller != state.active_player
                && !target.marked_for_death
                && state.can_see_unit(source, target)
                && geometry::in_proximity(state, source, target, true)
        })
        .map(|target| target.id)
}

// The event opening and Seer share a private, optional look. The continuation
// determines both who gets to look and where play resumes after the decision.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum LookTiming {
    AfterMulligans,
    StartTrigger,
}

impl LookTiming {
    fn player(self, active: PlayerId) -> PlayerId {
        match self {
            Self::AfterMulligans => 1 - active,
            Self::StartTrigger => active,
        }
    }

    fn offer(self, state: &GameState) -> Option<DeckLook> {
        let seat = &state.players[self.player(state.active_player) as usize];
        (!seat.atlas.is_empty() || !seat.spellbook.is_empty())
            .then_some(DeckLook { timing: self, seen: None })
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct DeckLook {
    timing: LookTiming,
    seen: Option<(DeckChoice, CardId)>,
}

impl DeckLook {
    fn choices(self, state: &GameState) -> impl Iterator<Item = Choice> {
        let seat = &state.players[self.timing.player(state.active_player) as usize];
        let choices = if self.seen.is_some() {
            [Some(Action::ChooseBottom { bottom: false }), Some(Action::ChooseBottom { bottom: true }), None]
        } else {
            let look = |deck| seat.deck_top(deck).map(|_| Action::ChooseDeck { deck: Some(deck) });
            [look(DeckChoice::Spellbook), look(DeckChoice::Atlas), Some(Action::ChooseDeck { deck: None })]
        };
        choices.into_iter().flatten().map(Choice::Reply)
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct SpellDiscards {
    source: CardId,
    player: PlayerId,
    required: [usize; 2],
    picks: [SmallVec<[usize; 4]>; 2],
}

impl SpellDiscards {
    fn new(state: &GameState, source: CardId, count: usize) -> Self {
        Self {
            source,
            player: state.active_player,
            required: std::array::from_fn(|p| {
                count.min(
                    state.players[p]
                        .hand
                        .iter()
                        .filter(|c| c.def().card_type != CardType::Site)
                        .count(),
                )
            }),
            picks: std::array::from_fn(|_| SmallVec::new()),
        }
    }

    fn valid(&self, state: &GameState, index: usize) -> bool {
        let player = self.player as usize;
        !self.picks[player].contains(&index)
            && state.players[player]
                .hand
                .get(index)
                .is_some_and(|card| card.def().card_type != CardType::Site)
    }

    /// Commit only after both players have made every required choice.
    fn advance<const TRACE: bool>(
        &mut self,
        state: &mut GameState,
        trace: &mut Vec<TraceHit>,
    ) -> bool {
        for player in [state.active_player, 1 - state.active_player] {
            let p = player as usize;
            if self.picks[p].len() < self.required[p] {
                self.player = player;
                return false;
            }
        }
        for player in [state.active_player, 1 - state.active_player] {
            let picked = &mut self.picks[player as usize];
            picked.sort_unstable_by(|a, b| b.cmp(a));
            for &index in &*picked {
                let card = discard_at(state, player, index);
                if TRACE {
                    trace.push(TraceHit {
                        card,
                        controller: player,
                        hook_kind: HookKind::TurnHandChange {
                            source: self.source,
                            source_controller: state.active_player,
                            turn: state.turn,
                            drew: false,
                        },
                    });
                }
            }
        }
        true
    }
}

impl StartTriggers {
    pub(crate) fn discard_source(&self, seat: PlayerId, reply: Action) -> Option<CardId> {
        let Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } } = reply else { return None };
        self.0.offers(seat)?.contains(&Choice::Discard(hand_idx))
            .then_some(self.0.payload().discard.as_ref()?.source)
    }

    pub(crate) fn validate_reply(&self, window: Window, player: PlayerId, action: Action) -> bool {
        self.0.validate_reply(window, player, action)
    }

    /// Transfer the continuation to a child decision or death wave before advancing.
    fn settle<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) -> Option<Self> {
        if state.death_flow.is_some() {
            self.wait_for_deaths(state);
            return None;
        }
        let pending = self.suspend_if_pending(state)?;
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            pending.wait_for_deaths(state);
            return None;
        }
        Some(pending)
    }

    fn suspend_if_pending(mut self, state: &mut GameState) -> Option<Self> {
        let Some(window) = Window::pending(state) else { return Some(self) };
        self.0 = self.0.suspend(state, window);
        state.start_triggers = Some(Box::new(self));
        None
    }

    fn wait_for_deaths(self, state: &mut GameState) {
        if let Some(flow) = &mut state.death_flow && flow.has_caller() {
            assert!(flow.outer_turn.is_none(), "one turn boundary per settlement");
            flow.outer_turn = Some(crate::resolution::death::OuterTurn::Start(Box::new(self)));
            return;
        }
        let (owner, payload) = self.0.detach();
        crate::resolution::death::attach_caller(
            state, Some(owner), crate::resolution::death::Continuation::StartTriggers(Box::new(Self(payload))),
        );
    }

    pub(crate) fn restore(self, id: crate::ecs::frame::FrameId) -> Self {
        Self(self.0.restore(id))
    }

    pub(crate) fn player(&self, active: PlayerId) -> PlayerId {
        self.0.chooser().unwrap_or_else(|| {
            let payload = self.0.payload();
            if let Some(look) = payload.look {
                look.timing.player(active)
            } else {
                payload.discard.as_ref().map_or(active, |discard| discard.player)
            }
        })
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if let Some(choices) = self.0.offers(player) {
            out.extend(choices.iter().copied().map(Choice::action));
        } else if player == self.player(state.active_player) {
            out.extend(self.choices(state).map(Choice::action));
        }
    }

    fn choices<'a>(&'a self, state: &'a GameState) -> impl Iterator<Item = Choice> + 'a {
        let payload = self.0.payload();
        payload
            .discard
            .iter()
            .flat_map(move |discard| {
                (0..state.players[discard.player as usize].hand.len())
                    .filter(move |&index| discard.valid(state, index))
                    .map(Choice::Discard)
            })
            .chain(payload.look.into_iter().flat_map(|look| look.choices(state)))
            .chain(payload.lure_step.iter().flat_map(|lure| {
                lure.steps
                    .iter()
                    .copied()
                    .map(|dest| Choice::Reply(Action::ChooseDestination { dest }))
            }))
            .chain(
                (payload.discard.is_none() && payload.look.is_none() && payload.lure_step.is_none())
                    .then_some(())
                    .into_iter()
                    .flat_map(move |_| {
                        payload.order.remaining().iter().flat_map(|trigger| trigger.choices(state))
                    }),
            )
    }

    fn wait(mut self, state: &mut GameState) {
        let player = self.player(state.active_player);
        let choices = self.choices(state).collect();
        self.0 = self.0.ask(state, player, choices);
        state.start_triggers = Some(Box::new(self));
    }
}

/// A setup decision precedes the first turn, including untap and start triggers.
pub(crate) fn offer_opening_look(state: &mut GameState) -> bool {
    if !state.tournament.second_player_look {
        return false;
    }
    let Some(look) = LookTiming::AfterMulligans.offer(state) else { return false };
    state.phase = Phase::Start;
    let payload = StartPayload { look: Some(look), ..Default::default() };
    StartTriggers(TurnProgress::new(state, payload)).wait(state);
    true
}

pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut triggers = StartPayload::default();
    for unit in &state.units {
        for card in crate::abilities_layer::active_cards(state, unit) {
        if card.start_turn_policy() == Some(StartTurnPolicy::AttackOrStepTowardClosestMinion) {
            triggers.order.push(StartTrigger::Unit(unit.id,card));
            continue;
        }
        if unit.controller != state.active_player { continue; }
        if card.start_turn_policy() == Some(StartTurnPolicy::TapNearbyEnemy) {
            if tooth_faeries_targets(state, unit).next().is_some() {
                triggers.order.push(StartTrigger::ToothFaeries {
                    source_id: unit.id,
                    card,
                    target_id: None,
                });
            }
        } else if card.start_turn_policy() == Some(StartTurnPolicy::PullNearbyEnemyOneStep) {
            if guile_sirens_targets(state, unit).next().is_some() {
                triggers.order.push(StartTrigger::GuileSirens {
                    source_id: unit.id,
                    card,
                    target_id: None,
                });
            }
        } else if matches!(
            card.start_turn_policy(), Some(StartTurnPolicy::PeekTopSiteOrSpellMayBottom)
        ) || matches!(card.turn_event(),Some(crate::generated_rule_permissions::TurnEvent::StartDrawIfEquipped{..})) || matches!(
            card.start_turn_policy(),
            Some(StartTurnPolicy::EachPlayerDrawPerFaerie | StartTurnPolicy::EachPlayerDiscardPerFaerie)
        ) || matches!(card.random_event(),Some(crate::generated_rule_permissions::RandomEvent::StartMutation{..})) || matches!(card.burst(),Some(crate::generated_rule_permissions::Burst::StartDamageOthers{..})) || crate::catalog::minion_drags::has_start_trigger(state, &Unit { card, ..*unit })
            || crate::random::has_start_teleport(card)
            || matches!(card.turn_event(), Some(crate::generated_rule_permissions::TurnEvent::StartMoveKillOtherMinions { .. }))
            || registry.start_of_turn(card).is_some()
            || !CARD_IR[card.0 as usize].start_of_turn.is_empty()
        {
            triggers.order.push(StartTrigger::Unit(unit.id, card));
        }
        }
    }
    crate::catalog::zone_choices::capture_start(state, |effect| {
        triggers.order.push(StartTrigger::Delayed(effect));
    });
    for site in state.sites.iter().flatten().copied() {
        if crate::catalog::site_triggers::start_prompt(state, site).is_some() {
            triggers.order.push(StartTrigger::SitePrompt(site.into()));
        }
        if crate::catalog::maelstrom::is_active(state, site) {
            triggers.order.push(StartTrigger::Maelstrom { site: site.into() });
        }
        if site.controller == state.active_player
            && !site.is_rubble
            && let Some(StartTurnPolicy::WinWithGuests { guests }) = site.card.start_turn_policy()
            && guests_present(state, site, guests)
        {
            triggers.order.push(StartTrigger::WinAtSite(site.into()));
        }
    }
    for &artifact in &state.artifacts {
        if matches!(artifact.card.start_turn_policy(), Some(StartTurnPolicy::MaySacrificeSelfAndOtherArtifactDraw { .. }))
            && let Some(bearer) = artifact.carried_by
            && state.artifact_controller(&artifact) == Some(state.active_player)
            && !state.artifact_silenced_by_acid_rain(&artifact)
        {
            triggers.order.push(StartTrigger::Exchange { artifact_id: artifact.id, bearer });
        }
        if let Some(site) = crate::artifact_life::granted_upkeep(state, artifact) {
            triggers.order.push(StartTrigger::GrantedUpkeep { artifact_id: artifact.id, site, grant:artifact.card });
        }
    }
    for aura in &state.auras {
        if crate::ecs::forms::aura_controller(state, aura) == state.active_player {
            if crate::turn::aura::combat_shield_active(state, aura) {
                triggers.order.push(StartTrigger::DispelAura { aura_id: aura.id });
            } else if aura.card.erupts_at_turn_start()
                && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
            {
                triggers.order.push(StartTrigger::RiteOfEruption { aura_id: aura.id });
            } else if crate::catalog::sites_auras::is_ablaze_or_drowning_aura(aura.card)
                && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
            {
                triggers.order.push(StartTrigger::AblazeOrDrowning { aura_id: aura.id });
            }
        }
    }
    let ready = triggers.complete_declarations();
    let triggers = StartTriggers(TurnProgress::new(state, triggers));
    if ready {
        resolve::<TRACE, R>(state, triggers, registry, trace);
    } else {
        triggers.wait(state);
    }
}

fn guests_present(state: &GameState, site: Site, guests: [CardId; 2]) -> bool {
    !state.site_is_silenced(site.sq) && guests.into_iter().all(|guest| {
        state.units.iter().any(|unit| {
            unit.card == guest
                && !unit.marked_for_death
                && unit.death_request.is_none()
                && geometry::locations(state, unit)
                    .any(|at| at.sq == site.sq && at.region != Region::Void)
        })
    })
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state
        .start_triggers
        .as_ref()
        .expect("pending start triggers");
    if player != pending.player(state.active_player) {
        return Err("waiting for the other player");
    }
    let payload = pending.0.payload();
    match (&payload.discard, payload.look, action) {
        (None, None, Action::ChooseArtifactPayment { source_id, other_id }) => {
            use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
            let choice = Choice::Reply(action);
            if !pending.0.offers(player).is_some_and(|offers| offers.contains(&choice)) {
                return Err("invalid artifact payment");
            }
            let payment = if let Some(other) = other_id {
                let source = state.artifacts.iter().find(|a| a.id == source_id)
                    .ok_or("missing payment source")?;
                let Some(StartTurnPolicy::MaySacrificeSelfAndOtherArtifactDraw { count }) = source.card.start_turn_policy() else {
                    return Err("invalid payment source");
                };
                if other == source_id || source.carried_by.is_none()
                    || state.artifact_controller(source) != Some(player)
                    || !state.artifacts.iter().any(|a| a.id == other && a.carried_by == source.carried_by)
                {
                    return Err("invalid artifact payment");
                }
                Some((other, count))
            } else { None };
            let mut pending = *state.start_triggers.take().unwrap();
            assert!(pending.0.accept(player, choice));
            if let Some((other, count)) = payment {
                // The frame binds both occurrences. Re-find the second after compaction.
                for id in [source_id, other] {
                    let slot = state.artifacts.iter().position(|a| a.id == id).expect("bound payment");
                    remove_artifact_at(state, slot, ArtifactDestination::Cemetery, ArtifactOrder::KeepOrder)
                        .expect("artifact payment");
                }
                crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Spellbook, count.into(), trace);
                if let Some(window) = Window::pending(state) {
                    pending.0.resume();
                    pending.0 = pending.0.suspend(state, window);
                    state.start_triggers = Some(Box::new(pending));
                    return Ok(());
                }
                check_state_based_with::<TRACE, R>(state, registry, trace);
                if state.death_flow.is_some() {
                    pending.wait_for_deaths(state);
                    return Ok(());
                }
            }
            resolve::<TRACE, R>(state, pending, registry, trace);
        }
        (Some(discard), _, Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } })
            if discard.valid(state, hand_idx) =>
        {
            let pending = state.start_triggers.as_mut().unwrap();
            if !pending.0.accept(player, Choice::Discard(hand_idx)) {
                return Err("illegal start-of-turn choice");
            }
            let mut pending = *state.start_triggers.take().unwrap();
            let payload = pending.0.payload_mut();
            let discard = payload.discard.as_mut().unwrap();
            discard.picks[player as usize].push(hand_idx);
            if discard.advance::<TRACE>(state, trace) {
                payload.discard = None;
                resolve::<TRACE, R>(state, pending, registry, trace);
            } else {
                pending.wait(state);
            }
        }
        (None, None, Action::OrderStartTrigger { .. } | Action::OrderStartSiteTrigger { .. }
            | Action::OrderStartTargetedTrigger { .. } | Action::OrderStartArtifactTrigger { .. }
            | Action::OrderStartAuraTrigger { .. }) => {
            let choice = match action {
                Action::OrderStartTrigger { unit_id } => Choice::Start(unit_id),
                Action::OrderStartSiteTrigger { sq } => Choice::StartSite(sq),
                Action::OrderStartArtifactTrigger { artifact_id } => Choice::StartArtifact(artifact_id),
                Action::OrderStartAuraTrigger { aura_id } => Choice::StartAura(aura_id),
                Action::OrderStartTargetedTrigger { source_id, target_id } => {
                    Choice::StartTarget { source_id, target_id }
                }
                _ => unreachable!(),
            };
            if !payload.order.remaining().iter().any(|trigger| trigger.bind(state, choice).is_some()) {
                return Err("invalid turn trigger");
            }
            let pending = state.start_triggers.as_mut().unwrap();
            if !pending.0.accept(player, choice) {
                return Err("invalid turn trigger");
            }
            let mut pending = *state.start_triggers.take().unwrap();
            let payload = pending.0.payload_mut();
            payload.order
                .choose_bound(|trigger| trigger.bind(state, choice))
                .expect("validated start trigger");
            if payload.complete_declarations() {
                resolve::<TRACE, R>(state, pending, registry, trace);
            } else {
                pending.wait(state);
            }
        }
        (None, Some(looking), Action::ChooseDeck { .. } | Action::ChooseBottom { .. }) => {
            respond_to_look::<TRACE, R>(state, player, looking, action, registry, trace)?;
        }
        (None, None, Action::ChooseDestination { dest })
            if payload.lure_step.as_ref().is_some_and(|lure| lure.steps.contains(&dest)) =>
        {
            use crate::generated_rule_permissions::TurnEvent;
            let step = payload.lure_step.as_ref().unwrap();
            let mut tail = crate::movement::forced::Tail::TurnStart;
            let mut tap_slot = None;
            if let Some((card, origin)) = step.sweep {
                let slot = state.unit_index(step.target_id).ok_or("missing mover")?;
                let unit = &state.units[slot];
                let Some(TurnEvent::StartMoveKillOtherMinions { tap, diagonal }) = card.turn_event() else {
                    return Err("invalid start movement");
                };
                if !unit.is_alive() || unit.is_disabled() || unit.silenced
                    || unit.sq != origin.sq || unit.region != origin.region
                    || !crate::hooks::permanents::start_of_turn::destinations(state, unit, diagonal).contains(&dest) {
                    return Err("invalid start destination");
                }
                tap_slot = tap.then_some(slot);
                tail = crate::movement::forced::Tail::KillOthersOnArrival { mover: unit.id, dest };
            }
            let choice = Choice::Reply(action);
            let pending = state.start_triggers.as_mut().expect("pending lure step");
            if !pending.0.accept(player, choice) {
                return Err("illegal Guile Sirens step");
            }
            let mut pending = *state.start_triggers.take().unwrap();
            if let Some(slot) = tap_slot { state.units[slot].tapped = true; }
            let lure = pending.0.payload_mut().lure_step.take().expect("pending lure step");
            if let Some(leg) = crate::movement::forced::Leg::along(state, lure.target_id, &[dest]).map(crate::movement::forced::Leg::lure) {
                state.start_triggers = Some(Box::new(pending));
                crate::movement::forced::ForcedMovement::new(
                    state.active_player,
                    [leg],
                    tail,
                )
                .run::<TRACE, R>(state, registry, trace);
            } else {
                resolve::<TRACE, R>(state, pending, registry, trace);
            }
        }
        _ => return Err("illegal start-of-turn choice"),
    }
    Ok(())
}

fn respond_to_look<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, mut look: DeckLook, action: Action, registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let seat = &mut state.players[player as usize];
    let valid = match (look.seen, action) {
        (None, Action::ChooseDeck { deck }) => deck.is_none_or(|deck| seat.deck_top(deck).is_some()),
        (Some((deck, card)), Action::ChooseBottom { .. }) => seat.deck_top(deck) == Some(card),
        _ => false,
    };
    let pending = state.start_triggers.as_mut().expect("pending deck look");
    if !valid || !pending.0.accept(player, Choice::Reply(action)) {
        return Err("illegal deck look");
    }
    let mut pending = *state.start_triggers.take().unwrap();
    if let Action::ChooseDeck { deck: Some(deck) } = action {
        let card = seat.peek_deck_top(deck).expect("validated deck");
        look.seen = Some((deck, card));
        pending.0.payload_mut().look = Some(look);
        pending.wait(state);
        return Ok(());
    }
    if let (Some((deck, _)), Action::ChooseBottom { bottom: true }) = (look.seen, action) {
        seat.put_deck_top_on_bottom(deck);
    }
    match look.timing {
        LookTiming::AfterMulligans => {
            pending.0.finish();
            crate::engine::begin_first_turn::<TRACE, R>(state, registry, trace);
        }
        LookTiming::StartTrigger => {
            pending.0.payload_mut().look = None;
            resolve::<TRACE, R>(state, pending, registry, trace);
        }
    }
    Ok(())
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut pending: StartTriggers,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    pending.0.resume();
    while state.phase != Phase::Over {
        let Some(trigger) = pending.0.payload_mut().order.next_declared() else {
            break;
        };
        let (uid, card, target_unit) = match trigger {
            StartTrigger::Unit(uid, card) => (uid, card, None),
            StartTrigger::ToothFaeries { source_id, card, target_id }
            | StartTrigger::GuileSirens { source_id, card, target_id } => (source_id, card, target_id),
            StartTrigger::SitePrompt(source) => {
                let Some(site) = source.find(state) else { continue };
                let Some(prompt) = crate::catalog::site_triggers::start_prompt(state, site) else {
                    continue;
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: site.card,
                        controller: site.controller,
                        hook_kind: HookKind::StartOfTurn,
                    });
                }
                crate::catalog::site_triggers::open_prompt(state, prompt);
                pending.0 = pending.0.suspend(state, Window::pending(state).expect("start site choice"));
                state.start_triggers = Some(Box::new(pending));
                return;
            }
            StartTrigger::Maelstrom { site: source } => {
                let Some(site) = source.find(state).filter(|site| crate::catalog::maelstrom::is_active(state, *site)) else {
                    continue;
                };
                crate::catalog::maelstrom::start::<TRACE>(state, site, trace);
                let Some(next) = pending.suspend_if_pending(state) else { return };
                pending = next;
                continue;
            }
            StartTrigger::Delayed(effect) => {
                crate::catalog::zone_choices::start_trigger::<TRACE>(state, effect, trace);
                let Some(next) = pending.suspend_if_pending(state) else { return };
                pending = next;
                continue;
            }
            StartTrigger::Exchange { artifact_id: source_id, bearer } => {
                if !state.artifacts.iter().any(|a| a.id == source_id && a.carried_by == Some(bearer)
                    && state.artifact_controller(a) == Some(state.active_player)) {
                    continue;
                }
                let offer = |other_id| Choice::Reply(Action::ChooseArtifactPayment { source_id, other_id });
                let mut choices = smallvec::smallvec![offer(None)];
                for a in &state.artifacts {
                    if a.carried_by == Some(bearer) && a.id != source_id {
                        choices.push(offer(Some(a.id)));
                    }
                }
                if choices.len() == 1 { continue; }
                pending.0 = pending.0.ask(state, state.active_player, choices);
                state.start_triggers = Some(Box::new(pending));
                return;
            }
            StartTrigger::GrantedUpkeep { site, grant, .. } => {
                crate::artifact_life::resolve_upkeep::<TRACE>(state, site, grant, trace);
                continue;
            }
            StartTrigger::DispelAura { aura_id } => {
                let Some(aura) = state.auras.iter().find(|aura| aura.id == aura_id) else {
                    continue;
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: aura.card,
                        controller: state.active_player,
                        hook_kind: HookKind::StartOfTurn,
                    });
                }
                crate::turn::aura::remove(state, aura_id);
                check_state_based_with::<TRACE, R>(state, registry, trace);
                if state.death_flow.is_some() {
                    pending.wait_for_deaths(state);
                    return;
                }
                continue;
            }
            StartTrigger::RiteOfEruption { aura_id } => {
                crate::turn::aura::rite_of_eruption::<TRACE, R>(state, aura_id, registry, trace);
                let Some(next) = pending.settle::<TRACE, R>(state, registry, trace) else { return };
                pending = next;
                continue;
            }
            StartTrigger::AblazeOrDrowning { aura_id } => {
                crate::catalog::sites_auras::resolve_ablaze_or_drowning::<TRACE, R>(
                    state, aura_id, registry, trace,
                );
                let Some(next) = pending.settle::<TRACE, R>(state, registry, trace) else { return };
                pending = next;
                continue;
            }
            StartTrigger::WinAtSite(source) => {
                let Some(site) = source.find(state).filter(|site| !site.is_rubble) else {
                    continue;
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: site.card,
                        controller: state.active_player,
                        hook_kind: HookKind::StartOfTurn,
                    });
                }
                state.winner = Some(state.active_player);
                state.phase = Phase::Over;
                pending.0.finish();
                return;
            }
        };
        let Some(unit) = state.unit_index(uid).map(|index| state.units[index]) else {
            continue;
        };
        let ctx = EffectCtx {
            source_card: card,
            source_unit: Some(uid),
            controller: state.active_player,
            sq: unit.sq,
            region: unit.region,
            target_unit,
            target_sq: None,
        };
        if let Some(crate::generated_rule_permissions::TurnEvent::StartMoveKillOtherMinions { tap, diagonal }) = card.turn_event() {
            if unit.is_disabled() || unit.silenced || !unit.is_alive() { continue; }
            trace_trigger::<TRACE>(trace, &ctx);
            let steps = crate::hooks::permanents::start_of_turn::destinations(state, &unit, diagonal);
            if steps.is_empty() {
                if tap { let i = state.unit_index(uid).unwrap(); state.units[i].tapped = true; }
                continue;
            }
            let origin = crate::grid::Loc { sq: unit.sq, region: unit.region };
            pending.0.payload_mut().lure_step = Some(LureStep { sweep: Some((card, origin)), target_id: uid, steps });
            pending.wait(state);
            return;
        }
        match card.start_turn_policy() {
            _ if matches!(card.random_event(),Some(crate::generated_rule_permissions::RandomEvent::StartMutation{..})) => {
                trace_trigger::<TRACE>(trace, &ctx);
                crate::random::mutate_at_random(state, ctx);
            }
            Some(StartTurnPolicy::TapNearbyEnemy) => {
                if unit.card == card
                    && let Some(target) = target_unit
                    && tooth_faeries_targets(state, &unit).any(|candidate| candidate == target)
                    && let Some(index) = state.unit_index(target)
                {
                    trace_trigger::<TRACE>(trace, &ctx);
                    if !crate::effects::consume_ward(&mut state.units[index]) {
                        state.units[index].tapped = true;
                    }
                }
            }
            _ if card.start_turn_policy() == Some(StartTurnPolicy::PullNearbyEnemyOneStep) => {
                if let Some(target) = target_unit
                    && guile_sirens_targets(state, &unit).any(|candidate| candidate == target)
                    && let Some(index) = state.unit_index(target)
                {
                    trace_trigger::<TRACE>(trace, &ctx);
                    if crate::effects::consume_ward(&mut state.units[index]) {
                        continue;
                    }
                    let steps: smallvec::SmallVec<[crate::grid::Loc; 4]> =
                        crate::casting::reactions::closer_steps(state, &state.units[index], &unit)
                            .into_iter()
                            .filter(|loc| loc.region == state.units[index].region)
                            .collect();
                    if steps.len() == 1 {
                        if let Some(leg) = crate::movement::forced::Leg::along(state, target, &[steps[0]])
                            .map(crate::movement::forced::Leg::lure)
                        {
                            state.start_triggers = Some(Box::new(pending));
                            crate::movement::forced::ForcedMovement::new(
                                state.active_player,
                                [leg],
                                crate::movement::forced::Tail::TurnStart,
                            )
                            .run::<TRACE, R>(state, registry, trace);
                            return;
                        }
                    } else if steps.len() > 1 {
                        pending.0.payload_mut().lure_step = Some(LureStep {
                            sweep: None,
                            target_id: target,
                            steps,
                        });
                        pending.wait(state);
                        return;
                    }
                }
            }
            _ if matches!(card.burst(),Some(crate::generated_rule_permissions::Burst::StartDamageOthers{..})) => crate::catalog::area_effects::hellstar_start::<TRACE, R>(state, &ctx, registry, trace),
            Some(StartTurnPolicy::PeekTopSiteOrSpellMayBottom) => {
                if let Some(look) = LookTiming::StartTrigger.offer(state) {
                    trace_trigger::<TRACE>(trace, &ctx);
                    pending.0.payload_mut().look = Some(look);
                    pending.wait(state);
                    return;
                }
            }
            _ if matches!(card.turn_event(),Some(crate::generated_rule_permissions::TurnEvent::StartDrawIfEquipped{..})) => {
                trace_trigger::<TRACE>(trace, &ctx);
                crate::catalog::minion_modifiers::start_of_turn_bedivere(state, uid, card, state.active_player);
            }
            _ if card.start_turn_policy() == Some(StartTurnPolicy::EachPlayerDrawPerFaerie) => {
                trace_trigger::<TRACE>(trace, &ctx);
                crate::resolution::draw::both_spellbooks::<TRACE>(state, card, count_faeries(state), trace);
            }
            _ if card.start_turn_policy() == Some(StartTurnPolicy::EachPlayerDiscardPerFaerie) => {
                trace_trigger::<TRACE>(trace, &ctx);
                let mut discard = SpellDiscards::new(state, card, count_faeries(state));
                if !discard.advance::<TRACE>(state, trace) {
                    pending.0.payload_mut().discard = Some(discard);
                    pending.wait(state);
                    return;
                }
            }
            _ if crate::catalog::minion_drags::is_start_card(card) => {
                crate::catalog::minion_drags::start_of_turn::<TRACE, R>(state, &ctx, registry, trace);
            }
            _ if card.start_turn_policy() == Some(StartTurnPolicy::AttackOrStepTowardClosestMinion) && unit.is_alive() && !unit.is_disabled() && !unit.silenced => {
                trace_trigger::<TRACE>(trace,&EffectCtx{controller:unit.controller,..ctx});
                let steps = hunt::<TRACE,R>(state,unit,registry,trace);
                if steps.len()>1 {
                    pending.0.payload_mut().lure_step=Some(LureStep{sweep:None,target_id:uid,steps});
                    let choices=pending.choices(state).collect();
                    pending.0=pending.0.ask(state,unit.controller,choices);
                    state.start_triggers=Some(Box::new(pending));
                    return;
                }
                if let Some(&step)=steps.first()
                    && let Some(leg)=crate::movement::forced::Leg::along(state,uid,&[step]) {
                    state.start_triggers=Some(Box::new(pending));
                    crate::movement::forced::ForcedMovement::new(unit.controller,[leg],crate::movement::forced::Tail::TurnStart)
                        .run::<TRACE,R>(state,registry,trace);
                    return;
                }
            }
            _ if crate::random::has_start_teleport(card) => {
                trace_trigger::<TRACE>(trace, &ctx);
                crate::random::teleport_at_random::<TRACE, R>(state, ctx, registry, trace);
            }
            _ => {
                state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(uid), None);
                crate::ecs::program::dispatch_hook::<TRACE>(
                    state, &ctx, HookKind::StartOfTurn, registry.start_of_turn(card),
                    CARD_IR[card.0 as usize].start_of_turn, trace,
                );
            }
        }
        let Some(next) = pending.settle::<TRACE, R>(state, registry, trace) else { return };
        pending = next;
    }
    if state.phase != Phase::Over {
        pending.0.finish();
        state.phase = Phase::Start;
        if state.turn == 1 {
            let mut opening = Vec::new();
            crate::actions::offer_home_sites(state, state.active_player, &mut opening);
            if opening.is_empty() {
                state.phase = Phase::Main;
            }
        }
    }
}

// Sample minions, not paths or occupied squares. If none is in range,
// compare actual reachable distances before asking the controller to step.
fn hunt<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    unit: Unit,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> smallvec::SmallVec<[crate::grid::Loc; 4]> {
    use crate::grid::Loc;
    use crate::movement::shortest_path;
    let start = Loc {
        sq: unit.sq,
        region: unit.region,
    };
    let terrain = state.terrain_masks();
    let mut attacks = Vec::new();
    let mut best = u8::MAX;
    let mut steps = smallvec::SmallVec::new();
    for target in state
        .units
        .iter()
        .filter(|t| !t.is_avatar && t.id != unit.id && t.is_alive())
    {
        let mut eligible = false;
        for at in geometry::locations(state, target) {
            if !crate::combat::attack_permitted(state, &unit, at, target, true) {
                continue;
            }
            eligible = true;
            if start == at {
                attacks.push((target.id, None));
                break;
            }
            if let Some(path) = shortest_path(state, &unit, at) {
                attacks.push((target.id, Some(path)));
                break;
            }
        }
        if !eligible || !attacks.is_empty() {
            continue;
        }
        if let Some(distance) =
            crate::casting::reactions::distance(state, &unit, target, terrain, start)
            && distance <= best
        {
            if distance < best {
                steps.clear();
                best = distance
            }
            for step in crate::casting::reactions::closer_steps(state, &unit, target) {
                if !steps.contains(&step) {
                    steps.push(step)
                }
            }
        }
    }
    if attacks.is_empty() {
        return steps;
    }
    let prey: smallvec::SmallVec<[u16; 8]> = attacks.into_iter().map(|(target, _)| target).collect();
    let ctx = EffectCtx {
        source_card: unit.card,
        source_unit: Some(unit.id),
        controller: unit.controller,
        sq: unit.sq,
        region: unit.region,
        target_unit: None,
        target_sq: None,
    };
    if let Some(target) = crate::random::determine(state, unit.controller, &prey, crate::random::Continuation::Hunt(ctx)) {
        hunt_down::<TRACE, R>(state, unit, target, registry, trace);
    }
    smallvec::SmallVec::new()
}

/// Attack the chosen minion, from where the hunter is if it can.
pub(crate) fn hunt_down<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    unit: Unit,
    target: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    use crate::grid::Loc;
    use crate::movement::{Walk, shortest_path};
    let Some(prey) = state.live_unit(target) else { return };
    let start = Loc { sq: unit.sq, region: unit.region };
    let mut path = None;
    for at in geometry::locations(state, &prey) {
        if !crate::combat::attack_permitted(state, &unit, at, &prey, true) {
            continue;
        }
        if start == at {
            crate::combat::hunt_attack::<TRACE, R>(state, unit.id, target, registry, trace);
            return;
        }
        path = shortest_path(state, &unit, at);
        if path.is_some() {
            break;
        }
    }
    let Some(path) = path else { return };
    let dest = path.destination().expect("non-empty path to prey");
    crate::engine::MoveAttack::hunt(Walk::new(unit.id, path), dest, target)
        .resume::<TRACE, R>(state, registry, trace);
}

fn trace_trigger<const TRACE: bool>(trace: &mut Vec<TraceHit>, ctx: &EffectCtx) {
    if TRACE {
        trace.push(TraceHit {
            card: ctx.source_card,
            controller: ctx.controller,
            hook_kind: HookKind::StartOfTurn,
        });
    }
}

fn count_faeries(state: &GameState) -> usize {
    state
        .units
        .iter()
        .filter(|unit| !unit.is_avatar && state.effective_minion_types(unit) & FAERIE_MINION_TYPE != 0)
        .count()
}

pub(crate) fn resume_after_movement<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(pending) = state.start_triggers.take() {
        pending.after_child::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId, action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut pending = state
        .start_triggers
        .take()
        .expect("suspended start-of-turn triggers");
    assert!(pending.0.accept(player, Choice::Reply(action)), "validated turn reply");
    pending.0.resume();
    pending.after_child::<TRACE, R>(state, registry, trace);
}

impl StartTriggers {
    pub(crate) fn after_child<const TRACE: bool, R: ScriptRegistry>(
        mut self: Box<Self>, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if state.death_flow.is_none() && let Some(window) = Window::pending(state) {
            self.0 = self.0.suspend(state, window);
            state.start_triggers = Some(self);
            return;
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            self.wait_for_deaths(state);
        } else {
            resolve::<TRACE, R>(state, *self, registry, trace);
        }
    }
}
