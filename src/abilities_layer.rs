//! Borrowed printed abilities.
//!
//! Engine abilities key on the card behind a unit. A unit can also count as having another
//! card's printed abilities: a stored grant (`grant_abilities`) or a derived rule
//! (`catalog::borrowed_abilities::derived_grants`). `cards` is the one lookup that lists a unit's
//! own card first, then every card it borrows from.
//!
//! * Activated abilities use a read-only host with a different printed definition.
//!   No realm projection or recursive expansion is needed for discovery.
//! * Start and end of turn triggers and Deathrites: collected once per card in `cards`.
//! * Passive power, movement, range, damage prevention and thresholds: `passives`.
//! * Keywords: `granted_keywords` adds the printed keywords of every borrowed card.

use crate::cards::CardId;
use crate::effects::{ScriptRegistry, TraceHit};
use crate::engine::{Action, Activation, resolve_action};
use crate::state::{GameState, PlayerId, Unit};
use smallvec::SmallVec;

pub type CardList = SmallVec<[CardId; 4]>;

/// How long a stored grant lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub enum GrantDuration {
    /// Until the end of the turn it was granted on.
    ThisTurn,
    /// Until the unit is damaged, or takes another mask.
    Mask,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Grant {
    unit: u16,
    card: CardId,
    duration: GrantDuration,
    turn: u16,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    grants: Vec<Grant>,
    /// Set while a borrowed ability is expanded or applied, so the layer does not recurse.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    suspended: bool,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        grants: Vec::new(),
        suspended: false,
    };
}

impl Effects {
    pub(crate) fn restore(&mut self, saved: &Self, ids: &[u16], then: u16, now: u16) {
        self.grants.retain(|g| !ids.contains(&g.unit));
        self.grants.extend(saved.grants.iter().copied().filter(|g| ids.contains(&g.unit)).map(|mut g| {
            if g.turn == then { g.turn = now; }
            g
        }));
    }

    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.grants.is_empty() && !self.suspended
    }
}

/// `unit` also has the printed abilities of `card` for `duration`. A mask replaces the unit's
/// previous mask.
pub fn grant_abilities(state: &mut GameState, unit: u16, card: CardId, duration: GrantDuration) {
    let Some(slot) = state.unit_index(unit) else { return };
    if state.unit_cannot_be_modified(&state.units[slot]) {
        return;
    }
    let turn = state.turn;
    let grants = &mut state.abilities_layer.grants;
    grants.retain(|g| match g.duration {
        GrantDuration::ThisTurn => g.turn == turn,
        GrantDuration::Mask => !(duration == GrantDuration::Mask && g.unit == unit),
    });
    grants.push(Grant { unit, card, duration, turn });
}

/// Drops a unit's mask.
pub fn remove_mask(state: &mut GameState, unit: u16) {
    state.abilities_layer.grants.retain(|g| !(g.unit == unit && g.duration == GrantDuration::Mask));
}

/// Called when a unit takes damage: its mask comes off.
pub(crate) fn on_damaged(state: &mut GameState, unit: u16) {
    if !state.abilities_layer.grants.is_empty() {
        remove_mask(state, unit);
    }
}

#[inline]
pub(crate) fn may_borrow(state: &GameState, unit: &Unit) -> bool {
    !state.abilities_layer.suspended
        && ((!unit.silenced && (unit.inherited.is_some() || !state.abilities_layer.grants.is_empty()))
            || crate::catalog::borrowed_abilities::may_derive(state, unit))
}

/// Keep distinct grants, including a second copy of the bearer's own
/// text. Movement +X and triggered abilities count each source.
pub(crate) fn grant_occurrences(state: &GameState, unit: &Unit) -> CardList {
    let mut out = CardList::new();
    if state.abilities_layer.suspended || unit.card.resists_modification() {
        return out;
    }
    if !unit.silenced {
        for grant in &state.abilities_layer.grants {
            if grant.unit == unit.id && (grant.duration == GrantDuration::Mask || grant.turn == state.turn) {
                out.push(grant.card);
            }
        }
    }
    // A bearer can lose its own text without losing text granted by its
    // equipment, even when the two sources have the same printed name.
    crate::catalog::borrowed_abilities::derived_grants(state, unit, &mut out);
    if !unit.silenced && let Some((_, card)) = unit.inherited { out.push(card); }
    out
}

/// Active text counted once per source. Silencing a bearer removes
/// its printed abilities, but a separate grant can still apply.
pub(crate) fn active_sources(state: &GameState, unit: &Unit) -> CardList {
    let mut sources = CardList::new();
    if !unit.is_disabled() {
        if !unit.silenced {
            sources.push(unit.card);
        }
        if may_borrow(state, unit) {
            sources.extend(grant_occurrences(state, unit));
        }
    }
    sources
}

pub(crate) use active_sources as trigger_sources;

/// The distinct cards `unit` borrows abilities from, excluding its own.
pub fn granted(state: &GameState, unit: &Unit) -> CardList {
    let mut out = grant_occurrences(state, unit);
    let mut i = 0;
    while i < out.len() {
        if (!unit.silenced && out[i] == unit.card) || out[..i].contains(&out[i]) {
            out.remove(i);
        } else {
            i += 1;
        }
    }
    out
}

/// An ability is active on its recipient only while its source supplies it.
/// For printed rules this checks the recipient, for external grants the
/// grant lookup checks the card providing the ability.
pub(crate) fn active_cards(state: &GameState, unit: &Unit) -> CardList {
    if unit.is_disabled() {
        CardList::new()
    } else {
        unsilenced_cards(state, unit)
    }
}

/// While deriving disability, the previous location's disabled flag must
/// not suppress a passive that can itself change which units are disabled.
pub(crate) fn unsilenced_cards(state: &GameState, unit: &Unit) -> CardList {
    if unit.silenced {
        if may_borrow(state, unit) { granted(state, unit) } else { CardList::new() }
    } else {
        passives(state, unit)
    }
}

/// A unit's own card, then every card it borrows from.
pub fn cards(state: &GameState, unit: &Unit) -> CardList {
    let mut out = CardList::new();
    out.push(unit.card);
    out.extend(granted(state, unit));
    out
}

/// `cards`, without the search when nothing can be borrowed. For passive abilities read often.
#[inline]
pub(crate) fn passives(state: &GameState, unit: &Unit) -> CardList {
    if may_borrow(state, unit) {
        return cards(state, unit);
    }
    let mut own = CardList::new();
    own.push(unit.card);
    own
}

/// Check source membership, including grants. Callers decide when a printed ability is active.
pub(crate) fn has_rule(state: &GameState, unit: &Unit, matches: impl Fn(CardId) -> bool) -> bool {
    matches(unit.card) || (may_borrow(state, unit) && granted(state, unit).into_iter().any(matches))
}

/// A passive rule supplied by any active source on this unit.
#[inline]
pub(crate) fn has_active_rule(state: &GameState, unit: &Unit, matches: impl Fn(CardId) -> bool) -> bool {
    active_rule(state, unit, |card| matches(card).then_some(())).is_some()
}

/// Disabled units have no abilities. Silence suppresses the unit's own
/// printed rules while another active card can still supply the same rule.
#[inline]
pub(crate) fn active_rule<T>(state: &GameState, unit: &Unit, find: impl Fn(CardId) -> Option<T>) -> Option<T> {
    if unit.is_disabled() {
        return None;
    }
    unsilenced_rule(state, unit, find)
}

/// Conditions that disable their own host must still be checked while it is disabled.
#[inline]
pub(crate) fn unsilenced_rule<T>(state: &GameState, unit: &Unit, find: impl Fn(CardId) -> Option<T>) -> Option<T> {
    if !unit.silenced {
        return rule(state, unit, find);
    }
    may_borrow(state, unit).then(|| granted(state, unit).into_iter().find_map(find)).flatten()
}

/// The first rule found on `unit`'s own card or on a card it borrows from.
pub(crate) fn rule<T>(state: &GameState, unit: &Unit, find: impl Fn(CardId) -> Option<T>) -> Option<T> {
    find(unit.card).or_else(|| {
        may_borrow(state, unit).then(|| granted(state, unit).into_iter().find_map(find)).flatten()
    })
}

pub fn has_source(state: &GameState, unit: &Unit, source: CardId) -> bool {
    unit.card == source || (may_borrow(state, unit) && granted(state, unit).contains(&source))
}

/// The minion types a unit has after every ongoing effect, including borrowed ones.
pub fn minion_types(state: &GameState, unit: &Unit) -> u32 {
    state.effective_minion_types(unit)
}

/// Printed keywords of the borrowed cards.
pub(crate) fn granted_keywords(state: &GameState, unit: &Unit) -> u32 {
    if !may_borrow(state, unit) { return 0; }
    let kw = granted(state, unit).iter().fold(0, |acc, card| acc | card.def().keywords.0);
    if unit.is_avatar {
        // Avatars cannot gain Stealth, enter other regions, or take on a type.
        use crate::cards::Keywords as K;
        return kw & !(K::STEALTH | K::VOIDWALK | K::BURROWING | K::SUBMERGE | K::EVIL | K::AUTOMATON);
    }
    kw
}

pub(crate) fn any_active(state: &GameState) -> bool {
    !state.abilities_layer.suspended
        && (state.abilities_layer.grants.iter().any(|g| {
            state.unit_index(g.unit).is_some() && (g.duration == GrantDuration::Mask || g.turn == state.turn)
        }) || state.units.iter().any(|u| u.inherited.is_some()) || crate::catalog::borrowed_abilities::derives_any(state))
}

/// Only the definition changes. Ownership, controller, physical identity and
/// location are those of the host. State queries still see the original realm.
fn offers<R: ScriptRegistry>(state: &GameState, player: PlayerId, host: &Unit, registry: &R, out: &mut Vec<Action>) {
    out.clear();
    if host.is_avatar {
        crate::actions::offer_avatar(state, player, host, out);
    } else if state.unit_index(host.id).is_some_and(|slot| state.units[slot].card != host.card)
        && crate::catalog::genesis_zones::can_use_borrowed_site_ability(state, player, host)
    {
        out.push(Action::activate(host.id, Activation::PlayOrDrawSite));
    }
    crate::actions::offer_unit(state, host, registry, out);
    crate::catalog::archimago::offer(state, player, host, out);
    crate::catalog::site_triggers::offer_discard_blast(state, player, host, out);
    crate::catalog::borrowed_abilities::offer_host(state, player, host, out);
}

/// View the granted registration on its host without giving the host
/// the donor's physical identity or changing its state in the realm.
pub(crate) fn borrowed_host(unit: &Unit, card: CardId) -> Unit {
    Unit { card, silenced: false, copied_from: Some(unit.physical_card()), ..*unit }
}

fn borrowed_actions<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R,
) -> Vec<(Action, u16, CardId)> {
    let mut out = Vec::new();
    if !any_active(state) || state.has_pending_response() || state.phase != crate::state::Phase::Main {
        return out;
    }
    let mut own = Vec::new();
    let mut choices = Vec::new();
    for unit in state.units.iter().filter(|u| u.controller == player && may_borrow(state, u)) {
        let definitions = granted(state, unit);
        if definitions.is_empty() { continue; }
        offers(state, player, unit, registry, &mut own);
        for card in definitions {
            let host = borrowed_host(unit, card);
            offers(state, player, &host, registry, &mut choices);
            crate::resolution::target_priority::filter_as(state, &mut choices, Some((unit.id, card)));
            for &action in &choices {
                if !own.contains(&action) && !out.iter().any(|(a, ..)| *a == action) {
                    out.push((action, unit.id, card));
                }
            }
        }
    }
    out
}

/// Adds the borrowed actions to `out`.
pub(crate) fn offer_borrowed<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R, out: &mut Vec<Action>,
) {
    if !any_active(state) {
        return;
    }
    for (action, ..) in borrowed_actions(state, player, registry) {
        if !out.contains(&action) {
            out.push(action);
        }
    }
}

/// Applies a borrowed action with its unit wearing the borrowed card. Returns None when the
/// action is not borrowed.
pub(crate) fn apply_borrowed<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, action: Action, registry: &R, trace: &mut Vec<TraceHit>,
) -> Option<Result<(), crate::game::ActionError>> {
    if !any_active(state) {
        return None;
    }
    let (_, unit_id, card) = borrowed_actions(state, player, registry).into_iter().find(|(a, ..)| *a == action)?;
    if action == Action::activate(unit_id, Activation::PlayOrDrawSite) {
        crate::catalog::genesis_zones::borrowed_site_ability::<TRACE>(state, player, unit_id, card, trace);
        return Some(Ok(()));
    }
    let index = state.unit_index(unit_id)?;
    // Registered actions resolve against the host directly. Let them use
    // the normal action boundary, including targeting and resting effects.
    if let Action::ActivateAbility { ability, .. } = action
        && crate::actions::registered::registration(
            state, &borrowed_host(&state.units[index], card), ability, registry,
        ).is_some()
    {
        return None;
    }
    let (own, prev_copy) = (state.units[index].card, state.units[index].copied_from);
    state.units[index].copied_from = Some(state.units[index].physical_card());
    state.units[index].card = card;
    state.abilities_layer.suspended = true;
    let chooser = if state.turn_controlled { state.action_player() } else { player };
    let result = resolve_action::<TRACE, R>(state, chooser, action, registry, trace);
    state.abilities_layer.suspended = false;
    if let Some(index) = state.unit_index(unit_id)
        && state.units[index].card == card
    {
        state.units[index].card = own;
        state.units[index].copied_from = prev_copy;
    }
    Some(result)
}
