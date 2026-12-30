//! Implementations for Sites.

use crate::cards::CardId;
use crate::grid::Loc;
use crate::state::{GameState, PlayerId};

/// Records the minion an Ancient Thaw cast places so its entry can apply the
/// disable and the alpha Polar Bears printing.
pub(crate) fn record_ancient_thaw_cast(state: &mut GameState, source: CardId, card: CardId, destination: Loc, player: PlayerId) {
    if let Some(crate::generated_rule_permissions::CollectionEntry::CastAlphaBeastHere {disable_until_next_start})=source.collection_entry() {
        state.collection_access.thaw_casts.push((card, destination, player,disable_until_next_start));
    }
}

/// Entry hook: a minion cast by Ancient Thaw is disabled until its caster's next turn.
pub(crate) fn on_unit_appended(state: &mut GameState, id: u16) {
    if state.collection_access.thaw_casts.is_empty() {
        return;
    }
    let Some(slot) = state.unit_index(id) else { return };
    let unit = state.units[slot];
    let Some(pending) = state.collection_access.thaw_casts.iter().position(|&(card, at, player,_)| {
        card == unit.card && player == unit.controller && at.sq == unit.sq && at.region == unit.region
    }) else {
        return;
    };
    let (card, _, player,disable) = state.collection_access.thaw_casts.swap_remove(pending);
    let unit = &mut state.units[slot];
    if disable { unit.add_disable_until_start(1 << player); }
    if let Some(printing) = card.alpha_printing() {
        unit.power_mod = unit.power_mod.saturating_add(printing.power_delta);
    }
    state.refresh_ongoing_effects();
}
