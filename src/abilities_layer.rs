//! Borrowed printed abilities.
//!
//! Engine abilities key on the card behind a unit. A unit can also count as having another
//! card's printed abilities: a stored grant (`grant_abilities`) or a derived rule
//! (`catalog::borrowed_abilities`). `cards` is the one lookup that lists a unit's
//! own card first, then every card it borrows from.
//!
//! * Activated abilities: `offers` lists the abilities of one host, a unit viewed with a card's text.
//!   Every ability function takes the host that uses it, never "the Avatar", so any unit can have
//!   the ability. The unit in the realm stays itself throughout.
//! * Start and end of turn triggers and Deathrites: collected once per card in `cards`.
//! * Passive power, movement, range, damage prevention and thresholds: `passives`.
//! * Keywords: `granted_keywords` adds the printed keywords of every borrowed card.

use crate::cards::{CardId, Keywords};
use crate::effects::ScriptRegistry;
use crate::engine::{Action, Activation, PullApartSource};
use crate::sites::placement::Spot;
use crate::state::{GameState, PlayerId, Unit};
use smallvec::SmallVec;

pub type CardList = SmallVec<[CardId; 4]>;

/// How long a stored grant lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum GrantDuration {
    /// Until the end of the turn it was granted on.
    ThisTurn,
    /// Until the unit is damaged, or takes another mask.
    Mask,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Grant {
    pub(crate) unit: u16,
    card: CardId,
    duration: GrantDuration,
    pub(crate) turn: u16,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) grants: Vec<Grant>,
    /// The "once on your turn" abilities used this turn: the unit, and the card that the ability is printed on.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) used: Vec<(u16, CardId)>,
    /// Vivien can use each lending unit's printed ability once per turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    pub(crate) borrowed_uses: Vec<(u16, u16, CardId)>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        grants: Vec::new(),
        used: Vec::new(),
        borrowed_uses: Vec::new(),
    };
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.grants.is_empty() && self.used.is_empty() && self.borrowed_uses.is_empty()
    }
}

/// Identical activations have a single offer. Spend them in stable unit order,
/// so removing a lender removes only its own remaining use.
fn unused_lender(state: &GameState, unit: u16, card: CardId) -> Option<u16> {
    let host = &state.units[state.unit_index(unit)?];
    if !may_borrow(state, host) {
        return None;
    }
    let grants = direct_grants(state, host);
    crate::catalog::borrowed_abilities::realm_grants(state, host, &grants)
        .into_iter()
        .find(|u| {
            u.card == card
                && !state
                    .abilities_layer
                    .borrowed_uses
                    .contains(&(unit, u.id, card))
        })
        .map(|u| u.id)
}

pub(crate) fn used_up(state: &GameState, unit: u16, card: CardId) -> bool {
    let effects = &state.abilities_layer;
    // Realm copies are spent first. The host can also have the same
    // ability directly, for example from a carried Pallid Bust.
    if effects.used.contains(&(unit, card)) {
        return unused_lender(state, unit, card).is_none();
    }
    effects
        .borrowed_uses
        .iter()
        .any(|&(id, _, source)| id == unit && source == card)
        && unused_lender(state, unit, card).is_none()
        && !state.unit_index(unit).is_some_and(|slot| {
            let host = &state.units[slot];
            (!host.silenced && host.card == card) || direct_grants(state, host).contains(&card)
        })
}

pub(crate) fn use_up(state: &mut GameState, unit: u16, card: CardId) {
    if let Some(donor) = unused_lender(state, unit, card) {
        state
            .abilities_layer
            .borrowed_uses
            .push((unit, donor, card));
    } else {
        state.abilities_layer.used.push((unit, card));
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
    (!unit.silenced && (unit.inherited.is_some() || !state.abilities_layer.grants.is_empty()))
        || crate::catalog::borrowed_abilities::may_derive(state, unit)
}

/// Keep distinct grants, including a second copy of the bearer's own
/// text. Movement +X and triggered abilities count each source.
pub(crate) fn grant_occurrences(state: &GameState, unit: &Unit) -> CardList {
    let mut out = direct_grants(state, unit);
    if !unit.card.resists_modification() {
        let donors = crate::catalog::borrowed_abilities::realm_grants(state, unit, &out);
        out.extend(donors.into_iter().map(|donor| donor.card));
    }
    out
}

/// Grants before expanding Vivien's text, which may itself be a grant.
fn direct_grants(state: &GameState, unit: &Unit) -> CardList {
    let mut out = CardList::new();
    if unit.card.resists_modification() {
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
    crate::catalog::borrowed_abilities::bust_grants(state, unit, &mut out);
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

/// A rule that an ability gives its controller, such as "You may cast". Any of the player's units can
/// have it: Vivien the Enchantress has the abilities of an enemy Avatar.
pub(crate) fn player_rule<T>(state: &GameState, player: PlayerId, find: impl Fn(CardId) -> Option<T>) -> Option<T> {
    state.units.iter().filter(|unit| unit.controller == player).find_map(|unit| active_rule(state, unit, &find))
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
        use Keywords as K;
        return kw & !(K::STEALTH | K::VOIDWALK | K::BURROWING | K::SUBMERGE | K::EVIL | K::AUTOMATON);
    }
    kw
}

pub(crate) fn any_active(state: &GameState) -> bool {
    state.abilities_layer.grants.iter().any(|g| {
        state.unit_index(g.unit).is_some() && (g.duration == GrantDuration::Mask || g.turn == state.turn)
    }) || state.units.iter().any(|u| u.inherited.is_some()) || crate::catalog::borrowed_abilities::derives_any(state)
}

/// The activated abilities that `host` has from its card. Only the card of a borrowing host differs from the
/// unit in the realm.
fn offers<R: ScriptRegistry>(state: &GameState, player: PlayerId, host: &Unit, registry: &R, out: &mut Vec<Action>) {
    out.clear();
    crate::actions::offer_avatar_abilities(state, player, host, out);
    if host.is_avatar {
        crate::actions::offer_site_action(state, player, host, out);
    } else {
        name_source(host.id, out);
    }
    crate::actions::offer_unit(state, host, registry, out);
    crate::catalog::archimago::offer(state, player, host, out);
    crate::catalog::borrowed_abilities::offer_host(state, player, host, out);
    crate::catalog::genesis_zones::offer_host(state, player, host, out);
    crate::catalog::identity_control::offer_host(state, player, host, out);
    crate::catalog::mephistopheles::offer_host(state, player, host, out);
    crate::catalog::minion_drags::offer_host(state, player, host, out);
    crate::catalog::minion_flights::offer_host(state, player, host, out);
    crate::catalog::minion_turn_choices::offer_host(state, player, host, out);
    crate::catalog::site_triggers::offer_discard_blast(state, player, host, out);
    crate::catalog::unit_projectiles::offer_host(state, player, host, out);
}

/// The Avatar's abilities leave out who has them, because each player has one Avatar. A minion that borrows
/// one uses it beside the Avatar, so the same ability has to name the minion.
fn name_source(source_id: u16, out: &mut [Action]) {
    for action in out {
        let ability = match *action {
            Action::FloodAndTeleport { sq } => Activation::FloodAndTeleport { sq },
            Action::PullApart { source: PullApartSource::Avatar, sq, direction } => Activation::PullApart { sq, direction },
            other => match Spot::of(other) {
                Some((None, spot)) => spot.activation(),
                _ => continue,
            },
        };
        *action = Action::activate(source_id, ability);
    }
}

/// A unit with the text of a card that it borrows from in place of its own. It is the same unit: it keeps its
/// place, its controller and every keyword that it has in the realm.
pub(crate) fn borrowed_host(state: &GameState, unit: &Unit, card: CardId) -> Unit {
    Unit {
        card,
        silenced: false,
        copied_from: Some(unit.physical_card()),
        extra_keywords: Keywords(unit.extra_keywords.0 | state.unit_keywords(unit).0),
        ..*unit
    }
}

/// The unit as it uses an ability of its own or of the card that lends it the ability.
pub(crate) fn host(state: &GameState, id: u16, lender: Option<CardId>) -> Option<Unit> {
    let unit = state.live_unit(id)?;
    Some(lender.map_or(unit, |card| borrowed_host(state, &unit, card)))
}

/// The unit as it uses an ability of `card`, if it still has that ability. For abilities that wait for a choice.
pub(crate) fn host_of(state: &GameState, id: u16, card: CardId) -> Option<Unit> {
    let unit = state.live_unit(id)?;
    if unit.card == card {
        return Some(unit);
    }
    has_source(state, &unit, card).then(|| borrowed_host(state, &unit, card))
}

/// Whether both cards let a minion play or draw a site in the same way, so that nobody has to choose between them.
fn same_site_ability(action: Action, card: CardId, other: CardId) -> bool {
    let rule = |card: CardId| (card.avatar_site_action(), crate::sites::play::earth_for_rubble(card));
    matches!(action, Action::ActivateAbility { ability: Activation::PlayOrDrawSite, .. }) && rule(card) == rule(other)
}

/// The abilities that units borrow, each with the unit and the card that the ability is printed on. An action that fits
/// another ability of the same unit too names its card.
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
        let first = out.len();
        for card in definitions {
            let host = borrowed_host(state, unit, card);
            offers(state, player, &host, registry, &mut choices);
            crate::resolution::target_priority::filter_as(state, player, &mut choices, Some((unit.id, card)));
            for &action in &choices {
                if !out[first..].iter().any(|&(other, _, lender)| other == action && same_site_ability(action, card, lender)) {
                    out.push((action, unit.id, card));
                }
            }
        }
        let found = out.split_off(first);
        for &(action, id, card) in &found {
            let named = match action {
                Action::ActivateAbility { source_id, ability }
                    if own.contains(&action) || found.iter().filter(|(other, ..)| *other == action).count() > 1 =>
                {
                    Action::ActivateGranted { source_id, card, ability }
                }
                _ if own.contains(&action) => continue,
                _ => action,
            };
            out.push((named, id, card));
        }
    }
    out
}

/// Adds the borrowed actions to `out`.
pub(crate) fn offer_borrowed<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, registry: &R, out: &mut Vec<Action>,
) {
    for (action, ..) in borrowed_actions(state, player, registry) {
        if !out.contains(&action) {
            out.push(action);
        }
    }
}

/// The card that lends the ability used by this action, if the unit that uses it borrows the ability.
pub(crate) fn lender<R: ScriptRegistry>(
    state: &GameState, player: PlayerId, action: Action, registry: &R,
) -> Option<CardId> {
    borrowed_actions(state, player, registry).into_iter().find(|(a, ..)| *a == action).map(|(.., card)| card)
}
