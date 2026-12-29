//! Abilities that disable minions at rest. Activity survives child prompts.
use crate::{
    ecs::geometry,
    grid::{CardinalDirection, Loc, adjacent_area},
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

/// A minion whose passive ability disables other minions at rest, and where it reaches.
struct Watcher {
    slot: usize,
    reach: SmallVec<[Loc; 4]>,
}

fn watchers(s: &GameState) -> SmallVec<[Watcher; 4]> {
    use crate::generated_rule_permissions::Interaction::RestingDisable;
    let wrap = s.edges_connected();
    let mut found = SmallVec::new();
    for (slot, u) in s.units.iter().enumerate() {
        if u.silenced || u.independently_disabled() || !watches_rest(u) {
            continue;
        }
        let mut reach = SmallVec::new();
        match u.card.interaction() {
            Some(RestingDisable { here: local, forward: ahead }) => {
                if u.marked_for_death {
                    continue;
                }
                let forward = if u.controller == 0 { CardinalDirection::North } else { CardinalDirection::South };
                for here in geometry::locations(s, u) {
                    if local {
                        reach.push(here);
                    }
                    if ahead && let Some(sq) = forward.adjacent(here.sq, wrap) {
                        reach.push(Loc { sq, ..here });
                    }
                }
            }
            _ => reach.extend(geometry::squares(adjacent_area(u.sq, wrap)).map(|sq| Loc { sq, region: u.region })),
        }
        found.push(Watcher { slot, reach });
    }
    found
}

/// The slots of the minions these abilities disable, given the slots something else already disables.
///
/// Codex, Minions Disabled While "At Rest": when 2 of these minions apply to one another, the one
/// that is not at rest wins, and keeps winning for as long as the other is at rest. If both are at
/// rest, the older one wins. The loser's ability never applies.
/// `before` leaves out the abilities of minions with that timestamp or a later one.
pub(crate) fn disabled_slots(s: &GameState, already: u64, before: Option<u16>) -> u64 {
    let mut all = watchers(s);
    all.retain(|w| before.is_none_or(|order| s.units[w.slot].passive_order() < order));
    let hits = |w: &Watcher, slot: usize| {
        let u = &s.units[slot];
        slot != w.slot
            && !u.is_avatar
            && !s.active_units.contains(&u.id)
            && !s.unit_cannot_be_modified(u)
            && !crate::catalog::artifacts_avatars::cannot_be_disabled(u)
            && w.reach.iter().any(|&at| geometry::occupies(s, u, at))
    };
    let stops = |w: &Watcher, other: &Watcher| hits(w, other.slot) && !s.units[other.slot].suppress_disables;
    let mut waiting: SmallVec<[&Watcher; 4]> = all
        .iter()
        .filter(|w| already & (1 << w.slot) == 0 || s.units[w.slot].suppress_disables)
        .collect();
    waiting.sort_by_key(|w| {
        let u = &s.units[w.slot];
        let resting = !s.active_units.contains(&u.id);
        // One that is still disabled lost earlier and has been at rest since.
        (resting, resting && u.location_disabled, u.passive_order())
    });
    let mut disabled = 0;
    while !waiting.is_empty() {
        // An ability that another would remove without an answer waits for that other one.
        let next = waiting
            .iter()
            .position(|w| !waiting.iter().any(|other| stops(other, w) && !stops(w, other)))
            .unwrap_or(0);
        let winner = waiting.remove(next);
        disabled |= (0..s.units.len()).filter(|&slot| hits(winner, slot)).fold(0, |mask, slot| mask | 1 << slot);
        waiting.retain(|w| !stops(winner, w));
    }
    disabled
}
