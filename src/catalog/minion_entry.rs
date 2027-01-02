//! Minion entry, triggered choices and continuous effects.

use crate::engine::HandChoice;
use smallvec::SmallVec;

use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::geometry;
use crate::ecs::prompt::PromptFrame;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with};
use crate::grid::{Loc, Region, adjacent_area, bit};
use crate::movement::MovePath;
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::summon::{Arrival, EntryBatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MinionEntryRule {
    EndTurnStrikeAdjacent,
    TransformAllyWithSubmerge { mana_cost: u8 },
    GenesisSilenceAdjacentSite,
    GenesisSummonProtected { minion: CardId, count: u8 },
    TapNearbySummon,
    UntapOnAttackKill,
    SummonOnKill(CardId),
    GenesisTapAdjacentEnemyStepAway,
    GenesisTapNearbyEnemyDropAll,
    GenesisDiscardSpellDrawSpell,
    GenesisSacrificeMinionOrDamage { damage: i16 },
    GenesisTaxOpponentSpells { amount: u8 },
    GenesisBounceAdjacentEvilMinion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) enum Step {
    Deathrite(crate::hooks::minions::deathrite::Decision),
    EndOfTurn(crate::generated_rule_permissions::HookEndOfTurn),
    TapAndPush,
    ForcedStepAway { target: u16 },
    SilenceSite,
    ReturnEvilMinion,
    TapAndDrop,
    SacrificeOrDamage { damage: i16 },
    DiscardThenDraw,
    StrikeAdjacentD6,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Pending {
    ctx: EffectCtx,
    step: Step,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Prompt {
    frame: PromptFrame<Pending, Action>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
}

impl Prompt {
    pub(crate) fn source_for(&self, seat: PlayerId, reply: Action) -> Option<CardId> {
        self.frame.choices(seat).contains(&reply).then(|| self.frame.continuation().ctx.source_card)
    }

    /// Whether this reply is the Kobolds' strike on themselves, which has no target.
    pub(crate) fn strikes_itself(&self, reply: Action) -> bool {
        let pending = self.frame.continuation();
        pending.step == Step::EndOfTurn(crate::generated_rule_permissions::HookEndOfTurn::StrikeSelfOrAdjacent)
            && reply == Action::ChooseEntity { entity_id: pending.ctx.source_unit }
    }

    pub(crate) fn chooser(&self) -> PlayerId {
        self.frame.chooser()
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        out.extend_from_slice(self.frame.choices(player));
    }

    pub(crate) fn defer_entry(&mut self, batch: EntryBatch, arrival: Option<Arrival>) {
        EntryBatch::append_parent(&mut self.entry, Box::new((batch, arrival)));
    }
}

/// A Genesis site binding: Sinterfee's object ID, the site square and that site's entry stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SiteBinding {
    pub(super) source: u16,
    site: crate::ecs::site_genesis::Occurrence,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<Box<Prompt>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) sinterfee: Vec<SiteBinding>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) spent_aims: Vec<u16>,
    /// (Young Master Damion, Ghoul) pairs created by his Genesis.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) damion_ghouls: Vec<(u16, u16)>,
    pub(crate) tax_pending: [u8; 2],
    pub(crate) tax_active: [u8; 2],
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        sinterfee: Vec::new(),
        spent_aims: Vec::new(),
        damion_ghouls: Vec::new(),
        tax_pending: [0; 2],
        tax_active: [0; 2],
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.sinterfee.is_empty()
            && self.spent_aims.is_empty()
            && self.damion_ghouls.is_empty()
            && self.tax_pending == [0, 0]
            && self.tax_active == [0, 0]
    }
}

fn source_unit(state: &GameState, ctx: &EffectCtx) -> Option<Unit> {
    ctx.source_unit
        .and_then(|id| state.unit_index(id))
        .map(|index| state.units[index])
        .filter(|unit| unit.card == ctx.source_card)
}

fn live_unit(state: &GameState, id: u16) -> Option<Unit> {
    state.unit_index(id).map(|index| state.units[index]).filter(|u| !u.marked_for_death)
}

fn distance(state: &GameState, from: u8, to: u8) -> usize {
    crate::grid::steps_between(from, to, state.edges_connected())
}

// --- Choices ---

fn unit_choice(id: Option<u16>) -> Action {
    Action::ChooseEntity { entity_id: id }
}

/// Rasputin's offering stays through Genesis, but is already committed to banishment.
pub(super) fn sacrifice_candidates(
    state: &GameState,
    player: PlayerId,
    source: Option<u16>,
) -> impl Iterator<Item = &Unit> {
    let offering = source
        .and_then(|id| state.unit_index(id))
        .and_then(|index| state.units[index].inherited)
        .map(|(id, _)| id.get());
    state.units.iter().filter(move |unit| {
        !unit.is_avatar
            && !unit.marked_for_death
            && unit.controller == player
            && Some(unit.id) != offering
    })
}

pub(crate) fn choices(state: &GameState, ctx: &EffectCtx, step: Step) -> SmallVec<[Action; 4]> {
    let mut out = SmallVec::new();
    let targetable = |unit: &Unit, nearby| {
        source_unit(state, ctx).is_some_and(|source|
            state.can_target_unit(&source, unit) && geometry::in_proximity(state, &source, unit, nearby)
        )
    };
    match step {
        Step::Deathrite(decision) => decision.choices(state, ctx, &mut out),
        Step::EndOfTurn(rule) => rule.choices(state, ctx, &mut out),
        Step::TapAndPush => {
            for unit in &state.units {
                if !unit.is_avatar
                    && !unit.marked_for_death
                    && unit.controller != ctx.controller
                    && targetable(unit, false)
                {
                    out.push(unit_choice(Some(unit.id)));
                }
            }
        }
        Step::ForcedStepAway { target } => {
            if let Some(unit) = live_unit(state, target) {
                let keywords = state.unit_keywords(&unit);
                if !keywords.has(Keywords::IMMOBILE) {
                    let origin = source_unit(state, ctx).map_or(ctx.sq, |s| s.sq);
                    // Measured to the nearest square of a larger minion.
                    let distance_at = |anchor| geometry::squares(geometry::square_mask(unit.footprint, anchor))
                        .map(|sq| distance(state, origin, sq)).min().unwrap_or(0);
                    let before = distance_at(unit.sq);
                    let reach = state.reachable_by(&unit, state.terrain_masks(), 1);
                    for region in [Region::Surface, Region::Underground, Region::Underwater, Region::Void] {
                        for sq in geometry::squares(reach[region as usize]) {
                            if distance_at(sq) > before {
                                out.push(Action::ChooseUnitStep {
                                    unit_id: target,
                                    dest: Loc { sq, region },
                                });
                            }
                        }
                    }
                }
            }
        }
        Step::SilenceSite => {
            let area = adjacent_area(ctx.sq, state.edges_connected());
            for site in state.sites.iter().flatten() {
                if area & bit(site.sq) != 0 {
                    out.push(Action::ChooseSquare { sq: Some(site.sq) });
                }
            }
        }
        Step::ReturnEvilMinion => {
            for unit in &state.units {
                if !unit.is_avatar
                    && !unit.marked_for_death
                    && state.treats_as_evil(unit, ctx.controller)
                    && targetable(unit, false)
                {
                    out.push(unit_choice(Some(unit.id)));
                }
            }
        }
        Step::TapAndDrop => {
            for unit in &state.units {
                if unit.controller != ctx.controller
                    && !unit.marked_for_death
                    && targetable(unit, true)
                {
                    out.push(unit_choice(Some(unit.id)));
                }
            }
        }
        Step::SacrificeOrDamage { .. } => {
            for unit in sacrifice_candidates(state, ctx.controller, ctx.source_unit) {
                out.push(unit_choice(Some(unit.id)));
            }
            out.push(unit_choice(None));
        }
        Step::DiscardThenDraw => {
            let hand = &state.players[usize::from(ctx.controller)].hand;
            for (index, card) in hand.iter().enumerate() {
                if card.def().card_type != CardType::Site
                    && !hand[..index].contains(card)
                {
                    out.push(Action::discard(index));
                }
            }
        }
        Step::StrikeAdjacentD6 => {
            for unit in &state.units {
                if !unit.is_avatar
                    && Some(unit.id) != ctx.source_unit
                    && !unit.marked_for_death
                    && targetable(unit, false)
                {
                    out.push(unit_choice(Some(unit.id)));
                }
            }
            // The Trolls are always adjacent to themselves, so they're a target too.
            if source_unit(state, ctx).is_some() {
                out.push(unit_choice(ctx.source_unit));
            }
        }
    }
    out
}

/// Ask the controller to choose, or resolve at once when only one mandatory choice exists.
pub(crate) fn offer<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    step: Step,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let offers = choices(state, &ctx, step);
    match offers.as_slice() {
        [] => {
            if step == Step::DiscardThenDraw {
                resolve::<TRACE, R>(state, ctx, step, None, registry, trace);
            }
        }
        [only] if !matches!(only, Action::ChooseEntity { entity_id: None }) => {
            let only = *only;
            resolve::<TRACE, R>(state, ctx, step, Some(only), registry, trace);
        }
        _ => {
            state.minion_entry.prompt = Some(Box::new(Prompt {
                frame: PromptFrame::open(state, ctx.controller, Pending { ctx, step }, offers),
                entry: None,
            }));
        }
    }
}

fn record<const TRACE: bool>(trace: &mut Vec<TraceHit>, ctx: &EffectCtx, kind: HookKind) {
    if TRACE {
        trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: kind });
    }
}

// --- Genesis ---

/// Record the Genesis, then offer the card's first choice.
fn step_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    step: Step,
) -> bool {
    record::<TRACE>(trace, ctx, HookKind::Genesis);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    offer::<TRACE, R>(state, *ctx, step, registry, trace);
    true
}

pub(crate) fn targeted_genesis(card: CardId) -> Option<Step> {
    use MinionEntryRule::*;
    Some(match card.minion_entry_rule()? {
        GenesisTapAdjacentEnemyStepAway => Step::TapAndPush,
        GenesisSilenceAdjacentSite => Step::SilenceSite,
        GenesisBounceAdjacentEvilMinion => Step::ReturnEvilMinion,
        GenesisTapNearbyEnemyDropAll => Step::TapAndDrop,
        _ => return None,
    })
}

pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    use MinionEntryRule::*;
    if let Some(step) = targeted_genesis(ctx.source_card) {
        return step_genesis::<TRACE, R>(state, ctx, registry, trace, step);
    }
    let Some(rule) = ctx.source_card.minion_entry_rule() else { return false };
    let step = match rule {
        GenesisSacrificeMinionOrDamage { damage } => Step::SacrificeOrDamage { damage },
        GenesisDiscardSpellDrawSpell => Step::DiscardThenDraw,
        GenesisSummonProtected { minion, .. } => {
            record::<TRACE>(trace, ctx, HookKind::Genesis);
            if state.players[usize::from(ctx.controller)].collection.contains(&minion) {
                super::minion_triggers::begin_access::<TRACE, R>(state, *ctx, registry, trace);
            }
            return true;
        }
        GenesisTaxOpponentSpells { amount } => {
            record::<TRACE>(trace, ctx, HookKind::Genesis);
            let pending = &mut state.minion_entry.tax_pending[usize::from(1 - ctx.controller)];
            *pending = pending.saturating_add(amount);
            return true;
        }
        _ => return false,
    };
    step_genesis::<TRACE, R>(state, ctx, registry, trace, step)
}

/// Continue Young Master Damion once his access is settled.
pub(crate) fn take_cards(state: &mut GameState, ctx: &EffectCtx) -> bool {
    let Some(MinionEntryRule::GenesisSummonProtected { minion, count }) = ctx.source_card.minion_entry_rule() else {
        return false;
    };
    summon_protected(state, ctx, minion, count);
    true
}

fn summon_protected(state: &mut GameState, ctx: &EffectCtx, minion: CardId, count: u8) {
    let dest = Loc { sq: ctx.sq, region: ctx.region };
    let blocked = crate::summon::order_banishes(state, minion, ctx.controller, dest);
    for _ in 0..count {
        if !crate::collection::take_copy(state, ctx.controller, minion, crate::access_fee::Fee::PAID) { break; }
        if let Some(id) = crate::summon::enter_in_batch(state, minion, ctx.controller, dest, blocked) {
            crate::catalog::forced_travel::queue_entry(state, id);
            if let Some(damion) = ctx.source_unit {
                state.minion_entry.damion_ghouls.push((damion, id));
            }
        }
    }
}

// --- Prompt response ---

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let prompt = state.minion_entry.prompt.as_mut().ok_or("no choice pending")?;
    prompt.frame.accept(player, &action).map_err(|_| "invalid choice")?;
    let Prompt { frame, entry } = *state.minion_entry.prompt.take().expect("accepted choice");
    let Pending { ctx, step } = frame.finish();
    resolve::<TRACE, R>(state, ctx, step, Some(action), registry, trace);
    if let Some(prompt) = state.minion_entry.prompt.as_mut() {
        if let Some(entry) = entry {
            EntryBatch::append_parent(&mut prompt.entry, entry);
        }
        return Ok(());
    }
    if let Some(entry) = entry {
        let (batch, arrival) = *entry;
        batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
    } else if crate::resolution::draw::pending(state).is_none()
        && crate::random::pending(state).is_none()
        && state.phase != Phase::Over
    {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        crate::sites::play::finish_site_play::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

fn chosen_unit(action: Option<Action>) -> Option<u16> {
    match action {
        Some(Action::ChooseEntity { entity_id: source }) => source,
        _ => None,
    }
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    step: Step,
    action: Option<Action>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // A target is checked again as the effect resolves.
    if let Some(action) = action
        && !matches!(step, Step::SacrificeOrDamage { .. })
        && step != Step::DiscardThenDraw
        && !choices(state, &ctx, step).contains(&action)
    {
        return;
    }
    if matches!(step, Step::TapAndPush | Step::ReturnEvilMinion | Step::TapAndDrop | Step::StrikeAdjacentD6)
        && let Some(index) = chosen_unit(action).and_then(|target| state.unit_index(target))
        && crate::effects::unit_ward_blocks(&mut state.units[index], ctx.controller)
    {
        return;
    }
    match step {
        Step::EndOfTurn(rule) => {
            if let Some(action) = action {
                rule.resolve::<TRACE, R>(state, ctx, action, registry, trace);
            }
        }
        Step::Deathrite(decision) => {
            if let Some(action) = action {
                decision.resolve::<TRACE, R>(state, ctx, action, registry, trace);
            }
        }
        Step::TapAndPush => {
            let Some(target) = chosen_unit(action) else { return };
            crate::effects::tap_unit_id(state, target);
            offer::<TRACE, R>(state, ctx, Step::ForcedStepAway { target }, registry, trace);
        }
        Step::ForcedStepAway { target } => {
            if let Some(Action::ChooseUnitStep { dest, .. }) = action
                && let Some(path) = MovePath::from_steps(&[dest])
            {
                crate::movement::walk::<TRACE, R>(state, target, path, registry, trace);
            }
        }
        Step::SilenceSite => {
            if let Some(Action::ChooseSquare { sq: Some(sq) }) = action
                && let Some(source) = ctx.source_unit
                && let Some(site) = state.sites[usize::from(sq)]
                && !crate::catalog::targeted_magic::site_ward_blocks(state, ctx.controller, sq)
            {
                let reactions = crate::sites::rules::silence_reactions(state, ctx.controller, bit(sq));
                state.minion_entry.sinterfee.push(SiteBinding { source, site: site.into() });
                state.refresh_ongoing_effects();
                crate::sites::rules::resolve_vindictive::<TRACE>(
                    state, ctx.controller, &reactions, 1, HookKind::SiteModified, trace,
                );
            }
        }
        Step::ReturnEvilMinion => {
            if let Some(target) = chosen_unit(action) {
                crate::effects::bounce_minion(state, target);
            }
        }
        Step::TapAndDrop => {
            if let Some(target) = chosen_unit(action) {
                crate::effects::tap_unit_id(state, target);
                drop_everything(state, target);
            }
        }
        Step::SacrificeOrDamage { damage } => match chosen_unit(action) {
            Some(victim) if live_unit(state, victim).is_some_and(|u| u.controller == ctx.controller) => {
                crate::effects::sacrifice_minion(state, victim);
            }
            _ => {
                if let Some(avatar) = state.avatar_of(ctx.controller).map(|a| a.id) {
                    crate::damage::scripted::start_effect::<TRACE, R>(
                        state, ctx, [(avatar, damage)], crate::damage::scripted::Return::Settlement, registry, trace,
                    );
                }
            }
        },
        Step::DiscardThenDraw => {
            if let Some(Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } }) = action {
                let hand = &state.players[usize::from(ctx.controller)].hand;
                if hand.get(hand_idx).is_some_and(|c| c.def().card_type != CardType::Site) {
                    crate::effects::discard_at(state, ctx.controller, hand_idx);
                }
            }
            crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, 1, trace);
        }
        Step::StrikeAdjacentD6 => {
            let Some(target) = chosen_unit(action) else { return };
            let ctx = EffectCtx { target_unit: Some(target), ..ctx };
            if let Some(roll) = crate::random::determine(
                state, ctx.controller, &crate::random::D6, crate::random::Continuation::CatalogD6(ctx),
            ) {
                finish_d6::<TRACE, R>(state, ctx, roll, registry, trace);
            }
        }
    }
}

/// Tusslin' Trolls strike after the d6 is rolled.
pub(crate) fn finish_d6<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, roll: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let (Some(source), Some(target)) = (ctx.source_unit, ctx.target_unit) else { return };
    if source_unit(state, &ctx).is_none() || live_unit(state, target).is_none() {
        return;
    }
    if let Some(strike) = crate::engine::PreparedStrike::begin_for(state, source, target, Some(roll as i16)) {
        crate::damage::scripted::start_group::<TRACE, R>(state, vec![strike], None, registry, trace);
    }
}

fn drop_everything(state: &mut GameState, carrier: u16) {
    let Some(index) = state.unit_index(carrier) else { return };
    let artifacts = state.artifacts.iter().filter(|artifact| {
        artifact.carried_by == Some(carrier)
            && crate::catalog::equipment_rules::can_drop_artifact(state, &state.units[index], artifact)
    }).map(|artifact| artifact.id);
    let riders = state.units.iter().filter(|rider| rider.carried_by == Some(carrier)).map(|rider| rider.id);
    let cargo: smallvec::SmallVec<[u16; 8]> = artifacts.chain(riders).collect();
    if cargo.is_empty() {
        return;
    }
    if let Ok(plan) = crate::ecs::attachment::plan_cargo(state, index, &cargo, false) {
        plan.commit();
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(prompt) = state.minion_entry.prompt.take()
        && let Some((batch, _)) = prompt.entry.as_deref()
    {
        batch.finish_canceled(state);
    }
}

// --- End of turn ---

pub(crate) fn triggers_at_end(card: CardId) -> bool {
    card.minion_entry_rule() == Some(MinionEntryRule::EndTurnStrikeAdjacent)
}

pub(crate) fn resolve_end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !triggers_at_end(ctx.source_card) {
        return false;
    }
    record::<TRACE>(trace, ctx, HookKind::EndOfTurn);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, ctx.source_unit, None);
    offer::<TRACE, R>(state, *ctx, Step::StrikeAdjacentD6, registry, trace);
    true
}

// --- Continuous effects ---

/// Sinterfee both silences the chosen site and suppresses its threshold.
pub(crate) fn sinterfee_mask(state: &GameState) -> u32 {
    let mut mask = 0;
    for binding in &state.minion_entry.sinterfee {
        if state.unit_index(binding.source).is_some_and(|index| {
            state.units[index].card.minion_entry_rule() == Some(MinionEntryRule::GenesisSilenceAdjacentSite)
        }) && let Some(site) = binding.site.find(state) {
            mask |= bit(site.sq);
        }
    }
    mask
}

/// Young Master Damion's Ghouls can't die while nearby him.
pub(crate) fn cannot_die(state: &GameState, unit: &Unit) -> bool {
    state.minion_entry.damion_ghouls.iter().any(|&(damion, ghoul)| {
        ghoul == unit.id
            && unit.card.eligible_for_damion_protection()
            && state.unit_index(damion).is_some_and(|index| {
                let damion = &state.units[index];
                matches!(damion.card.minion_entry_rule(), Some(MinionEntryRule::GenesisSummonProtected { .. }))
                    && geometry::in_proximity(state, damion, unit, true)
            })
    })
}

pub(crate) fn spell_tax(state: &GameState, player: PlayerId) -> u8 {
    if state.active_player == player {
        state.minion_entry.tax_active[usize::from(player)]
    } else {
        0
    }
}

/// Winter Nymph taps each minion summoned nearby.
pub(crate) fn on_minion_summoned(state: &mut GameState, id: u16) {
    let Some(index) = state.unit_index(id) else { return };
    let entrant = state.units[index];
    if entrant.is_avatar {
        return;
    }
    crate::catalog::minion_restrictions::on_unit_entered_void(state, id);
    crate::catalog::minion_restrictions::on_corner_entered(state, id);
    let taps = state.units.iter().any(|nymph| {
        nymph.id != id
            && crate::abilities_layer::has_active_rule(state, nymph, |card| {
                card.minion_entry_rule() == Some(MinionEntryRule::TapNearbySummon)
            })
            && geometry::in_proximity(state, nymph, &entrant, true)
    });
    if taps && !state.units[index].tapped {
        state.units[index].tapped = true;
        crate::catalog::permanent_actions::note_arrival_tapped(state, index);
    }
}

pub(crate) fn tracks_attack_kill(state: &GameState, unit: &Unit) -> bool {
    crate::abilities_layer::has_active_rule(state, unit, |card| {
        card.minion_entry_rule() == Some(MinionEntryRule::UntapOnAttackKill)
            || matches!(card.plunder_rule(), Some(crate::generated_rule_permissions::PlunderRule::OnEnemyAttackKill { .. }))
    })
}

/// Kill triggers. `attack_kill` is set when the killer struck the unit as the attacker of a fight.
pub(crate) fn on_unit_died(state: &mut GameState, dead: &Unit, killer: Option<u16>, attack_kill: bool) {
    let Some(index) = killer.and_then(|id| state.unit_index(id)) else {
        return;
    };
    let killer = state.units[index];
    if killer.controller == dead.controller {
        return;
    }
    for source in crate::abilities_layer::trigger_sources(state, &killer) {
        match source.minion_entry_rule() {
            Some(MinionEntryRule::SummonOnKill(token)) => {
                // The queued entry orders hunters with the other summon triggers.
                crate::effects::summon_token(state, token, killer.controller, dead.sq, dead.region);
            }
            Some(MinionEntryRule::UntapOnAttackKill) if attack_kill && !dead.is_avatar => {
                if let Some(slot) = state.unit_index(killer.id) {
                    state.untap_at(slot);
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn on_turn_start(state: &mut GameState, player: PlayerId) {
    let seat = usize::from(player);
    state.minion_entry.tax_active[seat] = std::mem::take(&mut state.minion_entry.tax_pending[seat]);
}

pub(crate) fn on_turn_end(state: &mut GameState, player: PlayerId) {
    state.minion_entry.tax_active[usize::from(player)] = 0;
    let units = &state.realm.units;
    state.minion_entry.sinterfee.retain(|b| units.iter().any(|u| u.id == b.source));
    state.minion_entry.damion_ghouls.retain(|&(_, ghoul)| units.iter().any(|u| u.id == ghoul));
    state.minion_entry.spent_aims.retain(|id| units.iter().any(|u| u.id == *id));
}
