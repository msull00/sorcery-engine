mod site_banishment;
use crate::hooks::permanents::artifact_end_of_turn::{attachment_choices, attach};
use crate::artifact_life::{Egg, Liability};
use crate::cards::{CardId, CardType};
use crate::ecs::lifecycle::{ArtifactDestination, ArtifactOrder, remove_artifact_at};
use crate::ecs::turn::{Choice, TurnProgress};
use crate::ecs::interrupt::Window;
use crate::effects::{EffectCtx, EffectOp, HookKind, OpTarget, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with, finish_end_turn};
use crate::generated_effects::CARD_IR;
use crate::state::{GameState, Phase, PlayerId};
use crate::turn::order::TriggerOrder;

fn unit_end_handler(card: crate::cards::CardId) -> Option<crate::effects::HookFn> {
    match card.end_turn_policy()? {
        EndTurnPolicy::ClaimUnoccupiedSite => Some(occupy_uncontested_site),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndTurnPolicy {
    ClaimUnoccupiedSite,
    MayBurrow,
    UntapIfCastNonFireSpell,
    ReturnToOwnerHand,
    DelayedDestroyTarget,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum ExtraEndTrigger {
    CursedIron(u16, u16),
    ThinIce(crate::ecs::site_genesis::Occurrence),
    DefilerSpire(crate::ecs::site_genesis::Occurrence),
    SiteAura(u16),
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Trigger {
    source_id: u16,
    card: CardId,
    artifact: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    delayed_death: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    extra: Option<ExtraEndTrigger>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(transparent))]
pub(crate) struct EndTriggers(TurnProgress<EndPayload>);

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct EndPayload {
    orders: [TriggerOrder<Trigger, 4>; 2],
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    aura: Option<AuraFollowUp>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    banish_from: Option<u16>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    burrow_from: Option<(u16, CardId)>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    attach_from: Option<u16>,
    /// Red Rock of Ravannis while its controller picks between equally near steps.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pull: Option<Box<Pull>>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Pull {
    rock: u16,
    card: CardId,
    controller: PlayerId,
    /// The artifact whose step is being chosen.
    item: u16,
    chosen: Vec<(u16, u8)>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum AuraFollowUp {
    ChooseVictim(u16),
    CheckDeath { aura_id: u16, unit_id: u16 },
    Step(u16),
    Unvisited(u16, PlayerId),
    West(u16),
    Age(u16),
}

impl EndTriggers {
    pub(crate) fn validate_reply(&self, window: Window, player: PlayerId, action: Action) -> bool {
        self.0.validate_reply(window, player, action)
    }

    fn wait_for_deaths(self, state: &mut GameState) {
        if let Some(flow) = &mut state.death_flow && flow.has_caller() {
            assert!(flow.outer_turn.is_none(), "one turn boundary per settlement");
            flow.outer_turn = Some(crate::resolution::death::OuterTurn::End(Box::new(self)));
            return;
        }
        let (owner, payload) = self.0.detach();
        crate::resolution::death::attach_caller(
            state, Some(owner), crate::resolution::death::Continuation::EndTriggers(Box::new(Self(payload))),
        );
    }

    pub(crate) fn restore(self, id: crate::ecs::frame::FrameId) -> Self {
        Self(self.0.restore(id))
    }

    pub(crate) fn source_for(&self, state: &GameState, seat: PlayerId, reply: Action) -> Option<CardId> {
        if let Some((_, card)) = self.0.payload().burrow_from {
            return self.0.offers(seat)?.contains(&Choice::Reply(reply)).then_some(card);
        }
        if let Some(pull) = &self.0.payload().pull {
            return self.0.offers(seat)?.contains(&Choice::Reply(reply)).then_some(pull.card);
        }
        let id = match self.0.payload().aura? {
            AuraFollowUp::Step(id) | AuraFollowUp::Unvisited(id, _) | AuraFollowUp::ChooseVictim(id) => id,
            AuraFollowUp::Age(_) | AuraFollowUp::West(_) | AuraFollowUp::CheckDeath { .. } => return None,
        };
        if !self.0.offers(seat)?.iter().any(|choice| choice.action() == reply) {
            return None;
        }
        state.auras.iter().find(|a| a.id == id).map(|a| a.card)
    }

    pub(crate) fn player(&self, active: PlayerId) -> Option<PlayerId> {
        self.0.chooser().or_else(|| {
            if self.0.payload().banish_from.is_some() || matches!(self.0.payload().aura, Some(AuraFollowUp::Step(_) | AuraFollowUp::ChooseVictim(_))) {
                return Some(active);
            }
            crate::turn::order::storyline_order(active)
                .into_iter()
                .find(|&player| self.0.payload().orders[player as usize].remaining().len() > 1)
        })
    }

    fn choices(&self, state: &GameState, player: PlayerId) -> smallvec::SmallVec<[Choice; 4]> {
        if let Some((id, _)) = self.0.payload().burrow_from {
            return burrow_on_dry_land(state, player, id);
        }
        if let Some(id) = self.0.payload().attach_from { return attachment_choices(state, id); }
        if let Some(pull) = &self.0.payload().pull {
            return next_pull(state, pull.rock, &pull.chosen).map(|(_, steps)| steps).unwrap_or_default();
        }
        if let Some(id)=self.0.payload().banish_from {
            return site_banishment::choices(state,id);
        }
        if let Some(AuraFollowUp::ChooseVictim(id)) = self.0.payload().aura {
            return crate::catalog::site_modifiers::ranked_victims(state, id).into_iter()
                .map(|unit_id| Choice::Reply(Action::ChooseUnit { unit_id })).collect();
        }
        if let Some(AuraFollowUp::Unvisited(id, _)) = self.0.payload().aura {
            return crate::catalog::site_modifiers::unvisited_steps(state, id).into_iter()
                .map(|dest| Choice::AuraStep(Some(dest))).collect();
        }
        if let Some(AuraFollowUp::Step(id)) = self.0.payload().aura {
            return crate::turn::aura::steps(state, id).into_iter()
                .map(|dest| Choice::AuraStep(Some(dest)))
                .chain(std::iter::once(Choice::AuraStep(None)))
                .collect();
        }
        self.0.payload().orders[player as usize].remaining().iter()
            .map(|trigger| Choice::End(trigger.source_id)).collect()
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if let Some(choices) = self.0.offers(player) {
            out.extend(choices.iter().copied().map(Choice::action));
        } else if self.player(state.active_player) == Some(player) {
            out.extend(self.choices(state, player).into_iter().map(Choice::action));
        }
    }

    fn wait(mut self, state: &mut GameState, player: PlayerId) {
        let choices = self.choices(state, player);
        self.0 = self.0.ask(state, player, choices);
        state.end_triggers = Some(Box::new(self));
    }
}

pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    state.minion_conditions.proceed_to_end_phase = false;
    state.minion_conditions.in_end_phase = true;
    let mut triggers = EndPayload {
        orders: std::array::from_fn(|_| TriggerOrder::default()),
        aura: None,
        banish_from: None,
        burrow_from: None,
        attach_from: None,
        pull: None,
    };
    let active = state.active_player;
    for unit in &state.units {
        for card in crate::abilities_layer::active_cards(state, unit) {
        let triggers_at_end = match card.end_turn_policy() {
            _ if matches!(card.random_event(),Some(crate::generated_rule_permissions::RandomEvent::EndDiscardNearbyAvatars{..})) => true,
            _ if matches!(card.turn_event(),Some(crate::generated_rule_permissions::TurnEvent::EndDieUnlessAttacked{..})) => true,
            Some(EndTurnPolicy::MayBurrow) => true,
            Some(EndTurnPolicy::UntapIfCastNonFireSpell) => {
                state.non_fire_casts[usize::from(active)]
            }
            _ if crate::catalog::minion_entry::triggers_at_end(card) => true,
            _ => card.end_site_removal().is_some() || unit_end_handler(card).is_some()
                || registry.native_end_of_turn(card).is_some()
                || registry.end_of_turn(card).is_some()
                || !CARD_IR[card.0 as usize].end_of_turn.is_empty()
                || crate::catalog::minion_turn_choices::has_end_trigger(card)
                || crate::catalog::unit_projectiles::has_end_trigger(card)
                || crate::catalog::minion_triggers::has_end_trigger(card)
                || crate::catalog::minion_drags::has_end_trigger(card)
                || crate::catalog::minion_flights::has_end_trigger(card)
                || crate::catalog::permanent_actions::has_unit_end_trigger(card),
        };
        if unit.controller == active && triggers_at_end {
            triggers.orders[active as usize].push(Trigger {
                source_id: unit.id,
                card,
                artifact: false,
                delayed_death: None,
                extra: None,
            });
        }
        }
    }
    for artifact in &state.artifacts {
        let omphalos = crate::casting::permanent::omphalos_elements(artifact.card) != 0;
        let private_draw = omphalos && state.artifact_controller(artifact) == Some(active);
        let untap = artifact_untap(artifact.card).is_some()
            && !state.artifact_silenced_by_acid_rain(artifact)
            && state.artifact_controller(artifact) == Some(active);
        let doomsday = crate::catalog::doomsday::is_device(artifact.card)
            && !state.artifact_silenced_by_acid_rain(artifact);
        let egg = Egg::of(artifact.card).is_some() && !state.artifact_silenced_by_acid_rain(artifact);
        let liability_controller = Liability::of(artifact.card)
            .and_then(|rule| rule.scheduler(state, *artifact));
        let other_trigger = (private_draw
            || artifact.card.sentinel_trap_damage().is_some()
            || artifact.card.artifact_pull().is_some()
            || (artifact.carried_by.is_none() && matches!(artifact.card.turn_event(),
                Some(crate::generated_rule_permissions::TurnEvent::EndAttachIfAbandoned { .. })))
            || registry.artifact_end_of_every_turn(artifact.card).is_some()
            || crate::catalog::permanent_actions::has_end_trigger(artifact.card))
            && !state.artifact_silenced_by_acid_rain(artifact);
        if doomsday || egg || other_trigger || untap || liability_controller.is_some() {
            let controller = liability_controller.or_else(|| state.artifact_controller(artifact))
                .unwrap_or(if egg { artifact.owner } else { active });
            triggers.orders[controller as usize].push(Trigger {
                source_id: artifact.id,
                card: artifact.card,
                artifact: true,
                delayed_death: None,
                extra: None,
            });
        }
    }
    for aura in &state.auras {
        if crate::generated_cards::aura_duration(aura.card).is_some()
            && crate::turn::aura::active(state, aura, active)
        {
            triggers.orders[active as usize].push(Trigger {
                source_id: aura.id,
                card: aura.card,
                artifact: false,
                delayed_death: None,
                extra: None,
            });
        }
        if let Some(trigger) = aura.card.site_aura_end_trigger()
            && !crate::ecs::forms::aura_abilities_suppressed(state, aura)
            && (trigger.timing == crate::catalog::site_modifiers::AuraEndTiming::EveryTurn
                || crate::ecs::forms::aura_controller(state, aura) == active)
        {
            let owner = crate::ecs::forms::aura_controller(state, aura);
            triggers.orders[owner as usize].push(Trigger {
                source_id: aura.id,
                card: aura.card,
                artifact: false,
                delayed_death: None,
                extra: Some(ExtraEndTrigger::SiteAura(aura.id)),
            });
        }
    }
    for (aura, bearer_id) in crate::catalog::sites_auras::cursed_iron_end_hits(state) {
        triggers.orders[active as usize].push(Trigger {
            source_id: aura.id,
            card: aura.card,
            artifact: false,
            delayed_death: None,
            extra: Some(ExtraEndTrigger::CursedIron(aura.id, bearer_id)),
        });
    }
    let has_defiler_spire = state.sites.iter().flatten().any(|site| {
        site.card.grants_evil_occupancy_life_loss()
            && crate::catalog::sites_auras::site_active(state, site)
    });
    for &site in state.sites.iter().flatten() {
        if site.controller != active || !crate::catalog::sites_auras::site_active(state, &site) {
            continue;
        }
        if site.card.submerges_minions_at_turn_end() {
            triggers.orders[active as usize].push(Trigger {
                source_id: u16::from(site.sq),
                card: site.card,
                artifact: false,
                delayed_death: None,
                extra: Some(ExtraEndTrigger::ThinIce(site.into())),
            });
        }
        if has_defiler_spire
            && state.units.iter().any(|unit| {
                !unit.is_avatar
                    && state.treats_as_evil(unit, active)
                    && crate::ecs::geometry::locations(state, unit)
                        .any(|at| at.region != crate::grid::Region::Void && at.sq == site.sq)
            })
        {
            triggers.orders[active as usize].push(Trigger {
                source_id: u16::from(site.sq),
                card: site.card,
                artifact: false,
                delayed_death: None,
                extra: Some(ExtraEndTrigger::DefilerSpire(site.into())),
            });
        }
    }
    for effect in &state.warps {
        if effect.card.end_turn_policy() == Some(EndTurnPolicy::DelayedDestroyTarget) && state.unit_index(effect.unit_id).is_some() {
            triggers.orders[effect.controller as usize].push(Trigger {
                source_id: effect.source_id,
                card: effect.card,
                artifact: false,
                delayed_death: Some(effect.unit_id),
                extra: None,
            });
        }
    }
    let triggers = EndTriggers(TurnProgress::new(state, triggers));
    advance::<TRACE, R>(state, triggers, registry, trace);
}

fn artifact_untap(card: CardId) -> Option<&'static [EffectOp]> {
    let ops = CARD_IR[card.0 as usize].end_of_turn;
    matches!(ops, [EffectOp::UntapUnit { target: OpTarget::AllAlliesInProximity { .. } }])
        .then_some(ops)
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state.end_triggers.as_ref().expect("pending end-of-turn triggers");
    let choice = match action {
        Action::OrderEndTrigger { source_id } => Choice::End(source_id),
        Action::ChooseBearer { .. } | Action::ChooseSquare { .. } | Action::ChooseUnit { .. } => Choice::Reply(action),
        Action::ChooseStep { .. } if pending.0.payload().burrow_from.is_some()
            || pending.0.payload().pull.is_some() => Choice::Reply(action),
        Action::ChooseStep { dest } => Choice::AuraStep(dest),
        _ => return Err("invalid end-of-turn choice"),
    };
    if pending.player(state.active_player) != Some(player) {
        return Err("waiting for the other player");
    }
    if !pending.choices(state, player).contains(&choice)
        || !state.end_triggers.as_mut().unwrap().0.accept_and_resume(player, choice)
    {
        return Err("invalid turn trigger");
    }
    let mut pending = state.end_triggers.take().unwrap();
    match choice {
        Choice::End(source_id) => {
            pending.0.payload_mut().orders[player as usize]
                .choose(|trigger| trigger.source_id == source_id)
                .expect("validated end trigger");
        }
        Choice::Reply(Action::ChooseUnit { unit_id }) => {
            let Some(AuraFollowUp::ChooseVictim(aura_id)) = pending.0.payload().aura else {
                unreachable!("validated aura victim");
            };
            pending.0.payload_mut().aura = Some(crate::catalog::site_modifiers::destroy_victim(
                state, aura_id, unit_id,
            ));
            pending.after_child::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        Choice::Reply(Action::ChooseBearer { artifact_id, unit_id }) => {
            pending.0.payload_mut().attach_from = None;
            attach(state, artifact_id, unit_id);
            pending.after_child::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        Choice::Reply(Action::ChooseSquare{sq}) => {
            pending.0.payload_mut().banish_from=None;
            if let Some(sq)=sq {
                site_banishment::resolve(state,sq);
                pending.after_child::<TRACE,R>(state,registry,trace);
                return Ok(());
            }
        }
        Choice::Reply(Action::ChooseStep { dest: Some(dest) }) if pending.0.payload().pull.is_some() => {
            let mut pull = pending.0.payload_mut().pull.take().expect("validated pull");
            pull.chosen.push((pull.item, dest.sq));
            if let Some((item, steps)) = next_pull(state, pull.rock, &pull.chosen) {
                pull.item = item;
                pending.0.payload_mut().pull = Some(pull);
                pending.0 = pending.0.ask(state, player, steps);
                state.end_triggers = Some(pending);
                return Ok(());
            }
            finish_pull::<TRACE, R>(state, pull.rock, pull.card, pull.controller, &pull.chosen, registry, trace);
            pending.after_child::<TRACE, R>(state, registry, trace);
            return Ok(());
        }
        Choice::Reply(Action::ChooseStep { dest }) => {
            let (id, _) = pending.0.payload_mut().burrow_from.take().expect("validated burrow");
            if dest.is_some() {
                crate::effects::burrow_minion(state, player, id);
                pending.after_child::<TRACE, R>(state, registry, trace);
                return Ok(());
            }
        }
        Choice::AuraStep(dest) => {
            if let Some(AuraFollowUp::Unvisited(id, _)) = pending.0.payload().aura {
                pending.0.payload_mut().aura = None;
                let dest = dest.expect("mandatory step validated");
                let index = state.auras.iter().position(|a| a.id == id).expect("validated aura");
                let aura = state.auras[index];
                let to = crate::grid::bit(dest.sq);
                state.site_modifiers.record_aura_shift(&aura, to);
                if aura.animation.is_some() {
                    crate::turn::aura::step::<TRACE, R>(state, id, dest, registry, trace);
                } else {
                    state.auras[index].sq_mask = to;
                    state.refresh_ongoing_effects();
                }
                pending.after_child::<TRACE, R>(state, registry, trace);
                return Ok(());
            }
            let Some(AuraFollowUp::Step(id)) = pending.0.payload().aura else {
                unreachable!("validated aura choice");
            };
            pending.0.payload_mut().aura = Some(AuraFollowUp::Age(id));
            if let Some(dest) = dest {
                crate::turn::aura::step::<TRACE, R>(state, id, dest, registry, trace);
                pending.after_child::<TRACE, R>(state, registry, trace);
                return Ok(());
            }
        }
        _ => unreachable!("validated end-of-turn choice"),
    }
    advance::<TRACE, R>(state, *pending, registry, trace);
    Ok(())
}

pub(crate) fn advance<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mut pending: EndTriggers,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    pending.0.resume();
    for order in &mut pending.0.payload_mut().orders {
        order.complete_if_forced();
    }
    let active = state.active_player;
    loop {
        if state.phase == Phase::Over {
            return;
        }
        // A Treasure that just surfaced draws now, before the next trigger can ask for a choice.
        crate::catalog::permanent_actions::surfaced_treasures::<TRACE>(state, trace);
        if state.death_flow.is_none() && let Some(window) = Window::pending(state) {
            pending.0 = pending.0.suspend(state, window);
            state.end_triggers = Some(Box::new(pending));
            return;
        }
        if let Some(aura) = pending.0.payload_mut().aura.take() {
            match aura {
                AuraFollowUp::ChooseVictim(_) => {
                    pending.0.payload_mut().aura = Some(aura);
                    pending.wait(state, active);
                    return;
                }
                AuraFollowUp::CheckDeath { aura_id, unit_id } => {
                    // A replacement such as Ward can prevent even a chosen death.
                    if state.unit_index(unit_id).is_some() {
                        crate::turn::aura::remove(state, aura_id);
                    }
                    continue;
                }
                AuraFollowUp::Unvisited(id, owner) => {
                    if crate::catalog::site_modifiers::nothing_unvisited(state, id) {
                        crate::turn::aura::remove(state, id);
                        continue;
                    }
                    // An animated Wildfire that can't move stays, because a location remains.
                    if crate::catalog::site_modifiers::unvisited_steps(state, id).is_empty() {
                        continue;
                    }
                    pending.0.payload_mut().aura = Some(aura);
                    pending.wait(state, owner);
                    return;
                }
                AuraFollowUp::West(id) => {
                    crate::turn::aura::west_or_dispel::<TRACE, R>(state, id, registry, trace);
                }
                AuraFollowUp::Step(id) if !crate::turn::aura::steps(state, id).is_empty() => {
                    pending.0.payload_mut().aura = Some(aura);
                    pending.wait(state, active);
                    return;
                }
                AuraFollowUp::Step(id) | AuraFollowUp::Age(id) => crate::turn::aura::age(state, id),
            }
        } else {
            if let Some(player) = pending.player(active) {
                pending.wait(state, player);
                return;
            }
            let Some((controller, trigger)) = crate::turn::order::storyline_order(active).into_iter().find_map(|controller| {
                pending.0.payload_mut().orders[controller as usize].next_declared()
                    .map(|trigger| (controller, trigger))
            }) else {
                break;
            };
            if !trigger.artifact && trigger.card.def().cast_type() == CardType::Minion {
                crate::resting::mark(state,trigger.source_id);
            }
            if trigger.card.end_turn_policy() == Some(EndTurnPolicy::MayBurrow) {
                let choices = burrow_on_dry_land(state, controller, trigger.source_id);
                if choices.is_empty() {
                    continue;
                }
                record::<TRACE>(trace, trigger.card, controller);
                pending.0.payload_mut().burrow_from = Some((trigger.source_id, trigger.card));
                pending.0 = pending.0.ask(state, controller, choices);
                state.end_triggers = Some(Box::new(pending));
                return;
            }
            if trigger.card.end_site_removal().is_some() && trigger.delayed_death.is_none()
                && trigger.extra.is_none() && !trigger.artifact {
                if site_banishment::choices(state,trigger.source_id).len()>1 {
                    record::<TRACE>(trace,trigger.card,controller);
                    pending.0.payload_mut().banish_from=Some(trigger.source_id);
                    pending.wait(state,controller);
                    return;
                }
                continue;
            }
            if trigger.artifact && trigger.extra.is_none()
                && let Some((item, steps)) = next_pull(state, trigger.source_id, &[]) {
                pending.0.payload_mut().pull = Some(Box::new(Pull {
                    rock: trigger.source_id, card: trigger.card, controller, item, chosen: Vec::new(),
                }));
                pending.0 = pending.0.ask(state, controller, steps);
                state.end_triggers = Some(Box::new(pending));
                return;
            }
            if trigger.artifact && matches!(trigger.card.turn_event(),
                Some(crate::generated_rule_permissions::TurnEvent::EndAttachIfAbandoned { .. })) {
                let choices = attachment_choices(state, trigger.source_id);
                if choices.is_empty() { continue; }
                record::<TRACE>(trace, trigger.card, active);
                if let [Choice::Reply(Action::ChooseBearer { artifact_id, unit_id })] = choices.as_slice() {
                    attach(state, *artifact_id, *unit_id);
                } else {
                    pending.0.payload_mut().attach_from = Some(trigger.source_id);
                    pending.0 = pending.0.ask(state, active, choices);
                    state.end_triggers = Some(Box::new(pending));
                    return;
                }
            } else if trigger.card.def().card_type == CardType::Aura
                && trigger.delayed_death.is_none()
                && trigger.extra.is_none()
            {
                let aura = state.auras.iter().find(|aura| {
                    aura.id == trigger.source_id && crate::turn::aura::active(state, aura, controller)
                }).copied();
                if let Some(aura) = aura {
                    record::<TRACE>(trace, aura.card, controller);
                    use crate::turn::aura::{self as aura_turn, AfterEffect, Behavior, EndEffect};
                    if let Some(Behavior::EndTurn(effect, after)) = aura.card.aura_behavior() {
                        // Save the next instruction before random choice, prevention or entry can pause.
                        pending.0.payload_mut().aura = Some(match after {
                            AfterEffect::MayStep => AuraFollowUp::Step(aura.id),
                            AfterEffect::Finish => AuraFollowUp::Age(aura.id),
                        });
                        match effect {
                            EndEffect::DamageRandomUnitAtopSites(amount) => {
                                aura_turn::damage_random_unit_atop_sites::<TRACE, R>(
                                    amount, state, aura, controller, registry, trace,
                                );
                            }
                            EndEffect::SummonAtEachEmptyEnemySite(token) => {
                                aura_turn::summon_at_empty_enemy_sites::<TRACE, R>(
                                    token, state, aura, controller, registry, trace,
                                );
                            }
                        }
                    } else {
                        aura_turn::age(state, aura.id);
                    }
                }
            } else {
                resolve::<TRACE, R>(state, trigger, controller, registry, trace, &mut pending.0.payload_mut().aura);
            }
        }
        if state.death_flow.is_none() && let Some(window) = Window::pending(state) {
            pending.0 = pending.0.suspend(state, window);
            state.end_triggers = Some(Box::new(pending));
            return;
        }
        if state.death_flow.is_none() {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        if state.death_flow.is_some() {
            pending.wait_for_deaths(state);
            return;
        }
    }
    let (owner, _) = pending.0.detach();
    finish_end_turn::<TRACE, R>(state, Some(owner), registry, trace);
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId, action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut pending = state
        .end_triggers
        .take()
        .expect("suspended end-of-turn triggers");
    assert!(pending.0.accept(player, Choice::Reply(action)), "validated turn reply");
    pending.0.resume();
    pending.after_child::<TRACE, R>(state, registry, trace);
}

impl EndTriggers {
    pub(crate) fn after_child<const TRACE: bool, R: ScriptRegistry>(
        mut self: Box<Self>, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if state.death_flow.is_none() && let Some(window) = Window::pending(state) {
            self.0 = self.0.suspend(state, window);
            state.end_triggers = Some(self);
            return;
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            self.wait_for_deaths(state);
        } else {
            advance::<TRACE, R>(state, *self, registry, trace);
        }
    }
}

/// Red Rock of Ravannis, while its ability works.
fn pulling_rock(state: &GameState, id: u16) -> Option<(crate::state::Artifact, crate::generated_rule_permissions::ArtifactPull)> {
    let rock = state.artifacts.iter().find(|a| a.id == id).copied()?;
    (!state.artifact_silenced_by_acid_rain(&rock)).then_some(())?;
    Some((rock, rock.card.artifact_pull()?))
}

/// The next step its controller has to pick, and the artifact it is for.
fn next_pull(state: &GameState, rock: u16, chosen: &[(u16, u8)]) -> Option<(u16, smallvec::SmallVec<[Choice; 4]>)> {
    let (rock, rule) = pulling_rock(state, rock)?;
    crate::hooks::permanents::artifact_end_of_turn::next_pull_choice(state, &rock, rule, chosen)
}

fn finish_pull<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, rock: u16, card: CardId, controller: PlayerId, chosen: &[(u16, u8)],
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some((rock, rule)) = pulling_rock(state, rock) else { return };
    record::<TRACE>(trace, card, controller);
    crate::hooks::permanents::artifact_end_of_turn::pull_artifacts::<TRACE, R>(
        state, rock, rule, chosen, controller, registry, trace,
    );
}

fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    trigger: Trigger,
    controller: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    follow_up: &mut Option<AuraFollowUp>,
) {
    let Trigger {
        source_id,
        card,
        artifact, ..
    } = trigger;
    if let Some(extra) = trigger.extra {
        match extra {
            ExtraEndTrigger::CursedIron(aura_id, bearer_id) => {
                if let Some(aura) = state.auras.iter().find(|aura| aura.id == aura_id).copied() {
                    crate::catalog::sites_auras::apply_cursed_iron_damage::<TRACE, R>(
                        state, aura, bearer_id, registry, trace,
                    );
                }
            }
            ExtraEndTrigger::ThinIce(site) => {
                crate::catalog::sites_auras::thin_ice_end_of_turn::<TRACE>(state, site, trace);
            }
            ExtraEndTrigger::DefilerSpire(site) => {
                crate::catalog::sites_auras::defiler_spire_end_of_turn::<TRACE>(
                    state, site, controller, trace,
                );
            }
            ExtraEndTrigger::SiteAura(aura_id) => {
                if let Some(aura) = state.auras.iter().find(|aura| aura.id == aura_id).copied() {
                    *follow_up = crate::catalog::site_modifiers::resolve_aura_end_of_turn::<TRACE, R>(
                        state, aura, state.active_player, registry, trace,
                    );
                }
            }
        }
        return;
    }
    if let Some(id) = trigger.delayed_death {
        if let Some(index) = state.unit_index(id) {
            record::<TRACE>(trace, card, controller);
            state.units[index].request_destruction();
        }
        return;
    }
    if artifact {
        if let Some(liability) = Liability::of(card) {
            if let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == source_id).copied() {
                record::<TRACE>(trace, card, controller);
                liability.resolve(state, artifact, controller);
            }
            return;
        }
        if let Some(ops) = artifact_untap(card) {
            if let Some(source) = state.artifacts.iter().find(|source| source.id == source_id) {
                let ctx = EffectCtx {
                    source_card: card,
                    source_unit: None,
                    controller,
                    sq: source.sq,
                    region: source.region,
                    target_unit: None,
                    target_sq: None,
                };
                crate::ecs::execute_hook::<TRACE>(state, &ctx, ops, HookKind::EndOfTurn, trace);
            }
            return;
        }
        if let Some(egg) = Egg::of(card) {
            if let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == source_id).copied() {
                record::<TRACE>(trace, card, controller);
                egg.resolve(state, artifact);
            }
            return;
        }
        if crate::catalog::doomsday::is_device(card) {
            crate::catalog::doomsday::tick::<TRACE, R>(state, source_id, card, controller, registry, trace);
            return;
        }
        if crate::casting::permanent::omphalos_elements(card) != 0 {
            if state.artifacts.iter().any(|artifact| artifact.id == source_id
                && state.artifact_controller(artifact) == Some(controller)
                && !state.artifact_silenced_by_acid_rain(artifact))
            {
                record::<TRACE>(trace, card, controller);
                crate::resolution::draw::private::<TRACE>(state, controller, source_id, 1, trace);
            }
            return;
        }
        if crate::catalog::permanent_actions::end_of_turn::<TRACE>(state, source_id, card, controller, trace) {
            return;
        }
        if card.artifact_pull().is_some() && pulling_rock(state, source_id).is_some() {
            finish_pull::<TRACE, R>(state, source_id, card, controller, &[], registry, trace);
        } else if state.artifacts.iter().any(|a| a.id == source_id)
            && let Some(hook) = registry.artifact_end_of_every_turn(card)
        {
            record::<TRACE>(trace, card, controller);
            hook(state, source_id);
        } else if let Some(amount) = card.sentinel_trap_damage()
            && let Some(artifact) = state.artifacts.iter().find(|a| a.id == source_id).copied()
        {
            record::<TRACE>(trace, card, controller);
            crate::traps::damage::sentinel::<TRACE, R>(state, artifact, controller, amount, registry, trace);
        }
        return;
    }
    let Some(index) = state.unit_index(source_id) else {
        return;
    };
    let unit = state.units[index];
    if card.end_turn_policy() == Some(EndTurnPolicy::UntapIfCastNonFireSpell) {
        if unit.card == card && !unit.marked_for_death {
            record::<TRACE>(trace, card, controller);
            #[cfg(feature = "ecs-replay")]
            crate::ecs::snapshot::cast_route(card, "Native", "turn_end::resolve");
            state.untap_at(index);
        }
        return;
    }
    let ctx = EffectCtx {
        source_card: card,
        source_unit: Some(source_id),
        controller,
        sq: unit.sq,
        region: unit.region,
        target_unit: None,
        target_sq: None,
    };
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source_id), None);
    if crate::random::jest::<TRACE>(state, &ctx, trace) {
        return;
    }
    if crate::catalog::minion_entry::resolve_end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if let Some(crate::generated_rule_permissions::TurnEvent::EndDieUnlessAttacked{unless_fought})=card.turn_event() {
        record::<TRACE>(trace, card, controller);
        crate::catalog::minion_modifiers::end_of_turn_redcap(state, source_id,unless_fought);
        return;
    }
    if crate::catalog::minion_turn_choices::end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if crate::catalog::unit_projectiles::end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if crate::catalog::minion_triggers::end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if crate::catalog::minion_drags::end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if crate::catalog::minion_flights::end_of_turn::<TRACE, R>(state, &ctx, registry, trace) {
        return;
    }
    if crate::catalog::permanent_actions::unit_end_of_turn::<TRACE>(state, &ctx, trace) {
        return;
    }
    if let Some(rule) = registry.native_end_of_turn(card) {
        record::<TRACE>(trace, card, controller);
        rule.0.start::<TRACE, R>(state, &ctx, registry, trace);
        return;
    }
    if let Some(hook) = unit_end_handler(card)
        .or_else(|| registry.end_of_turn(card))
    {
        crate::ecs::program::dispatch_hook::<TRACE>(
            state, &ctx, HookKind::EndOfTurn, Some(hook), &[], trace,
        );
    } else if let [EffectOp::DealDamage { amount, target }] = CARD_IR[card.0 as usize].end_of_turn {
        record::<TRACE>(trace, card, controller);
        let hits = crate::effects::collect_targets(state, &ctx, *target);
        if !hits.is_empty() {
            crate::damage::scripted::start_effect::<TRACE, R>(
                state, ctx, hits.into_iter().map(|id| (id, *amount)),
                crate::damage::scripted::Return::EndTurnDamage(source_id), registry, trace,
            );
        }
    } else {
        crate::ecs::execute_hook::<TRACE>(
            state,
            &ctx,
            CARD_IR[card.0 as usize].end_of_turn,
            HookKind::EndOfTurn,
            trace,
        );
    }
}

fn record<const TRACE: bool>(trace: &mut Vec<TraceHit>, card: CardId, controller: PlayerId) {
    if TRACE {
        trace.push(TraceHit {
            card,
            controller,
            hook_kind: HookKind::EndOfTurn,
        });
    }
}

pub(crate) fn return_trinkets<const TRACE: bool>(
    state: &mut GameState,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let mut returned = false;
    let mut index = 0;
    while index < state.artifacts.len() {
        let artifact = state.artifacts[index];
        if artifact.card.end_turn_policy() == Some(EndTurnPolicy::ReturnToOwnerHand) && !state.artifact_silenced_by_acid_rain(&artifact) {
            let controller = state
                .artifact_controller(&artifact)
                .unwrap_or(artifact.owner);
            remove_artifact_at(state, index, ArtifactDestination::Hand, ArtifactOrder::KeepOrder)
                .expect("returning trinket must fit in its owner's hand");
            returned = true;
            if TRACE {
                trace.push(TraceHit {
                    card: artifact.card,
                    controller,
                    hook_kind: HookKind::AfterTurn,
                });
            }
        } else {
            index += 1;
        }
    }
    returned
}

// --- End of Turn ---

pub(crate) fn occupy_uncontested_site(state: &mut GameState, ctx: &EffectCtx) {
    let here = crate::grid::bit(ctx.sq);
    let enemy_here = state.units.iter().any(|u| {
        u.controller != ctx.controller && crate::ecs::geometry::occupied_squares(u) & here != 0
    });
    if enemy_here {
        return;
    }
    if let Some(Some(site)) = state.sites.get_mut(usize::from(ctx.sq))
    {
        site.give_to(ctx.controller);
    }
}

fn burrow_on_dry_land(state: &GameState, player: PlayerId, id: u16) -> smallvec::SmallVec<[Choice; 4]> {
    use crate::grid::{Loc, Region};
    let Some(index) = state.unit_index(id) else { return smallvec::SmallVec::new() };
    let unit = &state.units[index];
    if unit.is_disabled()
        || !crate::movement::subsurface::can_move_below(state, player, unit, Region::Underground)
    {
        return smallvec::SmallVec::new();
    }
    let below = Loc { sq: unit.sq, region: Region::Underground };
    smallvec::smallvec![
        Choice::Reply(Action::ChooseStep { dest: Some(below) }),
        Choice::Reply(Action::ChooseStep { dest: None }),
    ]
}
