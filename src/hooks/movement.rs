use crate::cards::Keywords;
use crate::generated_rule_permissions::SiteContact::*;
use crate::grid::Loc;
use crate::hooks::CardHooks;
use crate::state::{GameState, Site};

/// A minion enters a site at either level, but not by moving between them (Codex, Enter).
pub(crate) fn applies(
    state: &GameState, site: Site, unit: &crate::state::Unit, from: Option<Loc>, to: Loc,
) -> bool {
    match site.card.site_contact() {
        Some(KillEnteringMinion { spare_airborne }) => {
            to.sq == site.sq
                && from.is_none_or(|from| from.sq != site.sq)
                && !unit.is_avatar
                && (!spare_airborne || !state.unit_keywords(unit).has(Keywords::AIRBORNE))
        }
        _ => true,
    }
}

fn kill_entering(
    state: &mut GameState,
    site: Site,
    id: u16,
    from: Option<Loc>,
    to: Loc,
    _final_step: bool,
) {
    let Some(index) = state.unit_index(id) else {
        return;
    };
    let unit = state.units[index];
    if !applies(state, site, &unit, from, to) {
        return;
    }
    if unit.ward && !unit.is_disabled() {
        state.units[index].ward = false;
    } else {
        state.units[index].request_destruction();
    }
}

fn crossing_damage(
    state: &GameState,
    site: Site,
    id: u16,
    from: Option<Loc>,
    to: Loc,
) -> Option<i16> {
    let crossed = from.is_some_and(|from| from.sq == site.sq) != (to.sq == site.sq);
    let enemy = state
        .unit_index(id)
        .is_some_and(|index| state.units[index].controller != site.controller);
    let CrossingDamage {
        enemies_only,
        amount,
    } = site.card.site_contact()?
    else {
        return None;
    };
    (crossed && (!enemies_only || enemy)).then_some(amount)
}

pub fn register(table: &mut [CardHooks]) {
    for (id, hooks) in table.iter_mut().enumerate() {
        match crate::cards::CardId(id as u16).site_contact() {
            Some(KillEnteringMinion { .. }) => hooks.site_movement = Some(kill_entering),
            Some(CrossingDamage { .. }) => hooks.site_movement_damage = Some(crossing_damage),
            None => {}
        }
    }
}
