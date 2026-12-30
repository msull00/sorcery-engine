//! Cards that borrow printed abilities (see `abilities_layer`).
//!
//! The Pallid Bust keeps the card its Genesis banished. A minion carrying it borrows that card's
//! printed abilities and has its printed minion types.

use crate::engine::Activation;
use crate::engine::CemeteryCard;
use crate::abilities_layer::{CardList, GrantDuration, grant_abilities};
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::effects::{EffectCtx, HookKind, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::generated_rule_permissions::borrowing::{Borrow::*, Lifetime};
use crate::ecs::site_genesis::Occurrence;

impl From<Lifetime> for GrantDuration {
    fn from(value: Lifetime) -> Self {
        match value {
            Lifetime::ThisTurn => Self::ThisTurn,
            Lifetime::Mask => Self::Mask,
        }
    }
}
use crate::state::{GameState, PlayerId, Unit};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Choose a dead minion to banish. Declining is possible when access costs mana.
    Bust { player: PlayerId, artifact: u16, cost: u8 },
    /// Bladedancer: take a step, offered as `MoveByPath`, or decline with `ChooseEntity { entity_id: None }`.
    BladeStep { player: PlayerId, unit: u16 },
    /// Bladedancer: attack a unit at her new location, offered as `AttackUnit` or `AttackUnitAt`,
    /// or decline with `ChooseEntity { entity_id: None }`.
    BladeAttack { player: PlayerId, unit: u16 },
    /// Choose the first fighter or decline.
    LiesFirst { player: PlayerId, lord: u16 },
    /// Lord of Lies: choose the second fighter at the same nearby location.
    LiesSecond { player: PlayerId, lord: u16, first: u16 },
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// (Pallid Bust artifact, the minion card it banished).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    busts: Vec<(u16, CardId)>,
    /// Each player's set-aside Unique Dragon.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "is_unset"))]
    pub(crate) set_aside: [Option<CardId>; 2],
    /// (Dragonlord, turn) pairs that used the ability.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    dragonlord_used: Vec<(u16, u16)>,
    /// (Realm-Eater, sites eaten and not yet digested).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    eaten: Vec<(u16, u8)>,
    /// (Realm-Eater, site) strikes waiting for the attack on the site to finish resolving.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    devour: Vec<(u16, Occurrence, bool)>,
    /// Bladedancers that made their first attack this turn and have not finished the follow-up.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    blades: Vec<Blade>,
    /// Minions that entered a Saintweald; their Deathrites fire as Genesis once nothing is pending.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    saintweald: Vec<(u16, CardId)>,
    /// (Lord of Lies, turn) pairs that used the once-per-turn fight.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    lies_used: Vec<(u16, u16)>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Blade {
    unit: u16,
    turn: u16,
    /// False while the step is still to be offered, true once it was taken.
    stepped: bool,
}

#[cfg(feature = "ecs-replay")]
fn is_unset(set_aside: &[Option<CardId>; 2]) -> bool {
    set_aside.iter().all(Option::is_none)
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.busts.is_empty()
            && self.set_aside.iter().all(Option::is_none)
            && self.dragonlord_used.is_empty()
            && self.eaten.is_empty()
            && self.devour.is_empty()
            && self.blades.is_empty()
            && self.saintweald.is_empty()
            && self.lies_used.is_empty()
    }
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Bust { player, .. }
            | Self::BladeStep { player, .. }
            | Self::BladeAttack { player, .. }
            | Self::LiesFirst { player, .. }
            | Self::LiesSecond { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::BladeStep { unit, .. } => {
                for to in blade_steps(state, unit) {
                    if let Some(path) = crate::movement::MovePath::from_steps(&[to]) {
                        offer(Action::MoveByPath { unit_id: unit, path, attack: None });
                    }
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::BladeAttack { unit, .. } => {
                for action in blade_attacks(state, unit) {
                    offer(action);
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::LiesFirst { lord, .. } => {
                offer(Action::ChooseTarget { target_id: None });
                for a in fighter_choices(state, lord, None) {
                    offer(Action::ChooseTarget { target_id: Some(a) });
                }
            }
            Self::LiesSecond { lord, first, .. } => {
                offer(Action::ChooseTarget { target_id: None });
                for b in fighter_choices(state, lord, Some(first)) {
                    offer(Action::ChooseTarget { target_id: Some(b) });
                }
            }
            Self::Bust { cost, .. } => {
                if cost > 0 {
                    offer(Action::ChooseCemeteryCard { card: None });
                }
                if state.available_mana(player) >= u16::from(cost) {
                    for (source, _) in crate::cemetery::dead_minions(state, player) {
                        offer(Action::ChooseCemeteryCard { card: Some(source) });
                    }
                }
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.borrowed_abilities.prompt = None;
}

/// Genesis abilities owned by this module. Returns true when the card is handled here.
pub(crate) fn genesis<const TRACE: bool>(
    state: &mut GameState, ctx: &EffectCtx, trace: &mut Vec<TraceHit>,
) -> bool {
    if matches!(ctx.source_card.borrowing(), Some(BanishDeadMinion { .. })) {
            TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
            let busts = &state.borrowed_abilities.busts;
            let entered = state
                .artifacts
                .iter()
                .rev()
                .find(|a| a.card == ctx.source_card && a.sq == ctx.sq && a.region == ctx.region && !busts.iter().any(|b| b.0 == a.id))
                .map(|a| a.id);
            if let Some(artifact) = entered {
                let player = ctx.controller;
                let prompt = Prompt::Bust { player, artifact, cost: crate::collection::access_cost(state) };
                let mut choices = 0;
                prompt.actions(state, player, |action| {
                    choices += usize::from(matches!(action, Action::ChooseCemeteryCard { card: Some(_) }));
                });
                if choices > 0 {
                    state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
                }
            }
            true
    } else {
        false
    }
}

/// Applies the answer to the pending prompt.
pub(crate) fn respond<const TRACE: bool, R: crate::effects::ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.borrowed_abilities.prompt, player, action,
        "no choice pending", "invalid choice",
    )?;
    match (payload, action) {
        (Prompt::BladeStep { unit, .. }, Action::MoveByPath { path, .. }) => {
            if let Some(blade) = state.borrowed_abilities.blades.iter_mut().find(|b| b.unit == unit) {
                blade.stepped = true;
            }
            crate::movement::walk::<TRACE, R>(state, unit, path, registry, trace);
        }
        (Prompt::BladeAttack { unit, .. }, Action::AttackUnit { target_id, .. }) => {
            blade_attack::<TRACE, R>(state, unit, crate::combat::AttackTarget::Unit(target_id), registry, trace);
        }
        (Prompt::BladeAttack { unit, .. }, Action::AttackUnitAt { target_id, at, .. }) => {
            blade_attack::<TRACE, R>(state, unit, crate::combat::AttackTarget::UnitAt { unit_id: target_id, at }, registry, trace);
        }
        (Prompt::BladeStep { unit, .. } | Prompt::BladeAttack { unit, .. }, Action::ChooseEntity { entity_id: None }) => {
            state.borrowed_abilities.blades.retain(|b| b.unit != unit);
        }
        (Prompt::LiesFirst { .. } | Prompt::LiesSecond { .. }, Action::ChooseTarget { target_id: None }) => {}
        (Prompt::LiesFirst { lord, .. }, Action::ChooseTarget { target_id: Some(first) }) => {
            let prompt = Prompt::LiesSecond { player, lord, first };
            state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
        }
        (Prompt::LiesSecond { lord, first, .. }, Action::ChooseTarget { target_id: Some(second) }) => {
            let (a, b) = (state.unit_index(first), state.unit_index(second));
            if let (Some(a), Some(b)) = (a, b) {
                let source = &state.units[state.unit_index(lord).ok_or("missing unit")?];
                let actor = source.controller;
                if let Some(at) = lies_location(state, source, &state.units[a], &state.units[b]) {
                    let turn = state.turn;
                    state.borrowed_abilities.lies_used.retain(|&(_, t)| t == turn);
                    state.borrowed_abilities.lies_used.push((lord, turn));
                    // Both units are targeted at commitment. Resolve both Wards even if
                    // one prevents the pair from fighting.
                    let first_blocked = crate::effects::unit_ward_blocks(&mut state.units[a], actor);
                    let second_blocked = crate::effects::unit_ward_blocks(&mut state.units[b], actor);
                    if !first_blocked && !second_blocked {
                        let attacker = state.units[a];
                        crate::combat::spell_fight::<TRACE, R>(state, attacker, second, at, registry, trace);
                    }
                }
            }
        }
        (Prompt::Bust { .. }, Action::ChooseCemeteryCard { card: None }) => {}
        (
            Prompt::Bust { artifact, cost, .. },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
        ) => {
            state.pay_mana(player, cost);
            if let Some(card) = crate::catalog::minion_conditions::banish_cemetery_card(state, owner, index) {
                state.borrowed_abilities.busts.push((artifact, card));
                state.refresh_ongoing_effects();
            }
        }
        _ => unreachable!("validated choice"),
    }
    Ok(())
}

/// The minion cards a unit borrows from Pallid Busts it carries.
fn bust_cards(state: &GameState, unit: &Unit, types_only: bool) -> CardList {
    let mut out = CardList::new();
    if unit.is_avatar {
        return out;
    }
    for artifact in state.active_bearer_artifacts(unit) {
        if (!types_only || matches!(artifact.card.borrowing(), Some(BanishDeadMinion { grant_types: true })))
            && let Some(&(_, card)) = state.borrowed_abilities.busts.iter().find(|b| b.0 == artifact.id)
            && card.def().cast_type() == CardType::Minion
        {
            out.push(card);
        }
    }
    out
}

#[inline]
pub(crate) fn may_derive(state: &GameState, unit: &Unit) -> bool {
    !state.borrowed_abilities.busts.is_empty() || is_vivien(unit)
}

/// Cards `unit` borrows abilities from by rule, not by a stored grant.
pub(crate) fn derived_grants(state: &GameState, unit: &Unit, out: &mut CardList) {
    if !state.borrowed_abilities.busts.is_empty() {
        out.extend(bust_cards(state, unit, false));
    }
    if is_vivien(unit) {
        out.extend(vivien_cards(state, unit));
    }
}

/// Vivien has the Genesis of each caster, so 2 copies of a card give her both. These are the copies
/// after the first, which `abilities_layer::granted` leaves out. No printed Spellcaster has a Deathrite.
fn repeated_grants(state: &GameState, unit: &Unit) -> CardList {
    let mut seen = CardList::new();
    let mut repeats = CardList::new();
    if is_vivien(unit) && !unit.silenced {
        for card in vivien_cards(state, unit) {
            if seen.contains(&card) { repeats.push(card) } else { seen.push(card) }
        }
    }
    repeats
}

/// Cards whose Genesis `unit` has as it enters, besides its own. Avatars print none.
pub(crate) fn entry_grants(state: &GameState, unit: &Unit) -> CardList {
    let mut out = CardList::new();
    if is_vivien(unit) {
        out = crate::abilities_layer::granted(state, unit);
        out.extend(repeated_grants(state, unit));
    }
    out.retain(|card| card.def().card_type == CardType::Minion && unit.inherited.is_none_or(|(_, own)| own != *card));
    out
}

/// True when any derived rule could be in play.
pub(crate) fn derives_any(state: &GameState) -> bool {
    !state.borrowed_abilities.busts.is_empty() || state.units.iter().any(is_vivien)
}

/// Minion types the unit has because of a Pallid Bust it carries.
pub(crate) fn bust_types(state: &GameState, unit: &Unit) -> u32 {
    if state.borrowed_abilities.busts.is_empty() {
        return 0;
    }
    bust_cards(state, unit, true).into_iter().fold(0, |acc, card| acc | crate::generated_cards::MINION_TYPES[card.0 as usize])
}

// --- Dragonlord ---

/// Install a reference once for a manually constructed study. Hosted games
/// select it through GameConfig before the opening hand is dealt.
pub fn set_aside_dragon(state: &mut GameState, player: PlayerId, card: CardId) -> bool {
    let slot = usize::from(player);
    if slot >= state.players.len() || state.borrowed_abilities.set_aside[slot].is_some() {
        return false;
    }
    let Some(avatar) = state.avatar_of(player) else { return false };
    if crate::deck::DeckRules::validate_reference(avatar.card, Some(card)).is_err() {
        return false;
    }
    state.borrowed_abilities.set_aside[slot] = Some(card);
    true
}

/// The Dragon `player`'s Dragonlord can borrow now, if the ability is available.
fn dragonlord_dragon(state: &GameState, player: PlayerId, unit: &Unit) -> Option<(CardId, u8, Lifetime)> {
    let SetAsideDragon { mana, threshold, until, .. } = unit.card.borrowing()? else { return None };
    if state.active_player != player
        || state.phase != crate::state::Phase::Main
        || unit.controller != player
        || !unit.is_avatar
        || unit.silenced
        || unit.is_disabled()
        || state.borrowed_abilities.dragonlord_used.contains(&(unit.id, state.turn))
    {
        return None;
    }
    let dragon = state.borrowed_abilities.set_aside[usize::from(player)]?;
    ((!threshold || state.thresholds_of(player).meets(dragon.def().thresholds))
        && state.available_mana(player) >= u16::from(mana)).then_some((dragon, mana, until))
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for unit in &state.units {
        offer_host(state, player, unit, out);
    }
}

pub(crate) fn offer_host(state: &GameState, player: PlayerId, unit: &Unit, out: &mut Vec<Action>) {
    if lies_ready(state, player, unit) {
        out.push(Action::activate(unit.id, Activation::StartFight));
    }
    if !unit.is_avatar || unit.controller != player { return; }
    if digest_ready(state, player, unit) {
        out.push(Action::activate(unit.id, Activation::DigestSite));
    }
    if mask_cost(state, player, unit).is_some() {
        for index in imposter_masks(&state.players[usize::from(player)].collection) {
            out.push(Action::activate(unit.id, Activation::BanishForAbilities { index }));
        }
    }
    if dragonlord_dragon(state, player, unit).is_some() {
        out.push(Action::activate(unit.id, Activation::BorrowSetAside));
    }
}

pub(crate) fn activate_ability<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    ability: Activation,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let index = state.unit_index(source_id).ok_or("missing unit")?;
    let unit = state.units[index];
    match ability {
        Activation::StartFight if lies_ready(state, player, &unit) => {
            let prompt = Prompt::LiesFirst { player, lord: source_id };
            state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
        }
        Activation::DigestSite if digest_ready(state, player, &unit) => {
            let Some(DestroyStruckSite { digest, .. }) = unit.card.borrowing() else {
                return Err("invalid digest source");
            };
            state.units[index].tapped = true;
            state.borrowed_abilities.eaten.retain_mut(|(id, count)| {
                if *id != source_id { return true; }
                *count = count.saturating_sub(digest);
                *count != 0
            });
            state.refresh_ongoing_effects();
        }
        Activation::BanishForAbilities { index } => {
            let (mana, until) = mask_cost(state, player, &unit).ok_or("invalid mask source")?;
            let seat = usize::from(player);
            if !imposter_masks(&state.players[seat].collection).any(|slot| slot == index) {
                return Err("invalid collection choice");
            }
            state.record_mana_spent(player, mana);
            let mask = state.players[seat].collection.remove(index);
            state.players[seat].banished.push(mask);
            grant_abilities(state, source_id, mask, until.into());
        }
        Activation::BorrowSetAside => {
            let (card, mana, until) = dragonlord_dragon(state, player, &unit).ok_or("illegal ability")?;
            if !state.pay_mana(player, mana) {
                return Err("insufficient mana");
            }
            let turn = state.turn;
            state.borrowed_abilities.dragonlord_used.retain(|&(_, t)| t == turn);
            state.borrowed_abilities.dragonlord_used.push((source_id, turn));
            grant_abilities(state, source_id, card, until.into());
        }
        _ => return Err("illegal ability"),
    }
    TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
    Ok(())
}

fn mask_cost(state: &GameState, player: PlayerId, unit: &Unit) -> Option<(u16, Lifetime)> {
    let BanishAvatar { mana, until } = unit.card.borrowing()? else { return None };
    let cost = u16::from(mana) + u16::from(crate::collection::access_cost(state));
    (state.active_player == player
        && state.phase == crate::state::Phase::Main
        && unit.controller == player
        && unit.is_avatar
        && !unit.silenced
        && !unit.is_disabled()
        && state.available_mana(player) >= cost)
        .then_some((cost, until))
}

/// First occurrence of each avatar in the acting player's collection.
fn imposter_masks(collection: &[CardId]) -> impl Iterator<Item = usize> {
    collection.iter().enumerate().filter_map(|(slot, card)| {
        (card.def().card_type == CardType::Avatar && !collection[..slot].contains(card)).then_some(slot)
    })
}

// --- Realm-Eater ---

fn eaten_by(state: &GameState, unit: u16) -> u8 {
    state.borrowed_abilities.eaten.iter().find(|e| e.0 == unit).map_or(0, |e| e.1)
}

/// Realm-Eater's digest: tap to remove one eaten site's immobility.
fn digest_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    state.active_player == player
        && state.phase == crate::state::Phase::Main
        && unit.controller == player
        && unit.is_avatar
        && !unit.tapped
        && !unit.silenced
        && !unit.is_disabled()
        && matches!(unit.card.borrowing(), Some(DestroyStruckSite { digest: 1.., .. }))
        && eaten_by(state, unit.id) > 0
}

/// A unit struck an undefended site. A Realm-Eater destroys it once the attack has resolved.
pub(crate) fn on_site_struck(state: &mut GameState, attacker: u16, sq: u8) {
    let Some(host) = state.unit_index(attacker).map(|i| &state.units[i]) else { return };
    if !host.is_avatar || host.silenced || host.is_disabled() { return; }
    let Some(site) = state.sites[usize::from(sq)].filter(|site| !site.is_rubble) else { return };
    for card in crate::abilities_layer::cards(state, host) {
        if let Some(DestroyStruckSite { immobilize, .. }) = card.borrowing() {
            state.borrowed_abilities.devour.push((attacker, site.into(), immobilize));
            break;
        }
    }
}

/// Destroys the sites Realm-Eaters struck, once nothing else is pending.
pub(crate) fn after_action<const TRACE: bool, R: crate::effects::ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let idle = |state: &GameState| {
        state.phase != crate::state::Phase::Over
            && state.battle.is_none()
            && state.site_attack.is_none()
            && state.death_flow.is_none()
            && !state.has_pending_response()
            && crate::ecs::interrupt::Window::pending(state).is_none()
    };
    while !state.borrowed_abilities.saintweald.is_empty() && idle(state) {
        let (id, card) = state.borrowed_abilities.saintweald.remove(0);
        let Some(unit) = state.unit_index(id).map(|i| state.units[i]) else { continue };
        crate::engine::fire_deathrite::<TRACE, R>(state, Unit { card, ..unit }, registry, trace);
        if !idle(state) { return; }
        crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    if !state.borrowed_abilities.blades.is_empty() && idle(state) {
        open_blade_prompt(state);
    }
    while !state.borrowed_abilities.devour.is_empty()
        && state.phase != crate::state::Phase::Over
        && state.site_attack.is_none()
        && state.death_flow.is_none()
        && !state.has_pending_response()
        && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        let (eater, occurrence, immobilize) = state.borrowed_abilities.devour.remove(0);
        let Some(controller) = state.unit_index(eater).map(|i| state.units[i].controller) else { continue };
        if let Some(site) = occurrence.find(state).filter(|site| !site.is_rubble) {
            crate::effects::destroy_site::<TRACE>(state, site.sq, controller, trace);
            if !immobilize { continue; }
            match state.borrowed_abilities.eaten.iter_mut().find(|e| e.0 == eater) {
                Some(entry) => entry.1 += 1,
                None => state.borrowed_abilities.eaten.push((eater, 1)),
            }
            state.refresh_ongoing_effects();
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
}

/// Keywords a Realm-Eater has from the sites it has eaten and not digested.
pub(crate) fn eaten_keywords(state: &GameState, unit: &Unit) -> u32 {
    if state.borrowed_abilities.eaten.is_empty() || eaten_by(state, unit.id) == 0 {
        return 0;
    }
    crate::cards::Keywords::IMMOBILE
}

// --- Bladedancer ---

/// A Bladedancer is about to make an attack. Her first attack each turn earns the follow-up.
pub(crate) fn on_attack_declared(state: &mut GameState, index: usize) {
    let unit = state.units[index];
    if unit.turn_actions & Unit::ATTACKED == 0
        && unit.is_avatar
        && crate::abilities_layer::has_rule(state, &unit, |card| matches!(card.borrowing(), Some(StepAfterFirstAttack { .. })))
    {
        let turn = state.turn;
        state.borrowed_abilities.blades.retain(|b| b.turn == turn && b.unit != unit.id);
        state.borrowed_abilities.blades.push(Blade { unit: unit.id, turn, stepped: false });
    }
}

fn blade_steps(state: &GameState, unit: u16) -> impl Iterator<Item = crate::grid::Loc> + '_ {
    state.unit_index(unit).into_iter().flat_map(move |i| {
        crate::movement::steps_from(state, &state.units[i], state.terrain_masks())
    })
}

fn blade_attacks(state: &GameState, unit: u16) -> impl Iterator<Item = Action> + '_ {
    use crate::combat::AttackTarget;
    state.unit_index(unit).into_iter().flat_map(move |i| {
        let attacker = &state.units[i];
        let anchor = crate::grid::Loc { sq: attacker.sq, region: attacker.region };
        crate::combat::attack_targets(state, attacker, anchor).filter_map(move |target| match target {
            AttackTarget::Unit(target_id) => Some(Action::AttackUnit { attacker_id: unit, target_id }),
            AttackTarget::UnitAt { unit_id, at } => {
                Some(Action::AttackUnitAt { attacker_id: unit, target_id: unit_id, at })
            }
            _ => None,
        })
    })
}

/// The extra attack is a real attack. Bladedancer is already tapped from her first one.
fn blade_attack<const TRACE: bool, R: crate::effects::ScriptRegistry>(
    state: &mut GameState, unit: u16, target: crate::combat::AttackTarget, registry: &R, trace: &mut Vec<TraceHit>,
) {
    state.borrowed_abilities.blades.retain(|b| b.unit != unit);
    if let Some(index) = state.unit_index(unit) {
        crate::combat::begin_attack::<TRACE, R>(state, index, target, registry, trace);
    }
}

/// Offers the next Bladedancer follow-up once the attack that earned it has finished.
fn open_blade_prompt(state: &mut GameState) {
    let turn = state.turn;
    state.borrowed_abilities.blades.retain(|b| b.turn == turn);
    while let Some(&blade) = state.borrowed_abilities.blades.first() {
        let live = state.unit_index(blade.unit).map(|i| state.units[i]).filter(|u| {
            u.is_alive() && u.is_avatar && !u.silenced && !u.is_disabled()
                && crate::abilities_layer::has_rule(state, u, |card| matches!(card.borrowing(), Some(StepAfterFirstAttack { may_attack }) if !blade.stepped || may_attack))
        });
        let prompt = live.and_then(|u| {
            if blade.stepped {
                blade_attacks(state, u.id).next().is_some().then_some(Prompt::BladeAttack { player: u.controller, unit: u.id })
            } else {
                blade_steps(state, u.id).next().is_some().then_some(Prompt::BladeStep { player: u.controller, unit: u.id })
            }
        });
        match prompt {
            Some(prompt) => {
                state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
                return;
            }
            None => {
                state.borrowed_abilities.blades.remove(0);
            }
        }
    }
}

// --- Saintweald ---

/// A minion's Genesis is firing. At a Saintweald its Deathrite fires as well.
pub(crate) fn note_genesis(state: &mut GameState, ctx: &EffectCtx) {
    let Some(id) = ctx.source_unit else { return };
    if ctx.source_card.def().cast_type() != CardType::Minion {
        return;
    }
    let Some(unit) = state.unit_index(id).map(|i| state.units[i]) else { return };
    if unit.card != ctx.source_card {
        return;
    }
    let here = state.sites[usize::from(unit.sq)].is_some_and(|site| {
        !site.is_rubble && matches!(site.card.borrowing(), Some(RepeatDeathrite { surface_only }) if !surface_only || unit.region == crate::grid::Region::Surface) && crate::catalog::sites_auras::site_active(state, &site)
    });
    if here {
        for definition in crate::abilities_layer::cards(state, &unit) {
            // A combined trigger already fires on entry. Giving it Genesis
            // again does not create a second instance of the same ability.
            if !definition.has_combined_genesis_deathrite() {
                state.borrowed_abilities.saintweald.push((id, definition));
            }
        }
    }
}

// --- Lord of Lies ---

fn lies_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    state.active_player == player
        && state.phase == crate::state::Phase::Main
        && unit.controller == player
        && !unit.is_avatar
        && !unit.silenced
        && !unit.is_disabled()
        && matches!(unit.card.borrowing(), Some(FightOtherUnits { .. }))
        && !state.borrowed_abilities.lies_used.contains(&(unit.id, state.turn))
        && fighter_choices(state, unit.id, None).next().is_some()
}

/// The location where `a` and `b` share a spot nearby the Lord, if they can be made to fight.
fn lies_location(state: &GameState, lord: &Unit, a: &Unit, b: &Unit) -> Option<crate::grid::Loc> {
    use crate::ecs::geometry;
    if a.id == b.id || a.id == lord.id || b.id == lord.id {
        return None;
    }
    if !state.can_target_unit(lord, a) || !state.can_target_unit(lord, b) {
        return None;
    }
    let wrap = state.edges_connected();
    let adjacent = matches!(lord.card.borrowing(), Some(FightOtherUnits { adjacent_only: true }));
    geometry::locations(state, a).find(|&at| {
        geometry::occupies(state, b, at)
            && geometry::locations(state, lord)
                .any(|from| from.region == at.region && (!adjacent || from.sq != at.sq) && crate::grid::nearby_mask(from.sq, wrap) & (1 << at.sq) != 0)
    })
}

/// Iterate in realm order and stop at the first legal partner for each first choice.
fn fighter_choices(state: &GameState, source: u16, first: Option<u16>) -> impl Iterator<Item = u16> + '_ {
    let source = state.unit_index(source).map(|i| &state.units[i]);
    let partner = first.map(|id| state.unit_index(id));
    state.units.iter().filter_map(move |candidate| {
        let lord = source?;
        let legal = match partner {
            None => state.units.iter().any(|other| lies_location(state, lord, candidate, other).is_some()),
            Some(index) => lies_location(state, lord, &state.units[index?], candidate).is_some(),
        };
        legal.then_some(candidate.id)
    })
}

// --- Vivien the Enchantress ---

fn is_vivien(unit: &Unit) -> bool {
    matches!(unit.card.borrowing(), Some(PrintedInRealm { .. }))
}

/// Cards of the other Avatars and printed Spellcasters in the realm, wherever Vivien is, 1 for each unit.
fn vivien_cards(state: &GameState, vivien: &Unit) -> CardList {
    let mut out = CardList::new();
    let Some(PrintedInRealm { avatars, spellcasters }) = vivien.card.borrowing() else { return out };
    for other in &state.units {
        let card = other.card;
        let printed_spellcaster = card.def().keywords.has(crate::cards::Keywords::SPELLCASTER);
        if other.id != vivien.id && !is_vivien(other) && ((avatars && other.is_avatar) || (spellcasters && printed_spellcaster)) {
            out.push(card);
        }
    }
    out
}
