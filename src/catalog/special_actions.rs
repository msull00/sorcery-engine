//! Cards that each need a mechanic of their own.

use crate::game::ActionError;
use crate::generated_rule_permissions::SpecialAction as Special;
use crate::cards::{CardId, Keywords};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TargetSpec, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with, Activation};
use crate::grid::{Loc, Region, bit, nearby_mask};
use crate::state::{GameState, Phase, PlayerId, Unit};

/// Resolution state for the special-rule cards.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct SpecialActions {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Paid physical spell held until its fights finish.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    physical: Option<(CardId, PlayerId)>,
    /// The spell-started fights in progress.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    fights: Option<Fights>,
    /// The latest minion cast to a Lucid Dreamers void: card, caster and destination.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    dream_cast: Option<(CardId, PlayerId, Loc)>,
    /// Lucid Dreamers and Planar Gate use the same exit condition.
    #[cfg_attr(feature = "serde", serde(rename = "dreamed", skip_serializing_if = "Vec::is_empty"))]
    voidwalk_until_exit: Vec<u16>,
    /// Pass-plug Serpents still to be offered the unburrow: serpent and the surface location entered.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    serpents: Vec<(u16, Loc)>,
}

impl SpecialActions {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        physical: None,
        fights: None,
        dream_cast: None,
        voidwalk_until_exit: Vec::new(),
        serpents: Vec::new(),
    };
}

impl SpecialActions {
    #[cfg(feature = "serde")]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.physical.is_none()
            && self.fights.is_none()
            && self.dream_cast.is_none()
            && self.voidwalk_until_exit.is_empty()
            && self.serpents.is_empty()
    }
}

/// An ally working through its fights. A Blaze of Glory ally cannot die until `done`.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Fights {
    ctx: EffectCtx,
    ally: u16,
    /// Blaze of Glory fights every enemy near the ally. Duel fights its one target.
    blaze: bool,
    fought: Vec<u16>,
    /// A death blow to the ally's Avatar waits for the last fight.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "is_zero"))]
    deferred_blow: u8,
}

#[cfg(feature = "serde")]
fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Prompt {
    ctx: EffectCtx,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
enum Step {
    /// Blaze of Glory: choose the ally.
    BlazeAlly,
    /// Blaze of Glory: choose the next enemy to fight.
    BlazeEnemy,
    /// Duel: choose the ally adjacent to the target.
    DuelAlly { target: u16 },
    /// Arctic Fox: choose the ally that gains Stealth and "Can't be disabled".
    FoxAlly,
    /// Pass-plug Serpent: unburrow at the site, or not.
    Unburrow { serpent: u16, to: Loc },
}

impl AccessPayload for Prompt {
    fn source(self, _: &GameState) -> Option<CardId> {
        Some(self.ctx.source_card)
    }

    fn player(self) -> PlayerId {
        self.ctx.controller
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        match self.step {
            Step::BlazeAlly => {
                for unit in live_units(state).filter(|unit| unit.controller == self.ctx.controller) {
                    offer(Action::ChooseUnit { unit_id: unit.id });
                }
            }
            Step::BlazeEnemy => {
                if let Some(fights) = &state.special_actions.fights {
                    for id in unfought(state, fights) {
                        offer(Action::ChooseTarget { target_id: Some(id) });
                    }
                }
            }
            Step::DuelAlly { target } => {
                for id in duel_allies(state, self.ctx.controller, target) {
                    offer(Action::ChooseUnit { unit_id: id });
                }
            }
            Step::FoxAlly => {
                for unit in live_units(state).filter(|unit| unit.controller == self.ctx.controller) {
                    offer(Action::ChooseUnit { unit_id: unit.id });
                }
            }
            Step::Unburrow { serpent, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(serpent) });
                offer(Action::ChooseEntity { entity_id: None });
            }
        }
    }
}

fn live_units(state: &GameState) -> impl Iterator<Item = &Unit> {
    state.units.iter().filter(|unit| !unit.marked_for_death)
}

fn live(state: &GameState, id: u16) -> Option<Unit> {
    state.unit_index(id).map(|index| state.units[index]).filter(|unit| !unit.marked_for_death)
}

// ---------------------------------------------------------------------------
// Fights started by a spell (Blaze of Glory, Duel)
// ---------------------------------------------------------------------------

/// Duel's target: a visible enemy that has an ally adjacent to it.
pub(crate) fn magic_choices(
    spec: TargetSpec,
    state: &GameState,
    caster: &Unit,
    spell: crate::cards::CardId,
    mut add: impl FnMut(Option<u8>, Option<u16>),
) {
    if spec != TargetSpec::Duel {
        return;
    }
    let origin = Loc { sq: caster.sq, region: caster.region };
    for unit in &state.units {
        if unit.controller != caster.controller
            && geometry::shares_region(state, origin, unit)
            && super::magic::can_target_unit(state, caster, spell, unit)
            && !duel_allies(state, caster.controller, unit.id).is_empty()
        {
            add(None, Some(unit.id));
        }
    }
}

/// Allies adjacent to the Duel target.
fn duel_allies(state: &GameState, controller: PlayerId, target: u16) -> Vec<u16> {
    let Some(target) = live(state, target) else { return Vec::new() };
    live_units(state)
        .filter(|ally| {
            ally.controller == controller
                && ally.id != target.id
                && geometry::in_proximity(state, ally, &target, false)
        })
        .map(|ally| ally.id)
        .collect()
}

/// Enemies near the ally that it has not yet fought.
fn unfought(state: &GameState, fights: &Fights) -> Vec<u16> {
    let Some(ally) = live(state, fights.ally) else { return Vec::new() };
    live_units(state)
        .filter(|enemy| {
            enemy.controller != ally.controller
                && !fights.fought.contains(&enemy.id)
                && geometry::in_proximity(state, &ally, enemy, true)
        })
        .map(|enemy| enemy.id)
        .collect()
}

/// Shared cast preamble: trace, replay diagnostic and held physical card.
fn begin<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) {
    let card = ctx.source_card;
    ctx.begin_cast::<TRACE>(state, trace);
    state.special_actions.physical = (!copied).then_some((card, owner));
}

pub(crate) fn start_fights<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    begin::<TRACE>(state, ctx, owner, copied, trace);
    if matches!(ctx.source_card.special_action(),Some(Special::Fight{each_nearby:true,..})) {
        open_or_pick::<TRACE, R>(state, ctx, Step::BlazeAlly, registry, trace);
        return true;
    }
    match ctx.target_unit {
        Some(target) => open_or_pick::<TRACE, R>(state, ctx, Step::DuelAlly { target }, registry, trace),
        None => finish::<TRACE, R>(state, registry, trace),
    }
    true
}

/// Ask for a choice, or take the only one.
fn open_or_pick<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    step: Step,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let prompt = Prompt { ctx, step };
    let mut offers = Vec::new();
    prompt.actions(state, prompt.player(), |action| offers.push(action));
    match offers.as_slice() {
        [] => finish::<TRACE, R>(state, registry, trace),
        [only] => {
            let only = *only;
            advance::<TRACE, R>(state, ctx, step, only, registry, trace);
        }
        _ => state.special_actions.prompt = Some(AccessPrompt::new(state, prompt)),
    }
}

fn advance<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    step: Step,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match (step, action) {
        (Step::BlazeAlly, Action::ChooseUnit { unit_id }) => {
            state.special_actions.fights =
                Some(Fights { ctx, ally: unit_id, blaze: true, fought: Vec::new(), deferred_blow: 0 });
            next_blaze_fight::<TRACE, R>(state, registry, trace);
        }
        (Step::BlazeEnemy, Action::ChooseTarget { target_id: Some(enemy) }) => {
            fight::<TRACE, R>(state, enemy, registry, trace);
        }
        (Step::DuelAlly { target }, Action::ChooseUnit { unit_id }) => {
            state.special_actions.fights =
                Some(Fights { ctx, ally: unit_id, blaze: false, fought: Vec::new(), deferred_blow: 0 });
            fight::<TRACE, R>(state, target, registry, trace);
        }
        (Step::Unburrow { serpent, to }, Action::ChooseEntity { entity_id: source }) => {
            if source.is_some() {
                unburrow::<TRACE, R>(state, serpent, to, registry, trace);
            }
            if state.phase != Phase::Over && !state.special_actions.serpents.is_empty() {
                offer_next_serpent(state);
            }
        }
        (Step::FoxAlly, Action::ChooseUnit { unit_id }) => {
            grant_stealth_and_cannot_be_disabled(state, unit_id);
            finish::<TRACE, R>(state, registry, trace);
        }
        _ => finish::<TRACE, R>(state, registry, trace),
    }
}

/// The ally fights the next enemy near it, or the spell ends.
fn next_blaze_fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(fights) = state.special_actions.fights.as_ref() else { return };
    let ctx = fights.ctx;
    let remaining = unfought(state, fights);
    match remaining.as_slice() {
        [] => finish::<TRACE, R>(state, registry, trace),
        [only] => {
            let only = *only;
            fight::<TRACE, R>(state, only, registry, trace);
        }
        _ => {
            let prompt = Prompt { ctx, step: Step::BlazeEnemy };
            state.special_actions.prompt = Some(AccessPrompt::new(state, prompt));
        }
    }
}

fn fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    enemy: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(fights) = state.special_actions.fights.as_mut() else { return };
    fights.fought.push(enemy);
    let ally = fights.ally;
    let (Some(ally), Some(enemy)) = (live(state, ally), live(state, enemy)) else {
        fight_done::<TRACE, R>(state, registry, trace);
        return;
    };
    let at = geometry::locations(state, &enemy).next().unwrap_or(Loc { sq: enemy.sq, region: enemy.region });
    crate::combat::spell_fight::<TRACE, R>(state, ally, enemy.id, at, registry, trace);
}

/// Combat calls this once a spell-started fight and its deaths have settled.
pub(crate) fn fight_done<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    if crate::catalog::spell_sequences::fight_done::<TRACE, R>(state, registry, trace) {
        return;
    }
    match state.special_actions.fights.as_ref() {
        Some(fights) if fights.blaze && live(state, fights.ally).is_some() => {
            next_blaze_fight::<TRACE, R>(state, registry, trace)
        }
        _ => finish::<TRACE, R>(state, registry, trace),
    }
}

/// The spell is done: the ally may now die, the card goes to its owner's cemetery.
fn finish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let fights = state.special_actions.fights.take();
    if let Some((card, owner)) = state.special_actions.physical.take() {
        state.put_in_cemetery(owner, card);
    }
    if let Some(fights) = fights
        && fights.deferred_blow != 0
    {
        crate::effects::finish_death_blows(state, fights.deferred_blow);
    }
    if state.phase != Phase::Over {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

fn holds_death(fights:&Fights)->bool{
    matches!(fights.ctx.source_card.special_action(),Some(Special::Fight{defer_death:true,..}))
}

/// A Blaze of Glory ally does not die until its fights are done.
pub(crate) fn cannot_die(state: &GameState, unit: &Unit) -> bool {
    state.special_actions.fights.as_ref().is_some_and(|fights| holds_death(fights) && fights.ally == unit.id)
}

/// Hold back a death blow to the Blaze of Glory ally's Avatar until the last fight.
pub(crate) fn defer_death_blows(state: &mut GameState, death_blows: u8) -> u8 {
    let Some(fights) = state.special_actions.fights.as_ref().filter(|fights| holds_death(fights)) else {
        return death_blows;
    };
    let Some(ally) = state.unit_index(fights.ally).map(|index| state.units[index]).filter(|unit| unit.is_avatar)
    else {
        return death_blows;
    };
    let held = death_blows & (1 << ally.controller);
    if held != 0 && let Some(fights) = state.special_actions.fights.as_mut() {
        fights.deferred_blow |= held;
    }
    death_blows & !held
}

pub(crate) fn cancel(state: &mut GameState) {
    state.special_actions.prompt = None;
    state.special_actions.fights = None;
    if let Some((card, owner)) = state.special_actions.physical.take() {
        state.put_in_cemetery(owner, card);
    }
}

/// Apply a reply to the open prompt.
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Prompt { ctx, step } = state.special_actions.prompt.as_ref().ok_or("no effect choice pending")?.payload();
    AccessPrompt::complete(&mut state.special_actions.prompt, player, action, "illegal effect choice")?;
    advance::<TRACE, R>(state, ctx, step, action, registry, trace);
    Ok(())
}

// ---------------------------------------------------------------------------
// Arctic Fox: an ability activated from the cemetery
// ---------------------------------------------------------------------------

fn cemetery_cost(state: &GameState, cemetery: &[CardId], index: usize) -> Option<u8> {
    let card = cemetery.get(index)?;
    let Special::BanishFromCemeteryForStealthAndDisableImmunity { mana } = card.special_action()? else {
        return None;
    };
    (!cemetery[..index].contains(card)).then(|| mana + crate::collection::access_cost(state))
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    let Some(avatar) = state.avatar_of(player) else { return };
    let mana = state.available_mana(player);
    if state.active_player != player || state.phase != Phase::Main { return; }
    let owner = state.effective_cemetery_owner(player);
    let cemetery = &state.players[usize::from(owner)].cemetery;
    for index in 0..cemetery.len() {
        if cemetery_cost(state, cemetery, index).is_some_and(|cost| mana >= u16::from(cost)) {
            out.push(Action::activate(avatar.id, Activation::BanishFromCemetery { owner, index }));
        }
    }
}

pub(crate) fn activate_ability<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    index: usize,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    let avatar = *state.avatar_of(player).filter(|unit| unit.id == source_id).ok_or("no avatar")?;
    if state.active_player != player || state.phase != Phase::Main {
        return Err(ActionError::RuleViolation("invalid cemetery activation"));
    }
    let owner = state.effective_cemetery_owner(player);
    let mana = cemetery_cost(state, &state.players[usize::from(owner)].cemetery, index)
        .ok_or("invalid cemetery activation")?;
    if !state.pay_mana(player, mana) {
        return Err(ActionError::InsufficientResources("insufficient mana"));
    }
    let seat = &mut state.players[usize::from(owner)];
    let fox = seat.remove_cemetery_card(index);
    seat.banished.push(fox);
    if TRACE {
        trace.push(TraceHit { card: fox, controller: player, hook_kind: HookKind::Activate });
    }
    let ctx = EffectCtx {
        source_card: fox,
        source_unit: None,
        controller: player,
        sq: avatar.sq,
        region: avatar.region,
        target_unit: None,
        target_sq: None,
    };
    open_or_pick::<TRACE, R>(state, ctx, Step::FoxAlly, registry, trace);
    Ok(())
}

/// The ally gains a Stealth mark (minions only) and a permanent "Can't be disabled".
fn grant_stealth_and_cannot_be_disabled(state: &mut GameState, id: u16) {
    let Some(index) = state.unit_index(id) else { return };
    if state.unit_cannot_be_modified(&state.units[index]) {
        return;
    }
    state.units[index].extra_keywords.0 |= Keywords::CANNOT_BE_DISABLED;
    let unit = &state.units[index];
    if !unit.is_avatar && !unit.is_disabled() {
        state.units[index].stealth = true;
    }
    state.refresh_ongoing_effects();
}

// ---------------------------------------------------------------------------
// Lucid Dreamers: casting to a void
// ---------------------------------------------------------------------------

fn is_active_dreamers(unit: &Unit) -> bool {
    matches!(unit.card.special_action(),Some(Special::CastMinionsToThisVoid{..})) && !unit.silenced && !unit.is_disabled() && !unit.marked_for_death
}

/// Void squares holding one of the player's Lucid Dreamers: where minions without Voidwalk may be cast.
pub(crate) fn dreamer_voids(state: &GameState, player: PlayerId) -> u32 {
    state
        .units
        .iter()
        .filter(|unit| unit.controller == player && unit.region == Region::Void && is_active_dreamers(unit))
        .fold(0, |mask, unit| mask | bit(unit.sq))
}

/// A minion cast to a Dreamers void will be granted Voidwalk as it enters.
pub(crate) fn note_minion_cast(state: &mut GameState, player: PlayerId, card: CardId, dest: Loc) {
    let dreamed = dest.region == Region::Void
        && !card.def().keywords.has(Keywords::VOIDWALK)
        && state.units.iter().any(|u|u.controller==player && u.region==Region::Void && u.sq==dest.sq && is_active_dreamers(u) && matches!(u.card.special_action(),Some(Special::CastMinionsToThisVoid{grant_voidwalk:true})));
    state.special_actions.dream_cast = dreamed.then_some((card, player, dest));
}

pub(crate) fn on_cast_entry(state: &mut GameState, id: u16, card: CardId, player: PlayerId, dest: Loc) {
    if state.special_actions.dream_cast == Some((card, player, dest)) {
        state.special_actions.dream_cast = None;
        grant_voidwalk_until_exit(state, id);
    }
}

/// Megamoeba leaves the void only when no part of it is there.
fn partly_in_void(state: &GameState, unit: &Unit) -> bool {
    geometry::locations(state, unit).any(|at| at.region == Region::Void || geometry::is_void_site(state, at.sq))
}

pub(crate) fn grant_voidwalk_until_exit(state: &mut GameState, id: u16) {
    if !state.special_actions.voidwalk_until_exit.contains(&id) {
        state.special_actions.voidwalk_until_exit.push(id);
    }
}

pub(crate) fn temporary_voidwalk(state: &GameState, unit: &Unit) -> bool {
    state.special_actions.voidwalk_until_exit.contains(&unit.id)
        && partly_in_void(state, unit)
}

pub(crate) fn prune_voidwalk(state: &mut GameState) {
    let mut grants = std::mem::take(&mut state.special_actions.voidwalk_until_exit);
    grants.retain(|&id| state.unit_index(id).is_some_and(|index| {
        let unit = &state.units[index];
        partly_in_void(state, unit)
    }));
    state.special_actions.voidwalk_until_exit = grants;
}

// ---------------------------------------------------------------------------
// Pass-plug Serpent: a trigger on an enemy's arrival and a forced unburrow
// ---------------------------------------------------------------------------

fn is_active_serpent(unit: &Unit) -> bool {
    matches!(unit.card.special_action(),Some(Special::MayUnburrowOnEnemyEntry{..})) && !unit.silenced && !unit.is_disabled() && !unit.marked_for_death
}

/// Whether the serpent may unburrow onto `to`: underground, and `to` a nearby allied land site's surface.
fn serpent_can_unburrow(state: &GameState, serpent: &Unit, to: Loc) -> bool {
    to.region == Region::Surface
        && is_active_serpent(serpent)
        && serpent.region == Region::Underground
        && state.terrain_masks().land & bit(to.sq) != 0
        && state.sites[usize::from(to.sq)]
            .is_some_and(|site| !site.is_rubble && (site.controller == serpent.controller || matches!(serpent.card.special_action(),Some(Special::MayUnburrowOnEnemyEntry{allied_site:false}))))
        && nearby_mask(serpent.sq, state.edges_connected()) & bit(to.sq) != 0
}

/// An enemy arrives at a surface location. Each underground Pass-plug Serpent nearby may unburrow there.
/// Returns true when a prompt was opened and the arriving movement must wait for it.
pub(crate) fn on_arrival(state: &mut GameState, id: u16, from: Loc, to: Loc) -> bool {
    if from == to || to.region != Region::Surface || state.phase == Phase::Over {
        return false;
    }
    let Some(entrant) = live(state, id) else { return false };
    let mut serpents: Vec<(u16, Loc)> = state
        .units
        .iter()
        .filter(|serpent| serpent.controller != entrant.controller && serpent_can_unburrow(state, serpent, to))
        .map(|serpent| (serpent.id, to))
        .collect();
    if serpents.is_empty() {
        return false;
    }
    serpents.reverse();
    state.special_actions.serpents = serpents;
    offer_next_serpent(state);
    crate::resolution::death::executing_wave(state) || crate::resolution::death::wait_for_arrival(state)
}

/// Ask the controller of the next serpent in the queue that can still unburrow.
fn offer_next_serpent(state: &mut GameState) {
    while let Some((id, to)) = state.special_actions.serpents.pop() {
        let Some(serpent) = live(state, id).filter(|serpent| serpent_can_unburrow(state, serpent, to)) else {
            continue;
        };
        let ctx = EffectCtx {
            source_card: serpent.card,
            source_unit: Some(id),
            controller: serpent.controller,
            sq: serpent.sq,
            region: serpent.region,
            target_unit: None,
            target_sq: Some(to.sq),
        };
        let prompt = Prompt { ctx, step: Step::Unburrow { serpent: id, to } };
        state.special_actions.prompt = Some(AccessPrompt::new(state, prompt));
        return;
    }
}

/// The fewest underground steps to the site, then up onto the surface there.
fn unburrow_path(state: &GameState, serpent: &Unit, site: u8) -> Option<crate::movement::MovePath> {
    let terrain = state.terrain_masks();
    let start = Loc { sq: serpent.sq, region: Region::Underground };
    let mut parents: Vec<(Loc, Option<usize>)> = vec![(start, None)];
    let mut next = 0;
    while next < parents.len() {
        let (here, _) = parents[next];
        if here.sq == site {
            let mut steps = vec![Loc { sq: site, region: Region::Surface }];
            let mut cursor = Some(next);
            while let Some(index) = cursor {
                let (loc, parent) = parents[index];
                if parent.is_some() {
                    steps.insert(0, loc);
                }
                cursor = parent;
            }
            return crate::movement::MovePath::from_steps(&steps);
        }
        let unit_here = geometry::at_anchor(serpent, here);
        for step in crate::movement::steps_from(state, &unit_here, terrain) {
            if step.region == Region::Underground && !parents.iter().any(|(seen, _)| *seen == step) {
                parents.push((step, Some(next)));
            }
        }
        next += 1;
    }
    None
}

fn unburrow<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    to: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(serpent) = live(state, id).filter(|serpent| serpent_can_unburrow(state, serpent, to)) else {
        return;
    };
    if let Some(path) = unburrow_path(state, &serpent, to.sq) {
        if TRACE {
            trace.push(TraceHit { card: serpent.card, controller: serpent.controller, hook_kind: HookKind::Activate });
        }
        crate::movement::walk::<TRACE, R>(state, id, path, registry, trace);
    }
}

// ---------------------------------------------------------------------------
// Bodach Bogeyman: carrying enemy minions
// ---------------------------------------------------------------------------

use crate::ecs::attachment::UnitTransport;

/// Whether `rider` can be picked up by `carrier`. Ordinary carriers need a shared location.
/// The Bogeyman reaches adjacent weaker enemies that could enter its location.
pub(crate) fn within_pickup_reach(
    state: &GameState,
    permission: UnitTransport,
    carrier: &Unit,
    rider: &Unit,
) -> bool {
    let UnitTransport::AdjacentEnemies{weaker_only,..}=permission else {
        return geometry::units_share_location(state, rider, carrier);
    };
    if (weaker_only && state.unit_power(rider) >= state.unit_power(carrier)) || !geometry::in_proximity(state, carrier, rider, false) {
        return false;
    }
    if geometry::units_share_location(state, rider, carrier) {
        return true;
    }
    let dest = Loc { sq: carrier.sq, region: carrier.region };
    !crate::movement::protected_from_forced_move(state, carrier.controller, rider)
        && crate::movement::steps_from(state, rider, state.terrain_masks()).any(|step| step == dest)
}

/// Enemy minions are disabled while a Bogeyman that can still carry holds them.
pub(crate) fn carried_enemy_disabled(state: &GameState, unit: &Unit) -> bool {
    unit.carried_by
        .and_then(|id| state.unit_index(id))
        .map(|slot| &state.units[slot])
        .is_some_and(|carrier| {
            carrier.controller != unit.controller
                && matches!(UnitTransport::of(state, carrier),Some(UnitTransport::AdjacentEnemies{disable:true,..}))
        })
}

/// Pick up from every adjacent location at once, forcing each pickup to the Bogeyman's location.
/// Returns false when the carrier is not a Bogeyman and the ordinary pickup applies.
pub(crate) fn pick_up_enemies<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    unit_id: u16,
    artifacts: u16,
    units: u64,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<bool, &'static str> {
    let index = state.unit_index(unit_id).ok_or("no unit")?;
    let carrier = state.units[index];
    if carrier.controller != player {
        return Err("unit not controlled by this player");
    }
    if !matches!(UnitTransport::of(state, &carrier),Some(UnitTransport::AdjacentEnemies{..})) {
        return Ok(false);
    }
    let (reachable, _) = crate::actions::unit_cargo_choices(state, &carrier);
    if units & !reachable != 0 {
        return Err("cannot move the selected passengers");
    }
    if artifacts != 0 && artifacts & !crate::actions::artifact_choices(state, &carrier).0 != 0 {
        return Err("cannot move the selected artifacts");
    }
    let here = Loc { sq: carrier.sq, region: carrier.region };
    // The Bogeyman is not at rest until everything is picked up. A Hillock
    // Basilisk arrives disabled, before it could disable him.
    crate::resting::mark(state, unit_id);
    let moves = crate::catalog::site_triggers::leave_together(state, |state| {
        let mut moves = crate::movement::ForcedMoves::new();
        for slot in (0..state.units.len()).filter(|slot| units & (1 << slot) != 0) {
            if !geometry::units_share_location(state, &state.units[slot], &carrier) {
                moves.extend_from_slice(&crate::catalog::cage::teleport_unit_with_moves(state, slot, here));
            }
        }
        moves
    });
    crate::ecs::attachment::plan_cargo(state, index, artifacts, units, true)
        .map_err(|_| "invalid cargo attachment")?
        .commit();
    if artifacts != 0 {
        crate::catalog::equipment_rules::on_artifacts_picked_up(state, player, artifacts);
    }
    if moves.is_empty() {
        crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
    } else {
        crate::catalog::cage::Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
    }
    Ok(true)
}
