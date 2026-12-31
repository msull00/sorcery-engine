//! Frame-backed Deathrite declaration and resolution.

use crate::resolution::death::{Continuation, DeathWave};
use crate::ecs::driver::{Driver, DriverError, DriverIds};
use crate::ecs::frame::FrameId;
use crate::ecs::world::Player;
use crate::random::{Continuation as RandomContinuation, RandomChoice};
use crate::state::PlayerId;
use crate::engine::Action;
use crate::resolution::death::DeathTrigger;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct DeathFrames {
    driver: Driver<Payload, Choice, ()>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    settlement: Option<FrameId>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
enum Payload {
    Combat(Continuation),
    Movement(Continuation),
    DrawCompletion(Continuation),
    Pact(Continuation),
    Program(Continuation),
    Turn(Continuation),
    Collection(Continuation),
    SiteEffect(Continuation),
    Magic(Continuation),
    SummonEntries(Continuation),
    Projectile(crate::combat::projectile::ProjectileFlow),
    Settlement,
    Wave(Box<DeathWave>),
    Draw(Option<Box<crate::resolution::draw::DrawFlow>>),
    Random(RandomContinuation),
    Response(Window),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(untagged))]
enum Choice {
    Unit(u16),
    Kill { source_id: u16, victim_id: u16 },
    Artifact { artifact_id: u16, victim_id: u16 },
    Site { sq: u8, victim_id: u16 },
    Random(RandomChoice),
    Reply(Action),
}

impl Choice {
    fn from_order(action: Action) -> Self {
        match action {
            Action::OrderDeathrite { unit_id } => Self::Unit(unit_id),
            Action::OrderKillTrigger { source_id, victim_id } => Self::Kill { source_id, victim_id },
            Action::OrderArtifactDeathTrigger { artifact_id, victim_id } => Self::Artifact { artifact_id, victim_id },
            Action::OrderSiteDeathTrigger { sq, victim_id } => Self::Site { sq, victim_id },
            Action::ChoosePayment { .. } | Action::ChooseKillDraw { .. } => Self::Reply(action),
            _ => unreachable!("validated death order"),
        }
    }
}

use crate::ecs::interrupt::Window;

fn player(id: PlayerId) -> Player {
    id.try_into()
        .expect("death driver receives a valid game player")
}

impl DeathFrames {
    pub fn new(ids: DriverIds) -> Self {
        Self {
            driver: Driver::from_ids(ids),
            settlement: None,
        }
    }

    pub fn ids(&self) -> DriverIds {
        self.driver.ids()
    }

    pub fn sync_ids(&mut self, latest: DriverIds) {
        self.driver.sync_ids(latest);
    }

    pub fn wait_for_response(&mut self, window: Window, state: &crate::state::GameState) {
        let chooser = state.action_seat();
        let choices = crate::actions::expand_actions_without_hooks(state, state.action_player());
        let parent = self.driver.top().expect("interrupted death wave");
        let child = self.driver.push(Some(parent), Payload::Response(window))
            .expect("ready death wave");
        self.driver.ask(child, player(chooser), choices.into_iter().map(Choice::Reply).collect())
            .expect("child response domain");
    }

    pub fn response_window(&self) -> Option<Window> {
        match self.driver.top_payload() {
            Some(Payload::Response(window)) => Some(*window),
            _ => None,
        }
    }

    pub fn accept_response(&mut self, seat: PlayerId, action: Action) {
        let id = self.driver.decision().expect("validated response").id();
        self.driver.respond(id, player(seat), &Choice::Reply(action)).expect("validated child action");
    }

    pub fn interrupt_finished(&mut self) {
        let child = self.driver.top().expect("interrupt frame");
        assert!(matches!(
            self.driver.payload_mut(child),
            Ok(Payload::Response(_) | Payload::Draw(None) | Payload::Random(_))
        ));
        self.finish(child);
    }

    pub fn wait_for_draw(
        &mut self, draw: Box<crate::resolution::draw::DrawFlow>, chooser: PlayerId, choices: smallvec::SmallVec<[u16; 4]>,
    ) {
        let top = self.driver.top().expect("interrupted death wave");
        let choices = choices.into_iter().map(Choice::Unit).collect();
        let child = if let Ok(Payload::Draw(slot @ None)) = self.driver.payload_mut(top) {
            *slot = Some(draw);
            top
        } else {
            self.driver
                .push(Some(top), Payload::Draw(Some(draw)))
                .expect("ready death wave")
        };
        self.driver
            .ask_choices(child, player(chooser), choices)
            .expect("draw decision");
    }

    pub fn draw(&self) -> Option<&crate::resolution::draw::DrawFlow> {
        match self.driver.top_payload() {
            Some(Payload::Draw(Some(draw))) => Some(draw),
            _ => None,
        }
    }

    pub fn draw_mut(&mut self) -> Option<&mut crate::resolution::draw::DrawFlow> {
        match self.driver.decision_payload_mut()? {
            Payload::Draw(draw) => draw.as_deref_mut(),
            _ => None,
        }
    }

    pub fn has_ready_draw(&self) -> bool {
        matches!(self.driver.top_payload(), Some(Payload::Draw(None)))
    }

    pub fn take_draw(
        &mut self,
        player_id: PlayerId,
        unit_id: u16,
    ) -> Result<Box<crate::resolution::draw::DrawFlow>, &'static str> {
        let decision = self.driver.decision().ok_or("choose a strongest minion")?;
        let child = self
            .driver
            .respond(decision.id(), player(player_id), &Choice::Unit(unit_id))
            .map_err(|_| "choose a strongest minion")?;
        let Ok(Payload::Draw(slot)) = self.driver.payload_mut(child) else {
            unreachable!("accepted draw decision");
        };
        Ok(slot.take().expect("draw payload belongs to the decision"))
    }

    pub fn wait_for_random(
        &mut self,
        chooser: PlayerId,
        continuation: RandomContinuation,
        choices: smallvec::SmallVec<[RandomChoice; 4]>,
    ) {
        let top = self.driver.top().expect("interrupted death wave");
        let payload = Payload::Random(continuation);
        let child = if let Ok(slot @ Payload::Random(_)) = self.driver.payload_mut(top) {
            *slot = payload;
            top
        } else {
            self.driver
                .push(Some(top), payload)
                .expect("ready death wave")
        };
        self.driver
            .ask_choices(
                child,
                player(chooser),
                choices.into_iter().map(Choice::Random).collect(),
            )
            .expect("sampled random decision");
    }

    pub fn has_random_slot(&self) -> bool {
        matches!(self.driver.top_payload(), Some(Payload::Random(_)))
    }

    pub fn random(&self) -> Option<RandomContinuation> {
        self.driver.decision()?;
        match self.driver.top_payload() {
            Some(Payload::Random(continuation)) => Some(*continuation),
            _ => None,
        }
    }

    pub fn random_offers(&self, seat: PlayerId) -> impl Iterator<Item = RandomChoice> + '_ {
        self.offers(seat).iter().filter_map(|choice| match choice {
            Choice::Random(choice) => Some(*choice),
            Choice::Unit(_) | Choice::Kill { .. } | Choice::Artifact { .. } | Choice::Site { .. } | Choice::Reply(_) => None,
        })
    }

    pub fn take_random(
        &mut self,
        seat: PlayerId,
        choice: RandomChoice,
    ) -> Result<RandomContinuation, &'static str> {
        let invalid = "invalid random outcome choice";
        let continuation = self.random().ok_or(invalid)?;
        let decision = self.driver.decision().ok_or(invalid)?;
        self.driver
            .respond(
                decision.id(),
                seat.try_into().map_err(|_| invalid)?,
                &Choice::Random(choice),
            )
            .map_err(|_| invalid)?;
        Ok(continuation)
    }

    pub fn push(&mut self, wave: DeathWave) {
        self.driver
            .push(self.driver.top(), Payload::Wave(Box::new(wave)))
            .expect("ready death parent and available frame ID");
    }

    /// An arrival can ask for a decision before the first death wave.
    /// Its reply can itself start a move, strike or another nested event.
    pub fn callback_owner(&self) -> Option<FrameId> {
        self.driver.nearest_frame(|payload| matches!(payload, Payload::Wave(_) | Payload::Settlement))
    }

    pub fn is_empty(&self) -> bool {
        self.driver.top() == self.settlement
    }

    pub fn has_caller(&self) -> bool {
        self.settlement.is_some() && !matches!(self.driver.root_payload(), Some(Payload::Settlement))
    }

    pub fn settlement_id(&self) -> Option<FrameId> {
        self.settlement
    }

    pub fn start_settlement(&mut self) {
        self.settlement = Some(self.driver.push(None, Payload::Settlement)
            .expect("new root settlement"));
    }

    pub fn start_collection(&mut self, continuation: crate::collection::ElderRuins) {
        let caller = self
            .driver
            .push(
                None,
                Payload::Collection(Continuation::ElderRuins(continuation)),
            )
            .expect("new Collection caller");
        let settlement = self
            .driver
            .push(Some(caller), Payload::Settlement)
            .expect("Collection caller begins settlement");
        self.settlement = Some(settlement);
    }

    pub fn suspend_caller(
        &mut self,
        caller: FrameId,
        settlement: FrameId,
        continuation: Continuation,
    ) {
        assert!(!self.has_caller(), "death settlement already has a caller");
        if self.settlement.is_none() {
            self.driver
                .adopt_caller(settlement, Payload::Settlement)
                .expect("settlement with a live wave");
        }
        let payload = match continuation {
            Continuation::MoveAttack(_) | Continuation::Walk(_) | Continuation::Blink
            | Continuation::MovementSpellAfterFire(_) | Continuation::Wave(_)
            | Continuation::TeleportArrivals(_)
            | Continuation::WaterTeleport(_) | Continuation::RackExpansion
            | Continuation::ForcedMovement(_) => Payload::Movement(continuation),
            Continuation::DeclaredDraw(_) => Payload::DrawCompletion(continuation),
            Continuation::AfterTurn | Continuation::AdvanceTurn | Continuation::StartTurn => Payload::Turn(continuation),
            Continuation::Combat(_) => Payload::Combat(continuation),
            Continuation::Pact(_) => Payload::Pact(continuation),
            Continuation::Program(_) => Payload::Program(continuation),
            Continuation::ElderRuins(_) => Payload::Collection(continuation),
            Continuation::SiteSacrifice { .. } | Continuation::SiteGenesis(_) => Payload::SiteEffect(continuation),
            Continuation::MagicFinalZone(_) | Continuation::Detonate(_) => Payload::Magic(continuation),
            Continuation::SummonEntries(_) => Payload::SummonEntries(continuation),
            Continuation::AuraExpiry(_) => Payload::SiteEffect(continuation),
            Continuation::StartTriggers(_) | Continuation::EndTriggers(_) => {
                Payload::Turn(continuation)
            }
            Continuation::Projectile { flow, .. } => Payload::Projectile(flow),
        };
        self.driver
            .adopt_caller(caller, payload)
            .expect("suspended settlement caller");
        self.settlement = Some(settlement);
    }

    pub fn logical_caller(&self) -> Option<&Continuation> {
        match self.driver.root_payload() {
            Some(
                Payload::Combat(continuation)
                | Payload::Movement(continuation)
                | Payload::DrawCompletion(continuation)
                | Payload::Pact(continuation)
                | Payload::Program(continuation)
                | Payload::Collection(continuation)
                | Payload::SiteEffect(continuation)
                | Payload::Magic(continuation)
                | Payload::SummonEntries(continuation)
                | Payload::Turn(continuation),
            ) => Some(continuation),
            _ => None,
        }
    }

    pub fn projectile(&self) -> Option<&crate::combat::projectile::ProjectileFlow> {
        match self.driver.root_payload() {
            Some(Payload::Projectile(flow)) => Some(flow),
            _ => None,
        }
    }

    pub fn return_to_caller(&mut self) -> Option<(FrameId, Continuation)> {
        let settlement = self.settlement.take()?;
        self.finish(settlement);
        let caller = self.driver.top()?;
        let (_, payload) = self
            .driver
            .finish_with_payload(caller, ())
            .expect("returned settlement caller");
        let step = match payload {
            Payload::Combat(continuation)
            | Payload::Movement(continuation)
            | Payload::DrawCompletion(continuation)
            | Payload::Pact(continuation)
            | Payload::Program(continuation)
            | Payload::Collection(continuation)
            | Payload::SiteEffect(continuation)
            | Payload::Magic(continuation)
            | Payload::SummonEntries(continuation) => continuation,
            Payload::Turn(Continuation::StartTriggers(pending)) => {
                Continuation::StartTriggers(Box::new(pending.restore(caller)))
            }
            Payload::Turn(Continuation::EndTriggers(pending)) => {
                Continuation::EndTriggers(Box::new(pending.restore(caller)))
            }
            Payload::Turn(step @ (Continuation::AfterTurn | Continuation::AdvanceTurn | Continuation::StartTurn)) => step,
            Payload::Projectile(flow) => Continuation::Projectile { id: caller, flow },
            _ => unreachable!("settlement caller payload"),
        };
        Some((caller, step))
    }

    pub fn chooser(&self) -> Option<PlayerId> {
        self.driver
            .decision()
            .map(|decision| decision.player().into())
    }

    fn offers(&self, seat: PlayerId) -> &[Choice] {
        let Ok(seat) = Player::try_from(seat) else {
            return &[];
        };
        self.driver
            .decision()
            .map_or(&[], |decision| decision.offers(seat))
    }

    pub fn unit_offers(&self, seat: PlayerId) -> impl Iterator<Item = u16> + '_ {
        self.offers(seat).iter().filter_map(|choice| match choice {
            Choice::Unit(id) => Some(*id),
            Choice::Random(_) | Choice::Kill { .. } | Choice::Artifact { .. } | Choice::Site { .. } | Choice::Reply(_) => None,
        })
    }

    pub fn order_offers(&self, seat: PlayerId) -> impl Iterator<Item = Action> + '_ {
        self.offers(seat).iter().filter_map(|choice| match *choice {
            Choice::Unit(unit_id) => Some(Action::OrderDeathrite { unit_id }),
            Choice::Kill { source_id, victim_id } => Some(Action::OrderKillTrigger { source_id, victim_id }),
            Choice::Artifact { artifact_id, victim_id } => Some(Action::OrderArtifactDeathTrigger { artifact_id, victim_id }),
            Choice::Site { sq, victim_id } => Some(Action::OrderSiteDeathTrigger { sq, victim_id }),
            Choice::Reply(action) => Some(action),
            Choice::Random(_) => None,
        })
    }

    pub fn choose(&mut self, seat: PlayerId, action: Action) -> Result<(), &'static str> {
        let decision = self
            .driver
            .decision()
            .ok_or("waiting for the other player")?;
        let seat = Player::try_from(seat).map_err(|_| "waiting for the other player")?;
        let frame = self
            .driver
            .respond(decision.id(), seat, &Choice::from_order(action))
            .map_err(|error| match error {
                DriverError::WrongPlayer => "waiting for the other player",
                DriverError::IllegalChoice => "invalid turn trigger",
                _ => panic!("invalid death frame response: {error:?}"),
            })?;
        let Payload::Wave(wave) = self
            .driver
            .payload_mut(frame)
            .expect("responded frame is ready")
        else {
            unreachable!("only a wave can publish Deathrite choices");
        };
        let queue = &mut wave.orders[usize::from(u8::from(seat))];
        if let Action::ChoosePayment { pay } = action {
            let access = queue.declared_mut().iter_mut()
                .find_map(DeathTrigger::pending_collection_access)
                .expect("declared collection access");
            *access = Some(pay);
            return Ok(());
        }
        if let Action::ChooseKillDraw { draw, .. } = action {
            // The driver validated the seat and both occurrence IDs before mutation.
            if draw {
                let Some(DeathTrigger::AttackDraw { optional, .. }) = queue.first_declared_mut() else {
                    unreachable!("only the current kill trigger offers a draw")
                };
                *optional = false;
            } else {
                queue.next_declared();
            }
            return Ok(());
        }
        queue.choose(|trigger| trigger.action() == action)
            .expect("the declared occurrence came from this queue");
        Ok(())
    }

    pub fn next(&mut self, state: &crate::state::GameState) -> WaveStep {
        let active = state.active_player;
        let frame = self.driver.top().expect("nonempty death stack");
        let Payload::Wave(wave) = self.driver.payload_mut(frame).expect("ready death frame") else {
            unreachable!("only wave frames select a Deathrite");
        };
        for queue in &mut wave.orders {
            queue.complete_if_forced();
        }
        for seat in crate::turn::order::storyline_order(active) {
            let queue = &wave.orders[usize::from(seat)];
            if queue.remaining().len() > 1 {
                let choices = queue
                    .remaining()
                    .iter()
                    .map(|trigger| Choice::from_order(trigger.action()))
                    .collect();
                self.driver
                    .ask_choices(frame, player(seat), choices)
                    .expect("nonempty death decision");
                return WaveStep::Waiting;
            }
        }
        // The Geistwood can grant a collection banishment as a Deathrite.
        // Finish all declarations before the first Deathrite resolves.
        for seat in crate::turn::order::storyline_order(active) {
            for trigger in wave.orders[usize::from(seat)].declared_mut() {
                let Some(access) = trigger.pending_collection_access() else { continue };
                let cost = crate::collection::access_cost(state);
                *access = crate::catalog::minion_turn_choices::forced_access(state, seat, cost);
                if access.is_none() {
                    let choices = [true, false].into_iter()
                        .map(|pay| Choice::Reply(Action::ChoosePayment { pay })).collect();
                    self.driver.ask_choices(frame, player(seat), choices).expect("pay or decline");
                    return WaveStep::Waiting;
                }
            }
        }
        for seat in crate::turn::order::storyline_order(active) {
            let queue = &mut wave.orders[usize::from(seat)];
            if let Some(DeathTrigger::AttackDraw { source, victim_id, optional: true, .. }) = queue.first_declared_mut() {
                let choices = [true, false].into_iter().map(|draw| Choice::Reply(Action::ChooseKillDraw {
                    source_id: source.id, victim_id: *victim_id, draw,
                })).collect();
                self.driver.ask_choices(frame, player(seat), choices).expect("draw or decline");
                return WaveStep::Waiting;
            }
            if let Some(unit) = queue.next_declared() {
                return WaveStep::Fire(unit);
            }
        }
        self.finish(frame);
        WaveStep::Drained
    }

    fn finish(&mut self, frame: FrameId) {
        self.driver
            .finish_and_resume(frame)
            .expect("completed death wave returns to its parent");
    }
}

pub(crate) enum WaveStep {
    Waiting,
    Fire(DeathTrigger),
    Drained,
}
