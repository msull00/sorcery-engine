//! Stealth, Ward and Lance arrive as triggers, with the timing of a Genesis.

use crate::cards::Keywords;
use crate::state::{Artifact, GameState, Unit};

/// Printed entry effects that wait for their turn on the storyline.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct HeldMarks {
    pub(crate) unit: u16,
    stealth: bool,
    ward: bool,
    lance: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    reserved: Option<Artifact>,
}

/// Whether `id` belongs to the active player and has just gained a printed mark or a Lance.
pub(crate) fn has(state: &GameState, id: u16) -> bool {
    state.unit_index(id).is_some_and(|index| {
        let unit = &state.units[index];
        unit.controller == state.active_player && marks(state, unit).is_some()
    })
}

pub(super) fn marks(state: &GameState, unit: &Unit) -> Option<HeldMarks> {
    collect(state, unit, false)
}

fn collect(state: &GameState, unit: &Unit, printed_trigger: bool) -> Option<HeldMarks> {
    let id = unit.id;
    if unit.is_avatar || unit.silenced {
        return None;
    }
    let printed = crate::catalog::borrowed_abilities::printed_keywords(state, unit.card);
    let held = HeldMarks {
        unit: id,
        stealth: (printed_trigger || unit.stealth) && printed.entry_marks().stealth,
        ward: (printed_trigger || unit.ward) && printed.entry_marks().ward,
        lance: printed.has(Keywords::LANCE) && crate::catalog::lance::carries(state, id),
        reserved: None,
    };
    (held.stealth || held.ward || held.lance).then_some(held)
}

/// Keep the provisional token's identity across the order choice. Allocating a second
/// ID could lose the Lance if entry used the last available ID.
pub(crate) fn ordered(state: &GameState, unit: &Unit) -> Option<HeldMarks> {
    // An ongoing effect can strip a provisional mark. Capture the printed
    // trigger anyway, since the effect may end before it resolves.
    let mut held = collect(state, unit, true)?;
    if held.lance {
        let (card, count) = unit.card.lance_grant();
        if count == 1 {
            held.reserved = state.artifacts.iter()
                .find(|a| a.card == card && a.carried_by == Some(unit.id)).copied();
        }
    }
    Some(held)
}

/// Withdraw provisional entry effects while the triggers wait.
pub(super) fn hold(state: &mut GameState, held: HeldMarks) {
    let id = held.unit;
    let Some(index) = state.unit_index(id) else { return };
    // A site that has minions cast there with Stealth gives it as they enter, not as a trigger.
    if state.site_modifiers.stealthed_cast != Some(id) {
        state.units[index].stealth &= !held.stealth;
    }
    state.units[index].ward &= !held.ward;
    if held.lance {
        crate::catalog::lance::take_back(state, id);
    }
    state.refresh_ongoing_effects();
}

impl HeldMarks {
    pub(super) fn grant(self, state: &mut GameState) {
        if state.unit_index(self.unit).is_some_and(|i| !state.units[i].silenced) {
            self.resolve(state);
        }
    }

    /// Silence on entry prevents capture. Later silence leaves a declared trigger on the storyline.
    pub(crate) fn resolve(self, state: &mut GameState) {
        let Some(index) = state.unit_index(self.unit) else { return };
        if state.units[index].is_disabled() {
            return;
        }
        state.units[index].stealth |= self.stealth;
        if self.ward {
            state.grant_ward_at(index);
        }
        if let Some(mut token) = self.reserved {
            let unit = state.units[index];
            token.owner = unit.controller;
            token.controller = unit.controller;
            token.sq = unit.sq;
            token.region = unit.region;
            state.artifacts.push(token);
            state.realm.artifact_entry_turns.push((token.id, state.turn));
        } else if self.lance {
            crate::catalog::lance::on_entry(state, state.units[index]);
        }
        state.refresh_ongoing_effects();
    }
}

/// Minions that arrive together may silence each other. Only then is it clear who gains a mark
/// (Codex, Lance: a minion that is silenced "immediately" as it enters doesn't).
pub(crate) fn settle(state: &mut GameState, entrants: &[u16]) {
    for &id in entrants {
        let Some(index) = state.unit_index(id).filter(|&index| !state.units[index].is_avatar) else { continue };
        let unit = &mut state.units[index];
        let keywords = unit.card.def().keywords;
        let printed = keywords.entry_marks();
        if unit.silenced || unit.is_disabled() {
            unit.stealth &= !printed.stealth;
            unit.ward &= !printed.ward;
            crate::catalog::lance::take_back(state, id);
            state.refresh_ongoing_effects();
        } else {
            let lance = keywords.has(Keywords::LANCE) && !crate::catalog::lance::carries(state, id);
            HeldMarks { unit: id, stealth: printed.stealth, ward: printed.ward, lance, reserved: None }.grant(state);
        }
    }
}
