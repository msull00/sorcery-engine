//! Cards that borrow printed abilities (see `abilities_layer`).
//!
//! The Pallid Bust keeps the card its Genesis banished. A minion carrying it borrows that card's
//! printed abilities and has its printed minion types.

use crate::game::ActionError;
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
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Choose a dead minion to banish. Declining is possible when access costs mana.
    Bust { player: PlayerId, artifact: u16, cost: u8 },
    /// Bladedancer: take a step, offered as `MoveByPath`, or decline with `ChooseEntity { entity_id: None }`.
    BladeStep { player: PlayerId, unit: u16 },
    /// Bladedancer: attack a unit at her new location, offered as `AttackUnit` or `AttackUnitAt`,
    /// or decline with `ChooseEntity { entity_id: None }`.
    BladeAttack { player: PlayerId, unit: u16 },
    /// Choose the first fighter or decline. `card` has the ability that `lord` uses.
    LiesFirst { player: PlayerId, lord: u16, card: CardId },
    /// Lord of Lies: choose the second fighter at the same nearby location.
    LiesSecond { player: PlayerId, lord: u16, card: CardId, first: u16 },
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// (Pallid Bust artifact, the minion card it banished).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) busts: Vec<(u16, CardId)>,
    /// Each player's set-aside Unique Dragon.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "is_unset"))]
    pub(crate) set_aside: [Option<CardId>; 2],
    /// (Realm-Eater, sites eaten and not yet digested).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) eaten: Vec<(u16, u8)>,
    /// (Realm-Eater, site) strikes waiting for the attack on the site to finish resolving.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    devour: Vec<(u16, Occurrence, bool)>,
    /// Bladedancers that made their first attack this turn and have not finished the follow-up.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(super) blades: Vec<Blade>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        busts: Vec::new(),
        set_aside: [None; 2],
        eaten: Vec::new(),
        devour: Vec::new(),
        blades: Vec::new(),
    };
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(super) struct Blade {
    pub(super) unit: u16,
    pub(super) turn: u16,
    /// False while the step is still to be offered, true once it was taken.
    stepped: bool,
}

#[cfg(feature = "serde")]
fn is_unset(set_aside: &[Option<CardId>; 2]) -> bool {
    set_aside.iter().all(Option::is_none)
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.busts.is_empty()
            && self.set_aside.iter().all(Option::is_none)
            && self.eaten.is_empty()
            && self.devour.is_empty()
            && self.blades.is_empty()
    }
}

impl Prompt {
    /// The card whose ability asks for a target.
    pub(crate) fn targeting_card(self) -> Option<CardId> {
        match self {
            Self::LiesFirst { card, .. } | Self::LiesSecond { card, .. } => Some(card),
            _ => None,
        }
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
            Self::LiesFirst { lord, card, .. } | Self::LiesSecond { lord, card, .. } => {
                offer(Action::ChooseTarget { target_id: None });
                let first = match self {
                    Self::LiesSecond { first, .. } => Some(first),
                    _ => None,
                };
                if let Some(lord) = crate::abilities_layer::host_of(state, lord, card) {
                    for fighter in fighter_choices(state, &lord, first) {
                        offer(Action::ChooseTarget { target_id: Some(fighter) });
                    }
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
        (Prompt::LiesFirst { lord, card, .. }, Action::ChooseTarget { target_id: Some(first) }) => {
            let prompt = Prompt::LiesSecond { player, lord, card, first };
            state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
        }
        (Prompt::LiesSecond { lord, card, first, .. }, Action::ChooseTarget { target_id: Some(second) }) => {
            let (a, b) = (state.unit_index(first), state.unit_index(second));
            if let (Some(a), Some(b)) = (a, b) {
                let source = crate::abilities_layer::host_of(state, lord, card).ok_or("missing unit")?;
                let actor = source.controller;
                if let Some(at) = lies_location(state, &source, &state.units[a], &state.units[b]) {
                    crate::abilities_layer::use_up(state, lord, card);
                    crate::actions::acting::Actors::unit(lord).activate(state, |state| {
                        // Both units are targeted at commitment. Resolve both Wards even if
                        // one prevents the pair from fighting.
                        let first_blocked = crate::effects::unit_ward_blocks(&mut state.units[a], actor);
                        let second_blocked = crate::effects::unit_ward_blocks(&mut state.units[b], actor);
                        if !first_blocked && !second_blocked {
                            let attacker = state.units[a];
                            crate::combat::spell_fight::<TRACE, R>(state, attacker, second, at, registry, trace);
                        }
                        Ok::<_, &'static str>(())
                    })?;
                }
            }
        }
        (Prompt::Bust { .. }, Action::ChooseCemeteryCard { card: None }) => {}
        (
            Prompt::Bust { artifact, cost, .. },
            Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) },
        ) => {
            state.pay_mana(player, cost);
            if let Some(card) = crate::catalog::minion_conditions::banish_cemetery_card(state, owner, index, crate::access_fee::Fee::PAID) {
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
    if unit.is_avatar || unit.card.resists_modification()
        || state.bears_active(unit, CardId::locks_bearer_modifiers)
    {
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
    !state.borrowed_abilities.busts.is_empty() || (!unit.silenced && is_vivien(unit))
}

/// The cards whose abilities `unit` has from a Pallid Bust that it carries.
pub(crate) fn bust_grants(state: &GameState, unit: &Unit, out: &mut CardList) {
    if !state.borrowed_abilities.busts.is_empty() {
        out.extend(bust_cards(state, unit, false));
    }
}

/// Vivien's text may itself come from a grant, such as The Pallid Bust.
pub(crate) fn realm_grants<'a>(
    state: &'a GameState,
    unit: &Unit,
    grants: &CardList,
) -> smallvec::SmallVec<[&'a Unit; 16]> {
    let own = (!unit.silenced).then_some(unit.card);
    match own
        .into_iter()
        .chain(grants.iter().copied())
        .find(|&card| copies_realm(card))
    {
        Some(vivien) => vivien_sources(state, vivien, Some(unit.id)),
        None => smallvec::SmallVec::new(),
    }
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

/// The Dragon `player`'s Dragonlord can borrow now, if the ability is available. Only the Dragonlord set a
/// Dragon aside before setup, so the ability does nothing for another unit that has it.
fn dragonlord_dragon(state: &GameState, player: PlayerId, unit: &Unit) -> Option<(CardId, u8, Lifetime)> {
    let SetAsideDragon { mana, threshold, until, .. } = unit.card.borrowing()? else { return None };
    if state.active_player != player
        || state.phase != crate::state::Phase::Main
        || unit.controller != player
        || !unit.is_avatar
        || unit.silenced
        || unit.is_disabled()
        || crate::abilities_layer::used_up(state, unit.id, unit.card)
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
    unit: Unit,
    ability: Activation,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    match ability {
        Activation::StartFight if lies_ready(state, player, &unit) => {
            let prompt = Prompt::LiesFirst { player, lord: unit.id, card: unit.card };
            state.borrowed_abilities.prompt = Some(AccessPrompt::new(state, prompt));
        }
        Activation::DigestSite if digest_ready(state, player, &unit) => {
            let Some(DestroyStruckSite { digest, .. }) = unit.card.borrowing() else {
                return Err(ActionError::RuleViolation("invalid digest source"));
            };
            state.tap(unit.id);
            state.borrowed_abilities.eaten.retain_mut(|(id, count)| {
                if *id != unit.id { return true; }
                *count = count.saturating_sub(digest);
                *count != 0
            });
            state.refresh_ongoing_effects();
        }
        Activation::BanishForAbilities { index } => {
            let (mana, until) = mask_cost(state, player, &unit).ok_or("invalid mask source")?;
            let seat = usize::from(player);
            if !imposter_masks(&state.players[seat].collection).any(|slot| slot == index) {
                return Err(ActionError::RuleViolation("invalid collection choice"));
            }
            state.record_mana_spent(player, mana);
            let mask = state.players[seat].remove_collection_card(index, crate::access_fee::Fee::PAID);
            state.players[seat].banished.push(mask);
            // "Mask yourself": the player's Avatar puts on the mask, whichever unit has the ability.
            let avatar = state.players[seat].avatar_unit_id;
            grant_abilities(state, avatar, mask, until.into());
        }
        Activation::BorrowSetAside => {
            let (card, mana, until) = dragonlord_dragon(state, player, &unit).ok_or("illegal ability")?;
            if !state.pay_mana(player, mana) {
                return Err(ActionError::InsufficientResources("insufficient mana"));
            }
            crate::abilities_layer::use_up(state, unit.id, unit.card);
            grant_abilities(state, unit.id, card, until.into());
        }
        _ => return Err(ActionError::RuleViolation("illegal ability")),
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
        && !unit.silenced
        && state.can_pay_tap_cost(unit)
        && matches!(unit.card.borrowing(), Some(DestroyStruckSite { digest: 1.., .. }))
        && eaten_by(state, unit.id) > 0
}

/// A unit struck an undefended site. A Realm-Eater destroys it once the attack has resolved.
pub(crate) fn on_site_struck(state: &mut GameState, attacker: u16, sq: u8) {
    let Some(host) = state.unit_index(attacker).map(|i| &state.units[i]) else { return };
    let eats = crate::abilities_layer::active_rule(state, host, |card| match card.borrowing() {
        Some(DestroyStruckSite { immobilize, .. }) => Some(immobilize),
        _ => None,
    });
    let Some(immobilize) = eats else { return };
    let Some(site) = state.sites[usize::from(sq)].filter(|site| !site.is_rubble) else { return };
    state.borrowed_abilities.devour.push((attacker, site.into(), immobilize));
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
        && crate::abilities_layer::has_active_rule(state, &unit, |card| matches!(card.borrowing(), Some(StepAfterFirstAttack { .. })))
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
            u.is_alive()
                && crate::abilities_layer::has_active_rule(state, u, |card| matches!(card.borrowing(), Some(StepAfterFirstAttack { may_attack }) if !blade.stepped || may_attack))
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

/// The site grants this as the minion enters. Bind it in the same window
/// as its other Genesis abilities so a choice or a later action cannot skip it.
pub(crate) fn deathrites_are_genesis(state: &GameState, unit: &Unit) -> bool {
    crate::ecs::geometry::locations(state, unit).any(|at| {
        state.sites[usize::from(at.sq)].is_some_and(|site| {
            !site.is_rubble
                && matches!(site.card.borrowing(), Some(RepeatDeathrite { surface_only })
                    if !surface_only || at.region == crate::grid::Region::Surface)
                && !state.unit_ignores_site_abilities(unit)
                && crate::catalog::sites_auras::site_active(state, &site)
        })
    })
}

// --- Lord of Lies ---

fn lies_ready(state: &GameState, player: PlayerId, unit: &Unit) -> bool {
    state.active_player == player
        && state.phase == crate::state::Phase::Main
        && unit.controller == player
        && !unit.silenced
        && !unit.is_disabled()
        && matches!(unit.card.borrowing(), Some(FightOtherUnits { .. }))
        && !crate::abilities_layer::used_up(state, unit.id, unit.card)
        && fighter_choices(state, unit, None).next().is_some()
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
fn fighter_choices<'a>(state: &'a GameState, lord: &'a Unit, first: Option<u16>) -> impl Iterator<Item = u16> + 'a {
    let partner = first.map(|id| state.unit_index(id));
    state.units.iter().filter_map(move |candidate| {
        let legal = match partner {
            None => state.units.iter().any(|other| lies_location(state, lord, candidate, other).is_some()),
            Some(index) => lies_location(state, lord, &state.units[index?], candidate).is_some(),
        };
        legal.then_some(candidate.id)
    })
}

// --- Vivien the Enchantress ---

fn copies_realm(card: CardId) -> bool {
    matches!(card.borrowing(), Some(PrintedInRealm { .. }))
}

fn is_vivien(unit: &Unit) -> bool {
    copies_realm(unit.card)
}

/// Cards of the other Avatars and printed Spellcasters in the realm, wherever Vivien is, 1 for each unit.
fn vivien_cards(state: &GameState, vivien: CardId, id: Option<u16>) -> CardList {
    vivien_sources(state, vivien, id)
        .into_iter()
        .map(|unit| unit.card)
        .collect()
}

fn vivien_sources(
    state: &GameState,
    vivien: CardId,
    id: Option<u16>,
) -> smallvec::SmallVec<[&Unit; 16]> {
    let mut others = smallvec::SmallVec::new();
    let Some(PrintedInRealm {
        avatars,
        spellcasters,
    }) = vivien.borrowing()
    else {
        return others;
    };
    others.extend(state.units.iter().filter(|other| {
        let printed_spellcaster = other
            .card
            .def()
            .keywords
            .has(crate::cards::Keywords::SPELLCASTER);
        Some(other.id) != id
            && !is_vivien(other)
            && ((avatars && other.is_avatar) || (spellcasters && printed_spellcaster))
    }));
    // Ability slots follow this list, so it must not depend on storage.
    others.sort_unstable_by_key(|other| other.id);
    others
}

/// The printed keywords of a card outside the realm, with those Vivien copies "wherever she is".
pub(crate) fn printed_keywords(state: &GameState, card: CardId) -> crate::cards::Keywords {
    let copied = vivien_cards(state, card, None).iter().fold(0, |all, other| all | other.def().keywords.0);
    crate::cards::Keywords(card.def().keywords.0 | copied)
}

/// The first printed rule on a card outside the realm, or on a card that Vivien copies there.
pub(crate) fn printed_rule<T>(state: &GameState, card: CardId, find: impl Fn(CardId) -> Option<T>) -> Option<T> {
    find(card).or_else(|| vivien_cards(state, card, None).into_iter().find_map(find))
}
