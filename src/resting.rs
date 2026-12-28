//! Directional disable fields apply to stationary minions. Activity survives child prompts.
use crate::{
    ecs::geometry,
    grid::{CardinalDirection, Loc},
    state::{GameState, Unit},
};
use smallvec::SmallVec;

/// Cards whose effect depends on which minions are at rest.
fn watches_rest(u: &Unit) -> bool {
    matches!(u.card.interaction(), Some(crate::generated_rule_permissions::Interaction::RestingDisable { .. }))
        || u.card.minion_passive() == Some(crate::sites::rules::MinionPassive::DisableAdjacentRestingMinions)
}

pub(crate) fn mark(s: &mut GameState, id: u16) {
    if s.units.iter().any(watches_rest) && !s.active_units.contains(&id) {
        s.active_units.push(id);
    }
}
pub(crate) fn settle(s: &mut GameState) {
    if !s.active_units.is_empty() && !s.has_pending_response() && !s.is_combat_pending() {
        s.active_units.clear();
        s.refresh_ongoing_effects();
    }
}
pub(crate) struct Field(SmallVec<[(u16, Loc); 4]>);
pub(crate) fn field(s: &GameState) -> Field {
    let mut cells = SmallVec::new();
    for u in s.units.iter().filter(|u| {
        matches!(u.card.interaction(),Some(crate::generated_rule_permissions::Interaction::RestingDisable{..}))
            && !u.silenced
            && !u.independently_disabled()
            && !u.marked_for_death
    }) {
        let Some(crate::generated_rule_permissions::Interaction::RestingDisable{here:local,forward:ahead})=u.card.interaction() else{continue};
        let forward = if u.controller == 0 {
            CardinalDirection::North
        } else {
            CardinalDirection::South
        };
        for here in geometry::locations(s, u) {
            if local {cells.push((u.id, here));}
            if ahead && let Some(sq) = forward.adjacent(here.sq, s.edges_connected()) {
                cells.push((u.id, Loc { sq, ..here }));
            }
        }
    }
    Field(cells)
}
impl Field {
    pub(crate) fn disables(&self, s: &GameState, u: &Unit) -> bool {
        !self.0.is_empty()
            && !s.active_units.contains(&u.id)
            && self
                .0
                .iter()
                .any(|&(id, at)| id != u.id && geometry::occupies(s, u, at))
    }
}
