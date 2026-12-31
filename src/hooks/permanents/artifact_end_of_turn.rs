use crate::ecs::{geometry, relocate};
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::generated_rule_permissions::ArtifactPull;
use crate::grid::{GRID_H, GRID_W, Loc, adjacent_area, adjacent_mask, nearby_mask, xy_of};
use crate::movement::{CrossingWalls, forced, protected_from_forced_move, spell::AfterFire};
use crate::state::{Artifact, GameState, PlayerId, UNIT_CAPACITY, Unit};

pub(crate) fn attachment_choices(state: &GameState, artifact_id: u16)
    -> smallvec::SmallVec<[crate::ecs::turn::Choice; 4]>
{
    use crate::{ecs::{geometry, turn::Choice}, engine::Action, generated_rule_permissions::TurnEvent, grid::Loc};
    let mut choices = smallvec::SmallVec::new();
    let Some(a) = state.artifacts.iter().find(|a| a.id == artifact_id) else { return choices };
    let Some(TurnEvent::EndAttachIfAbandoned { diagonal }) = a.card.turn_event() else { return choices };
    if a.carried_by.is_some() || state.artifact_silenced_by_acid_rain(a) { return choices }
    let wrap = state.edges_connected();
    let area = if diagonal { nearby_mask(a.sq, wrap) } else { adjacent_area(a.sq, wrap) };
    for u in &state.units {
        if !u.is_avatar && u.is_alive() && geometry::squares(area & geometry::occupied_squares(u))
            .any(|sq| geometry::occupies(state, u, Loc { sq, region: a.region })) {
            choices.push(Choice::Reply(Action::ChooseBearer { artifact_id, unit_id: u.id }));
        }
    }
    choices
}

pub(crate) fn attach(state: &mut GameState, artifact_id: u16, unit_id: u16) {
    let unit = state.units[state.unit_index(unit_id).expect("validated bearer")];
    let artifact = state.artifacts.iter_mut().find(|a| a.id == artifact_id).expect("validated artifact");
    artifact.carried_by = Some(unit_id);
    artifact.sq = unit.sq;
    artifact.region = unit.region;
}

/// The squares 1 step closer to the Rock that `item` can be pulled to. All are equally near it.
fn pull_steps(state: &GameState, rock: &Artifact, rule: ArtifactPull, item: &Artifact) -> smallvec::SmallVec<[u8; 4]> {
    let ArtifactPull::StepTowardSource { include_bearer, same_region } = rule;
    if !include_bearer && item.carried_by.is_some() {
        return smallvec::SmallVec::new();
    }
    closer_steps(state, rock, same_region, Loc { sq: item.sq, region: item.region })
}

fn closer_steps(state: &GameState, rock: &Artifact, same_region: bool, item: Loc) -> smallvec::SmallVec<[u8; 4]> {
    if item.sq == rock.sq || (same_region && item.region != rock.region) {
        return smallvec::SmallVec::new();
    }
    let terrain = state.terrain_masks();
    let (rx, ry) = xy_of(rock.sq);
    let distance = |sq| {
        let (x, y) = xy_of(sq);
        let (dx, dy) = (x.abs_diff(rx), y.abs_diff(ry));
        if terrain.wrap { dx.min(GRID_W - dx) + dy.min(GRID_H - dy) } else { dx + dy }
    };
    let candidates = adjacent_mask(item.sq, terrain.wrap) & terrain.locations(item.region);
    geometry::squares(candidates).filter(|&sq| distance(sq) < distance(item.sq)).collect()
}

/// The first artifact carried with `item`. What 1 unit carries in a square is pulled together.
fn pull_leader(state: &GameState, item: &Artifact) -> u16 {
    let Some(bearer) = item.carried_by else { return item.id };
    state.artifacts.iter()
        .filter(|other| other.carried_by == Some(bearer) && other.sq == item.sq)
        .map(|other| other.id)
        .min().unwrap_or(item.id)
}

fn can_pull_unit(state: &GameState, controller: PlayerId, unit: &Unit) -> bool {
    !unit.marked_for_death && unit.cage().is_none()
        && !protected_from_forced_move(state, controller, unit)
        && !crate::catalog::minion_flights::in_belly(state, unit)
}

// Automatons live in the unit list. An equipped one already moves with its gear.
fn automaton_steps(state: &GameState, rock: &Artifact, rule: ArtifactPull, unit: &Unit) -> smallvec::SmallVec<[u8; 4]> {
    let ArtifactPull::StepTowardSource { same_region, include_bearer } = rule;
    // Disabling clears keywords after type changes. An animated artifact is still an artifact.
    let disabled_artifact = unit.is_disabled() && !unit.is_avatar
        && unit.card.def().card_type == crate::cards::CardType::Artifact;
    if !(disabled_artifact || crate::catalog::zone_choices::is_automaton(state, unit))
        || (include_bearer && state.artifacts.iter().any(|a| a.carried_by == Some(unit.id) && a.sq == unit.sq))
    {
        return smallvec::SmallVec::new();
    }
    let region = unit.region;
    let mut steps = closer_steps(state, rock, same_region, Loc { sq: unit.sq, region });
    let terrain = state.terrain_masks();
    steps.retain(|&mut sq| forced::step_legal(state, unit, Loc { sq, region }, terrain));
    steps
}

fn picked_step(chosen: &[(u16, u8)], leader: u16, steps: &[u8]) -> Option<u8> {
    chosen.iter().find(|&&(id, sq)| id == leader && steps.contains(&sq)).map(|&(_, sq)| sq)
        .or_else(|| steps.first().copied())
}

/// The next artifact with more than 1 equally near step, and those steps. The Rock's controller
/// chooses, as with other movement along equally short paths (Codex, Move).
pub(crate) fn next_pull_choice(
    state: &GameState, rock: &Artifact, rule: ArtifactPull, chosen: &[(u16, u8)],
) -> Option<(u16, smallvec::SmallVec<[crate::ecs::turn::Choice; 4]>)> {
    let controller = state.artifact_controller(rock).unwrap_or(rock.controller);
    state.artifacts.iter()
        .filter(|item| pull_leader(state, item) == item.id)
        .map(|item| (item.id, item.region, pull_steps(state, rock, rule, item)))
        .chain(state.units.iter()
            .filter(|u| can_pull_unit(state, controller, u))
            .map(|u| (u.id, u.region, automaton_steps(state, rock, rule, u))))
        .filter(|(id, _, steps)| steps.len() > 1 && chosen.iter().all(|(picked, _)| picked != id))
        .map(|(id, region, steps)| (id, steps.into_iter().map(|sq| {
            crate::ecs::turn::Choice::Reply(crate::engine::Action::ChooseStep { dest: Some(Loc { sq, region }) })
        }).collect()))
        // The reply names a step, so its artifact must be stable across slot reordering.
        .min_by_key(|(id, _)| *id)
}

pub(crate) fn pull_artifacts<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    rock: Artifact,
    rule: ArtifactPull,
    chosen: &[(u16, u8)],
    controller: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let terrain = state.terrain_masks();

    // Plan from the original locations. Several carried items pull their bearer
    // together, and a blocked bearer cannot prevent the artifacts from moving.
    let mut items = Vec::new();
    let mut destinations = [None; UNIT_CAPACITY];
    let mut artifacts: smallvec::SmallVec<[_; 8]> = state.artifacts.iter().copied().enumerate().collect();
    artifacts.sort_unstable_by_key(|(_, item)| item.id);
    for (slot, item) in artifacts {
        let leader = pull_leader(state, &item);
        let steps = pull_steps(state, &rock, rule, &item);
        let Some(sq) = picked_step(chosen, leader, &steps) else { continue };
        items.push((slot, item, Loc { sq, region: item.region }));
        if let Some(index) = item.carried_by.and_then(|id| state.unit_index(id)) {
            let unit = &state.units[index];
            let to = Loc {
                sq: geometry::translated_square(item.sq, sq, unit.sq),
                region: unit.region,
            };
            if forced::step_legal(state, unit, to, terrain) {
                destinations[index].get_or_insert(to);
            }
        }
    }
    let mut eligible = 0;
    for (index, unit) in state.units.iter().enumerate() {
        if can_pull_unit(state, controller, unit) {
            eligible |= 1u64 << index;
            let steps = automaton_steps(state, &rock, rule, unit);
            if let Some(sq) = picked_step(chosen, unit.id, &steps) {
                destinations[index] = Some(Loc { sq, region: unit.region });
            }
        }
    }
    let walls = CrossingWalls::capture(state, terrain.wrap);
    let mut moves = relocate::plan_unit_displacements(state, &destinations, eligible)
        .expect("checked artifact pulls")
        .commit();
    for (slot, item, to) in items {
        if TRACE {
            trace.push(TraceHit {
                card: item.card,
                controller: item.controller,
                hook_kind: HookKind::ArtifactStep { from: item.sq, to: to.sq },
            });
        }
        if state.artifacts[slot].sq != to.sq {
            state.artifacts[slot].carried_by = None;
            state.artifacts[slot].sq = to.sq;
            relocate::relocate_cage_prisoners(state, &item, to, &mut moves);
        }
    }
    state.refresh_ongoing_effects();
    AfterFire::pushed::<TRACE, R>(moves, walls, None, state, registry, trace);
}
