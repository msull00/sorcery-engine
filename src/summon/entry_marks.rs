//! Stealth, Ward and Lance arrive as triggers, with the timing of a Genesis.

use crate::cards::Keywords;
use crate::state::GameState;

/// The marks of a minion that wait for the other player's triggers on its entry.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct HeldMarks {
    unit: u16,
    stealth: bool,
    ward: bool,
    lance: bool,
}

/// Whether `id` belongs to the active player and has just gained a printed mark or a Lance.
pub(crate) fn has(state: &GameState, id: u16) -> bool {
    marks(state, id).is_some()
}

fn marks(state: &GameState, id: u16) -> Option<HeldMarks> {
    let unit = &state.units[state.unit_index(id)?];
    if unit.is_avatar || unit.silenced || unit.controller != state.active_player {
        return None;
    }
    let printed = unit.card.def().keywords;
    let held = HeldMarks {
        unit: id,
        stealth: unit.stealth && printed.entry_marks().stealth,
        ward: unit.ward && printed.entry_marks().ward,
        lance: printed.has(Keywords::LANCE) && crate::catalog::lance::carries(state, id),
    };
    (held.stealth || held.ward || held.lance).then_some(held)
}

/// Take back the marks that `id` gained as it entered, until its own triggers resolve.
pub(super) fn hold(state: &mut GameState, id: u16) -> Option<HeldMarks> {
    let held = marks(state, id)?;
    let index = state.unit_index(id)?;
    // A site that has minions cast there with Stealth gives it as they enter, not as a trigger.
    if state.site_modifiers.stealthed_cast != Some(id) {
        state.units[index].stealth &= !held.stealth;
    }
    state.units[index].ward &= !held.ward;
    if held.lance {
        crate::catalog::lance::take_back(state, id);
    }
    state.refresh_ongoing_effects();
    Some(held)
}

impl HeldMarks {
    /// A minion that has left the realm, or been silenced or disabled, gains nothing.
    pub(super) fn grant(self, state: &mut GameState) {
        let Some(index) = state.unit_index(self.unit) else { return };
        if state.units[index].silenced || state.units[index].is_disabled() {
            return;
        }
        state.units[index].stealth |= self.stealth;
        if self.ward {
            state.grant_ward_at(index);
        }
        if self.lance {
            crate::catalog::lance::on_entry(state, state.units[index]);
        }
        state.refresh_ongoing_effects();
    }
}
