use std::collections::VecDeque;

use smallvec::SmallVec;

use crate::cards::CardId;
use crate::resolution::declared_draw;
use crate::ecs::draw_frames::Choice;
use crate::ecs::prompt::PromptFrame;
use crate::effects::{CountedDraw, EffectCtx, EffectOp, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with, draw_one};
use crate::grid::{Loc, Region, adjacent_mask, bit};
use crate::state::{GameState, Phase, PlayerId};

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
enum DrawJob {
    Cards {
        player: PlayerId,
        deck: DeckChoice,
        remaining: usize,
    },
    DealtSpell { player: PlayerId, card: CardId },
    RevealForDamage {
        source: CardId,
        player: PlayerId,
        target: u16,
        remaining: usize,
        highest: i16,
    },
    Private {
        player: PlayerId,
        caster: u16,
        remaining: usize,
    },
    BothSpellbooks {
        source: CardId,
        remaining: usize,
    },
}

use crate::generated_rule_permissions::DrawEffect;

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Trigger {
    artifact_id: u16,
    source: CardId,
    controller: PlayerId,
    drawer: PlayerId,
}

impl Trigger {
    fn action(self) -> Action {
        Action::OrderDrawTrigger { artifact_id: self.artifact_id, drawer: self.drawer }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum FollowUp {
    Deck(crate::catalog::minion_turn_choices::AfterDraw),
    Effects { ctx: EffectCtx, ops: Vec<EffectOp> },
    Entry { id: u16 },
    SummonEntries(crate::summon::EntryBatch),
    Arrival { id: u16, loc: Loc },
    BlinkCemetery { owner: PlayerId, source: CardId },
    MagicZone(crate::unit_magic::FinalZone),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DrawFlow {
    jobs: SmallVec<[DrawJob; 1]>,
    triggers: SmallVec<[Trigger; 4]>,
    ordering: Option<[usize; 2]>,
    followups: VecDeque<FollowUp>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PendingDraw {
    flow: DrawFlow,
    prompt: Option<PromptFrame<(), u16>>,
}

impl PendingDraw {
    fn choices(&self) -> &[u16] {
        self.prompt
            .as_ref()
            .map_or(&[], |prompt| prompt.choices(prompt.chooser()))
    }

    pub(crate) fn has_staged_choices(&self) -> bool {
        self.flow.ordering.is_none() && self.prompt.as_ref().is_some_and(PromptFrame::is_local)
    }

    pub(crate) fn into_staged(self) -> (DrawFlow, PlayerId, SmallVec<[u16; 4]>) {
        let (player, (), choices) = self
            .prompt
            .expect("draw domain staged for the death driver")
            .into_local_domain();
        (self.flow, player, choices)
    }
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for PendingDraw {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.flow
            .serialize_with_prompt(self.prompt.as_ref(), serializer)
    }
}

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for DrawFlow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.serialize_with_prompt(None, serializer)
    }
}

impl DrawFlow {
    #[cfg(feature = "ecs-replay")]
    fn serialize_with_prompt<S: serde::Serializer>(
        &self,
        prompt: Option<&PromptFrame<(), u16>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let frame = prompt.and_then(PromptFrame::archived);
        let choices = prompt.map_or(&[][..], |prompt| prompt.choices(prompt.chooser()));
        let mut record =
            serializer.serialize_struct("DrawFlow", 4 + usize::from(frame.is_some()) + usize::from(self.ordering.is_some()))?;
        record.serialize_field("jobs", &self.jobs)?;
        record.serialize_field("triggers", &self.triggers)?;
        if let Some(ordering) = self.ordering {
            record.serialize_field("ordering", &ordering)?;
        }
        record.serialize_field("choices", choices)?;
        record.serialize_field("followups", &self.followups)?;
        if let Some(frame) = frame {
            record.serialize_field("frame", frame)?;
        }
        record.end()
    }

    pub(crate) fn player(&self, state: &GameState) -> PlayerId {
        crate::resolution::declared_draw::chains_player(state)
            .or_else(|| state.death_flow.as_ref()?.draw_player())
            .unwrap_or_else(|| {
                state
                    .draw_flow
                    .as_ref()
                    .and_then(|draw| draw.prompt.as_ref())
                    .map_or(state.active_player, PromptFrame::chooser)
            })
    }

    pub(crate) fn actions(&self, state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
        if self.ordering.is_some() {
            if let Some(draw) = &state.draw_flow && player == self.player(state) {
                out.extend(draw.choices().iter().map(|&i| self.triggers[i as usize].action()));
            }
            return;
        }
        if crate::resolution::declared_draw::chains_actions(state, player, out) {
            return;
        }
        if player == self.player(state) {
            if let Some(choices) = state
                .death_flow
                .as_ref()
                .and_then(|flow| flow.draw_choices(player))
            {
                out.extend(choices.map(|unit_id| Action::ChooseUnit { unit_id }));
            } else {
                out.extend(
                    state
                        .draw_flow
                        .iter()
                        .flat_map(|draw| draw.choices())
                        .map(|&unit_id| Action::ChooseUnit { unit_id }),
                );
            }
        }
    }
}

pub(crate) fn pending(state: &GameState) -> Option<&DrawFlow> {
    state
        .draw_flow
        .as_ref()
        .map(|draw| &draw.flow)
        .or_else(|| state.death_flow.as_ref()?.draw())
        .or_else(|| declared_draw::chains_draw(state))
}

fn pending_mut(state: &mut GameState) -> Option<&mut DrawFlow> {
    state
        .draw_flow
        .as_mut()
        .map(|draw| &mut draw.flow)
        .or_else(|| state.death_flow.as_mut()?.draw_mut())
        .or_else(|| state.declared_draw.as_mut()?.chains_draw_mut())
}

/// Pile choices for a mandatory draw. With neither pile available the
/// attempt must still reach the draw scheduler, which handles deck-out.
pub(crate) fn mandatory_decks(state: &GameState, player: PlayerId) -> impl Iterator<Item = DeckChoice> {
    let seat = &state.players[usize::from(player)];
    let atlas = !seat.atlas.is_empty() && !state.has_no_atlas(player);
    [
        (!seat.spellbook.is_empty() || !atlas).then_some(DeckChoice::Spellbook),
        atlas.then_some(DeckChoice::Atlas),
    ].into_iter().flatten()
}

pub(crate) fn cards<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    deck: DeckChoice,
    count: usize,
    trace: &mut Vec<TraceHit>,
) {
    if count == 0
        || state.phase == Phase::Over
        || (deck == DeckChoice::Atlas && state.has_no_atlas(player))
        || (deck == DeckChoice::Spellbook
            && crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player))
    {
        return;
    }
    if let Some(flow) = pending_mut(state) {
        flow.jobs.push(DrawJob::Cards {
            player,
            deck,
            remaining: count,
        });
        return;
    }
    if !state.artifacts.iter().any(|artifact| {
        artifact.card.draw_effect().is_some()
            && !state.artifact_silenced_by_acid_rain(artifact)
    }) {
        for i in 0..count {
            if i > 0 && deck == DeckChoice::Spellbook
                && crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player)
            {
                break;
            }
            if draw_or_lose(state, player, deck).is_none() {
                return;
            }
        }
        return;
    }
    let mut flow = DrawFlow::default();
    flow.jobs.push(DrawJob::Cards {
        player,
        deck,
        remaining: count,
    });
    advance::<TRACE>(state, flow, trace);
}

pub(crate) fn counted<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    rule: CountedDraw,
    trace: &mut Vec<TraceHit>,
) {
    use crate::ecs::geometry;
    let (deck, count) = match rule {
        CountedDraw::SpellPerAdjacentSiteCopy => {
            let adjacent = adjacent_mask(ctx.sq, state.edges_connected());
            let count = state
                .sites
                .iter()
                .flatten()
                .filter(|site| {
                    adjacent & bit(site.sq) != 0 && !site.is_rubble && site.card == ctx.source_card
                })
                .count();
            (DeckChoice::Spellbook, count)
        }
        CountedDraw::SpellPerVoidMinion => {
            let void = 1 << Region::Void as u8;
            let count = state
                .units
                .iter()
                .filter(|unit| {
                    !unit.is_avatar
                        && geometry::locations(state, unit)
                            .any(|at| geometry::regions_at(state, at) & void != 0)
                })
                .count();
            (DeckChoice::Spellbook, count)
        }
        CountedDraw::SitesWhenBehind(count) => {
            let own = state.site_owner_mask(ctx.controller).count_ones();
            let opposing = state.site_owner_mask(1 - ctx.controller).count_ones();
            (DeckChoice::Atlas, if own < opposing { usize::from(count) } else { 0 })
        }
    };
    cards::<TRACE>(state, ctx.controller, deck, count, trace);
}

/// The whole deal is public, including cards waiting behind draw triggers.
pub(crate) fn dealt_spells(state: &GameState) -> impl Iterator<Item = CardId> + '_ {
    pending(state).into_iter().flat_map(|flow| flow.jobs.iter()).filter_map(|job| {
        if let DrawJob::DealtSpell { card, .. } = job { Some(*card) } else { None }
    })
}

pub(crate) fn draw_dealt<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    cards: impl IntoIterator<Item = CardId>,
    trace: &mut Vec<TraceHit>,
) {
    let jobs = cards.into_iter().map(|card| DrawJob::DealtSpell { player, card });
    if let Some(flow) = pending_mut(state) {
        flow.jobs.extend(jobs);
    } else {
        let mut flow = DrawFlow::default();
        flow.jobs.extend(jobs);
        advance::<TRACE>(state, flow, trace);
    }
}

fn draw_or_lose(state: &mut GameState, player: PlayerId, deck: DeckChoice) -> Option<CardId> {
    let card = draw_one(state, player, deck);
    if card.is_none() {
        state.phase = Phase::Over;
        state.winner = Some(1 - player);
        state.decked_out = true;
    }
    card
}

/// Keep the maximum cost with the unfinished draw, including across trigger decisions.
pub(crate) fn reveal_for_damage<const TRACE: bool>(
    state: &mut GameState,
    source: CardId,
    player: PlayerId,
    target: u16,
    remaining: usize,
    trace: &mut Vec<TraceHit>,
) {
    enqueue::<TRACE>(
        state,
        DrawJob::RevealForDamage { source, player, target, remaining, highest: 0 },
        trace,
    );
}

pub(crate) fn private<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    caster: u16,
    remaining: usize,
    trace: &mut Vec<TraceHit>,
) {
    if remaining == 0 || state.phase == Phase::Over {
        return;
    }
    enqueue::<TRACE>(state, DrawJob::Private { player, caster, remaining }, trace);
}

fn enqueue<const TRACE: bool>(state: &mut GameState, job: DrawJob, trace: &mut Vec<TraceHit>) {
    if let Some(flow) = pending_mut(state) {
        flow.jobs.push(job);
    } else {
        let mut flow = DrawFlow::default();
        flow.jobs.push(job);
        advance::<TRACE>(state, flow, trace);
    }
}

pub(crate) fn both_spellbooks<const TRACE: bool>(
    state: &mut GameState,
    source: CardId,
    count: usize,
    trace: &mut Vec<TraceHit>,
) {
    if count == 0 || state.phase == Phase::Over {
        return;
    }
    if let Some(flow) = pending_mut(state) {
        flow.jobs.push(DrawJob::BothSpellbooks {
            source,
            remaining: count,
        });
        return;
    }
    let mut flow = DrawFlow::default();
    flow.jobs.push(DrawJob::BothSpellbooks {
        source,
        remaining: count,
    });
    advance::<TRACE>(state, flow, trace);
}

pub(crate) fn defer(state: &mut GameState, followup: FollowUp) {
    pending_mut(state)
        .expect("suspended draw")
        .followups
        .push_back(followup);
}

fn add_triggers(state: &GameState, flow: &mut DrawFlow, drawer: PlayerId) {
    let avatar = state.avatar_of(drawer);
    // order_triggers stably groups controllers after all drawers contribute.
    for artifact in &state.artifacts {
        let Some(effect) = artifact.card.draw_effect() else { continue };
        let triggered = match effect {
            DrawEffect::TapStrongest {..} => true,
            DrawEffect::NearbyLifeLoss {..} => avatar.is_some_and(|u| {
                u.region == artifact.region && crate::grid::nearby_mask(artifact.sq, state.edges_connected())
                    & crate::ecs::geometry::occupied_squares(u) != 0
            }),
        };
        if triggered && !state.artifact_silenced_by_acid_rain(artifact) {
            flow.triggers.push(Trigger {
                artifact_id: artifact.id,
                source: artifact.card,
                controller: state.artifact_controller(artifact).unwrap_or(artifact.owner),
                drawer,
            });
        }
    }
}

// The non-active player declares and resolves first. Identical
// sources of the same effect on independent drawers commute.
fn order_triggers(state: &mut GameState, flow: &mut DrawFlow) -> bool {
    if flow.triggers.len() < 2 { return false; }
    let active = state.active_player;
    if flow.ordering.is_none() {
        flow.triggers.sort_by_key(|t| t.controller == active);
    }
    let declared = flow.ordering.unwrap_or_default();
    for player in crate::turn::order::storyline_order(active) {
        let indices: SmallVec<[u16; 4]> = flow.triggers.iter().enumerate()
            .filter(|(_, t)| t.controller == player)
            .skip(declared[player as usize]).map(|(i, _)| i as u16).collect();
        let Some(&first) = indices.first() else { continue };
        let source = flow.triggers[first as usize];
        if indices.iter().all(|&i| {
            let t = flow.triggers[i as usize];
            t.source == source.source
        }) { continue; }
        flow.ordering = Some(declared);
        let prompt = Some(PromptFrame::open(state, player, (), indices));
        state.draw_flow = Some(Box::new(PendingDraw { flow: std::mem::take(flow), prompt }));
        return true;
    }
    flow.ordering = None;
    false
}

fn strongest(state: &GameState, player: PlayerId,untapped_only:bool) -> SmallVec<[u16; 4]> {
    let mut best = None;
    let mut choices = SmallVec::new();
    for unit in &state.units {
        if unit.controller != player || unit.is_avatar || (untapped_only && unit.tapped) {
            continue;
        }
        let power = state.unit_power(unit);
        if best.is_none_or(|value| power > value) {
            best = Some(power);
            choices.clear();
        }
        if best == Some(power) {
            choices.push(unit.id);
        }
    }
    choices
}

fn advance<const TRACE: bool>(
    state: &mut GameState,
    mut flow: DrawFlow,
    trace: &mut Vec<TraceHit>,
) {
    while state.phase != Phase::Over {
        if !flow.triggers.is_empty() {
            let trigger = flow.triggers.remove(0);
            // A declared effect is skipped if its source left the realm before resolution.
            if !state
                .artifacts
                .iter()
                .any(|artifact| artifact.id == trigger.artifact_id)
            {
                continue;
            }
            if TRACE {
                trace.push(TraceHit {
                    card: trigger.source,
                    controller: trigger.controller,
                    hook_kind: HookKind::DrawTrigger,
                });
            }
            let choices = match trigger.source.draw_effect().expect("queued draw effect") {
                DrawEffect::NearbyLifeLoss {per_draw} => {
                    let loss = state.drawn_this_turn[trigger.drawer as usize].saturating_mul(per_draw).min(i16::MAX as u16);
                    crate::effects::lose_life_to_artifact(state, trigger.drawer, loss as i16);
                    continue;
                }
                DrawEffect::TapStrongest {untapped_only} => strongest(state, trigger.drawer,untapped_only),
            };
            if choices.len() > 1 {
                if declared_draw::open_chains(state, &choices) {
                    declared_draw::park_chains(state, flow);
                    return;
                }
                let player = state.active_player;
                let prompt = Some(if state.settling_deaths {
                    PromptFrame::local(player, (), choices)
                } else {
                    PromptFrame::open(state, player, (), choices)
                });
                state.draw_flow = Some(Box::new(PendingDraw { flow, prompt }));
                return;
            }
            if let Some(id) = choices.first() {
                let index = state
                    .unit_index(*id)
                    .expect("strongest minion remains in play");
                state.units[index].tapped = true;
            }
            continue;
        }
        if flow.jobs.is_empty() {
            if !flow.followups.is_empty() {
                state.draw_flow = Some(Box::new(PendingDraw { flow, prompt: None }));
            }
            return;
        }
        let job = flow.jobs.remove(0);
        match job {
            DrawJob::Cards {
                player,
                deck,
                remaining,
            } => {
                if deck == DeckChoice::Spellbook
                    && crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player)
                {
                    continue;
                }
                if draw_or_lose(state, player, deck).is_none() {
                    break;
                }
                if remaining > 1 {
                    flow.jobs.insert(
                        0,
                        DrawJob::Cards {
                            player,
                            deck,
                            remaining: remaining - 1,
                        },
                    );
                }
                add_triggers(state, &mut flow, player);
            }
            DrawJob::DealtSpell { player, card } => {
                if crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player) {
                    state.players[usize::from(player)].banished.push(card);
                } else {
                    crate::engine::receive_draw(state, player, DeckChoice::Spellbook, card, true);
                    add_triggers(state, &mut flow, player);
                }
            }
            DrawJob::RevealForDamage { source, player, target, remaining, highest } => {
                if remaining == 0
                    || crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player)
                {
                    if highest > 0 {
                        crate::effects::deal_damage_from(state, source, [(target, highest)]);
                    }
                    continue;
                }
                let Some(card) = draw_or_lose(state, player, DeckChoice::Spellbook) else {
                    break;
                };
                state.players[usize::from(player)].reveal_hand_card(card);
                // Queue the final damage too. Even the last draw can suspend the spell.
                flow.jobs.insert(0, DrawJob::RevealForDamage {
                    source,
                    player,
                    target,
                    remaining: remaining - 1,
                    highest: highest.max(i16::from(card.def().cost.unwrap_or(0))),
                });
                add_triggers(state, &mut flow, player);
            }
            DrawJob::Private { player, caster, remaining } => {
                if crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player) {
                    continue;
                }
                let Some(card) = state.players[usize::from(player)].take_spellbook_top() else {
                    state.phase = Phase::Over;
                    state.winner = Some(1 - player);
                    state.decked_out = true;
                    break;
                };
                let count = &mut state.drawn_this_turn[player as usize];
                *count = count.saturating_add(1);
                let spells = &mut state.site_modifiers.spells_drawn_this_turn[usize::from(player)];
                *spells = spells.saturating_add(1);
                if state.unit_index(caster).is_some() || state.artifacts.iter().any(|artifact| artifact.id == caster) {
                    state.private_spells.push(crate::casting::permanent::PrivateSpell { caster, owner: player, card });
                } else {
                    state.put_in_cemetery(player, card);
                }
                if remaining > 1 {
                    flow.jobs.insert(0, DrawJob::Private { player, caster, remaining: remaining - 1 });
                }
                add_triggers(state, &mut flow, player);
            }
            DrawJob::BothSpellbooks { source, remaining } => {
                let blocked = [0, 1].map(|player| {
                    crate::catalog::site_modifiers::garden_of_eden_blocks_spell_draw(state, player)
                });
                let drawn = [0, 1].map(|player| {
                    if blocked[usize::from(player)] { None } else { draw_one(state, player, DeckChoice::Spellbook) }
                });
                if TRACE {
                    for (player, card) in drawn.into_iter().enumerate() {
                        if let Some(card) = card {
                            trace.push(TraceHit {
                                card,
                                controller: player as PlayerId,
                                hook_kind: HookKind::TurnHandChange {
                                    source,
                                    source_controller: state.active_player,
                                    turn: state.turn,
                                    drew: true,
                                },
                            });
                        }
                    }
                }
                let missing = [0, 1].map(|player: usize| !blocked[player] && drawn[player].is_none());
                if missing[0] || missing[1] {
                    state.phase = Phase::Over;
                    state.decked_out = true;
                    state.winner = match missing {
                        [true, false] => Some(1),
                        [false, true] => Some(0),
                        _ => None,
                    };
                    break;
                }
                if remaining > 1 {
                    flow.jobs.insert(
                        0,
                        DrawJob::BothSpellbooks {
                            source,
                            remaining: remaining - 1,
                        },
                    );
                }
                for player in [state.active_player, 1 - state.active_player] {
                    add_triggers(state, &mut flow, player);
                }
            }
        }
        if order_triggers(state, &mut flow) { return; }
    }
    cancel_flow(state, flow);
}

fn cancel_flow(state: &mut GameState, flow: DrawFlow) {
    for job in flow.jobs {
        if let DrawJob::DealtSpell { player, card } = job {
            state.players[usize::from(player)].banished.push(card);
        }
    }
    finish_canceled_followups(state, flow.followups);
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    if let Some(draw) = state.draw_flow.as_mut() && draw.flow.ordering.is_some() {
        let first = draw.choices()[0] as usize;
        let index = draw.choices().iter().copied()
            .find(|&i| draw.flow.triggers[i as usize].action() == action)
            .ok_or("choose a pending draw trigger")?;
        draw.prompt.as_mut().unwrap().accept(player, &index).map_err(|_| "invalid draw trigger order")?;
        let mut draw = state.draw_flow.take().unwrap();
        draw.prompt.take().unwrap().finish();
        draw.flow.triggers[first..=index as usize].rotate_right(1);
        draw.flow.ordering.as_mut().unwrap()[player as usize] += 1;
        if !order_triggers(state, &mut draw.flow) {
            advance::<TRACE>(state, draw.flow, trace);
            resume_followups::<TRACE, R>(state, registry, trace);
        }
        return Ok(());
    }
    let Action::ChooseUnit { unit_id } = action else {
        return Err("choose a strongest minion");
    };
    let pending = pending(state).expect("suspended draw");
    if player != pending.player(state) {
        return Err("waiting for the active player");
    }
    let framed = state
        .death_flow
        .as_ref()
        .and_then(|flow| flow.draw_choices(player))
        .map(|mut choices| choices.any(|id| id == unit_id));
    let declared = declared_draw::chains_choices(state, player);
    let shared = framed.is_some();
    let listed = if let Some(choices) = declared {
        choices.contains(&Choice::Tap(unit_id))
    } else if let Some(listed) = framed {
        listed
    } else {
        state
            .draw_flow
            .as_ref()
            .is_some_and(|draw| draw.choices().contains(&unit_id))
    };
    if !listed {
        return Err("choose a strongest minion");
    }
    let index = state
        .unit_index(unit_id)
        .ok_or("minion no longer in play")?;
    let flow = if declared.is_some() {
        declared_draw::take_chains(state, player, unit_id)?
    } else if shared {
        *state
            .death_flow
            .as_mut()
            .expect("draw owner")
            .take_draw(player, unit_id)?
    } else {
        let draw = state.draw_flow.as_mut().expect("pending standalone draw");
        draw.prompt
            .as_mut()
            .expect("pending Chains decision")
            .accept(player, &unit_id)
            .map_err(|_| "choose a strongest minion")?;
        draw.prompt
            .take()
            .expect("accepted Chains decision")
            .finish();
        state
            .draw_flow
            .take()
            .expect("accepted standalone draw")
            .flow
    };
    state.units[index].tapped = true;
    advance::<TRACE>(state, flow, trace);
    if state.phase == Phase::Over {
        clear_pending_draws(state);
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    resume_followups::<TRACE, R>(state, registry, trace);
    if shared {
        crate::resolution::death::park_resumed_draw(state);
    }
    Ok(())
}

pub(crate) fn clear_pending_draws(state: &mut GameState) {
    if let Some(draw) = state.draw_flow.take() {
        cancel_flow(state, draw.flow);
    }
    crate::resolution::declared_draw::cancel(state);
    crate::catalog::blink::cancel(state);
}

fn finish_canceled_followups(state: &mut GameState, followups: VecDeque<FollowUp>) {
    for followup in followups {
        match followup {
            FollowUp::BlinkCemetery { owner, source } => {
                state.put_in_cemetery(owner, source);
            }
            FollowUp::MagicZone(zone) => zone.transfer(state),
            FollowUp::Deck(next) => next.cancel(state),
            FollowUp::SummonEntries(entries) => entries.finish_canceled(state),
            _ => {}
        }
    }
}

pub(crate) fn resume_after_random<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    followups: VecDeque<FollowUp>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        finish_canceled_followups(state, followups);
        return;
    }
    if let Some(random) = state.random_prompt.as_mut() {
        random.defer_draw_followups(followups);
    } else if let Some(draw) = pending_mut(state) {
        draw.followups.extend(followups);
    } else {
        if !followups.is_empty() {
            state.draw_flow = Some(Box::new(PendingDraw {
                flow: DrawFlow {
                    followups,
                    ..DrawFlow::default()
                },
                prompt: None,
            }));
        }
        resume_followups::<TRACE, R>(state, registry, trace);
    }
}

fn resume_followups<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if declared_draw::chains_draw(state).is_some() {
        return;
    }
    loop {
        let Some(mut draw) = state.draw_flow.take() else {
            break;
        };
        if draw.prompt.is_some() {
            state.draw_flow = Some(draw);
            return;
        }
        let Some(followup) = draw.flow.followups.pop_front() else {
            break;
        };
        match followup {
            FollowUp::Effects { ctx, ops } => {
                crate::ecs::program::resume_hook::<TRACE>(state, &ctx, &ops, None, trace)
            }
            FollowUp::Entry { id } => {
                crate::engine::finish_minion_entry::<TRACE, R>(state, id, registry, trace)
            }
            FollowUp::Deck(next) => next.resume::<TRACE, R>(state, registry, trace),
            FollowUp::SummonEntries(batch) => batch.resume::<TRACE, R>(state, registry, trace),
            FollowUp::Arrival { id, loc } => {
                // Keep the arrival and remaining entrants under one caller if its scan suspends.
                let batch = if matches!(
                    draw.flow.followups.front(),
                    Some(FollowUp::SummonEntries(_))
                ) {
                    let Some(FollowUp::SummonEntries(batch)) = draw.flow.followups.pop_front()
                    else {
                        unreachable!("checked summon follow-up");
                    };
                    batch
                } else {
                    crate::summon::EntryBatch::default()
                };
                batch.after_genesis::<TRACE, R>(
                    crate::summon::Arrival { id, loc },
                    state,
                    registry,
                    trace,
                );
            }
            FollowUp::BlinkCemetery { owner, source } => {
                state.put_in_cemetery(owner, source);
            }
            FollowUp::MagicZone(zone) => zone.transfer(state),
        }
        if state.phase == Phase::Over {
            cancel_flow(state, draw.flow);
            return;
        }
        if let Some(random) = state.random_prompt.as_mut() {
            random.defer_draw_followups(draw.flow.followups);
            return;
        }
        if let Some(current) = pending_mut(state) {
            current.followups.extend(draw.flow.followups);
            return;
        }
        if !draw.flow.followups.is_empty() {
            state.draw_flow = Some(draw);
        }
    }
    if state.phase == Phase::Over {
        return;
    }
    if state.declared_draw.is_some() {
        crate::resolution::declared_draw::resume::<TRACE, R>(state, registry, trace);
        return;
    }
    if state.death_flow.is_some() {
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        return;
    }
    if !state.settling_deaths && state.start_triggers.is_none() && state.end_triggers.is_none() {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{DeckSpec, create_game};
    use crate::grid::Region;
    use crate::state::{Artifact, Site};

    fn draw_tie() -> (GameState, [u16; 2]) {
        let card = |name| card_by_name(name).unwrap();
        let deck = || DeckSpec {
            avatar: card("Avatar of Earth"),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game([deck(), deck()], 1);
        state.active_player = 0;
        state.phase = Phase::Main;
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state.players[0]
            .spellbook
            .extend([card("Zap!"), card("Bone Spear")]);
        state.players[1].spellbook.push(card("Research"));
        let tapped = [2, 4]
            .map(|sq| summon_token_at(&mut state, "Bosk Troll", 0, sq, Region::Surface).unwrap());
        let id = state.alloc_id();
        state.artifacts.push(Artifact {
            id,
            card: card("Chains of Prometheus"),
            owner: 1,
            controller: 1,
            sq: 3,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
            facing: 0,
        });

        (state, tapped)
    }

    #[test]
    fn deck_tail_opens_only_after_the_draw_tie_and_only_once() {
        use crate::catalog::minion_turn_choices as choices;
        use crate::generated_rule_permissions::resolution::DeckOp::*;
        let (mut state, tapped) = draw_tie();
        let mut trace = Vec::new();
        choices::advance_deck(&mut state, 0, &[Draw(1), MayBottom]);
        let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
        choices::respond(&mut state, PromptReply::<true, _> {
            player: 0, action: draw, registry: &NoopRegistry, trace: &mut trace,
        }).unwrap();
        assert!(state.minion_turn_choices.prompt.is_none());
        respond(&mut state, PromptReply::<true, _> {
            player: 0, action: Action::ChooseUnit { unit_id: tapped[0] }, registry: &NoopRegistry, trace: &mut trace,
        }).unwrap();
        let decline = Action::ChooseBottom { bottom: false };
        choices::respond(&mut state, PromptReply::<true, _> {
            player: 0, action: decline, registry: &NoopRegistry, trace: &mut trace,
        }).unwrap();
        assert!(!state.has_pending_response());
        assert!(choices::respond(&mut state, PromptReply::<true, _> {
            player: 0, action: decline, registry: &NoopRegistry, trace: &mut trace,
        }).is_err());
        assert_eq!(state.players[0].hand.len(), 1);
    }

    #[test]
    fn simultaneous_draw_job_waits_behind_an_open_tie() {
        let card = |name| card_by_name(name).unwrap();
        let (mut state, tapped) = draw_tie();
        let mut trace = Vec::new();
        cards::<true>(&mut state, 0, DeckChoice::Spellbook, 1, &mut trace);
        let offers = |state: &GameState| state.draw_flow.as_ref().unwrap().choices().to_vec();
        assert_eq!(offers(&state), tapped);
        both_spellbooks::<true>(&mut state, card("Seelie Court"), 1, &mut trace);
        assert_eq!(offers(&state), tapped);
        assert_eq!(state.players[0].hand.as_slice(), &[card("Bone Spear")]);
        assert!(state.players[1].hand.is_empty());

        respond(&mut state, PromptReply::<true, _> {
            player: 0, action: Action::ChooseUnit { unit_id: tapped[0] }, registry: &NoopRegistry, trace: &mut trace,
        })
        .unwrap();
        assert_eq!(
            state.players[0].hand.as_slice(),
            &[card("Bone Spear"), card("Zap!")]
        );
        assert_eq!(state.players[1].hand.as_slice(), &[card("Research")]);
        assert!(!state.has_pending_response());
    }
}
