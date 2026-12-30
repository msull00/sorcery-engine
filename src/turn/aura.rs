use crate::cards::CardId;
use crate::ecs::{forms, geometry, lifecycle};
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit, aura_mask_2x2, valid_aura_anchor};
use crate::grid::{CardinalDirection, Loc, NUM_SQUARES, Region, bit};
use crate::movement::{self, MovePath};
use crate::damage::scripted::Return;
use crate::state::{Aura, GameState, PlayerId, Unit};
use crate::summon::{self, EntryBatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Behavior {
    EntangleTerrain,
    CombatShield,
    EndTurn(EndEffect, AfterEffect),
    OnExpiry(&'static crate::aura_expiry::Program),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndEffect {
    DamageRandomUnitAtopSites(i16),
    SummonAtEachEmptyEnemySite(CardId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterEffect {
    MayStep,
    Finish,
}

pub(crate) fn entangles(state: &GameState, unit: &Unit) -> bool {
    !unit.is_avatar
        && state.auras.iter().any(|aura| {
            aura.card.aura_behavior() == Some(Behavior::EntangleTerrain)
                && !forms::aura_is_silenced(state, aura)
                && geometry::locations(state, unit).any(|at| {
                    at.region != Region::Void
                        && aura.sq_mask & bit(at.sq) != 0
                        && state.sites[usize::from(at.sq)].is_some()
                })
        })
}

pub(crate) fn active(state: &GameState, aura: &Aura, controller: PlayerId) -> bool {
    forms::aura_controller(state, aura) == controller && !forms::aura_is_silenced(state, aura)
}

pub(crate) fn combat_shield_active(state: &GameState, aura: &Aura) -> bool {
    aura.card.aura_behavior() == Some(Behavior::CombatShield)
        && aura.animation
            .and_then(|_| state.unit_index(aura.id))
            .is_none_or(|index| {
                let unit = &state.units[index];
                !unit.silenced && !unit.is_disabled()
            })
}

pub(crate) fn blocks_combat(state: &GameState, at: Loc) -> bool {
    at.region == Region::Surface
        && !state.auras.is_empty()
        && state.sites[usize::from(at.sq)].is_some()
        && state.auras.iter().any(|aura| {
            aura.sq_mask & bit(at.sq) != 0 && combat_shield_active(state, aura)
        })
}

pub(crate) fn age(state: &mut GameState, id: u16) {
    let Some(aura) = state.auras.iter().copied().find(|aura| aura.id == id) else {
        return;
    };
    let duration = crate::generated_cards::aura_duration(aura.card).expect("scheduled aura duration");
    let counter = state
        .aura_turn_counters
        .iter_mut()
        .find(|(aura, _)| *aura == id);
    let next = counter.as_ref().map_or(1, |(_, count)| count.saturating_add(1));
    let expiry = match aura.card.aura_behavior() {
        Some(Behavior::OnExpiry(program)) => Some(program),
        _ => None,
    };
    if next >= duration && expiry.is_none() {
        remove(state, id);
        return;
    }
    if let Some((_, count)) = counter {
        *count = next;
    } else {
        state.aura_turn_counters.push((id, next));
    }
    if next == duration && let Some(program) = expiry {
        let controller = forms::aura_controller(state, &aura);
        crate::aura_expiry::start(state, aura, controller, program);
    }
}

pub(crate) fn remove(state: &mut GameState, id: u16) {
    if let Some(index) = state.auras.iter().position(|aura| aura.id == id) {
        lifecycle::dispel_aura(state, index)
            .expect("expiring aura must fit in its owner's cemetery");
    }
}

pub(crate) fn summon_at_empty_enemy_sites<const TRACE: bool, R: ScriptRegistry>(
    token: CardId,
    state: &mut GameState,
    aura: Aura,
    controller: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let occupied = state.units.iter().fold(0, |mask, unit| {
        mask | geometry::occupied_squares(unit)
    });
    let destinations = aura.sq_mask & state.site_owner_mask(1 - controller) & !occupied;
    let placements: smallvec::SmallVec<[(Loc, bool); 4]> = geometry::squares(destinations)
        .map(|sq| {
            let dest = Loc { sq, region: Region::Surface };
            (dest, summon::order_banishes(state, dest))
        })
        .collect();
    let mut entrants = smallvec::SmallVec::<[u16; 4]>::new();
    for (dest, blocked) in placements {
        if let Some(id) = summon::enter(state, token, controller, controller, dest, blocked) {
            entrants.push(id);
        }
    }
    state.simultaneous_passives(&entrants);
    let mut batch = EntryBatch::default();
    for id in entrants {
        batch.push(id);
    }
    batch.resume::<TRACE, R>(state, registry, trace);
}

pub(crate) fn damage_random_unit_atop_sites<const TRACE: bool, R: ScriptRegistry>(
    amount: i16,
    state: &mut GameState,
    aura: Aura,
    controller: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let candidates: smallvec::SmallVec<[u16; 4]> = state
        .units
        .iter()
        .filter(|unit| {
            geometry::locations(state, unit).any(|at| {
                at.region == Region::Surface
                    && aura.sq_mask & bit(at.sq) != 0
                    && state.sites[usize::from(at.sq)].is_some()
            })
        })
        .map(|unit| unit.id)
        .collect();
    let ctx = EffectCtx {
        source_card: aura.card,
        source_unit: aura.animation.map(|_| aura.id),
        controller,
        sq: aura.sq_mask.trailing_zeros() as u8,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    };
    crate::random::damage_unit::<TRACE, R>(
        state,
        ctx,
        &candidates,
        amount,
        Return::Settlement,
        registry,
        trace,
    );
}

pub(crate) fn steps(state: &GameState, id: u16) -> smallvec::SmallVec<[Loc; 4]> {
    let Some(aura) = state.auras.iter().find(|aura| aura.id == id) else {
        return smallvec::SmallVec::new();
    };
    let terrain = state.terrain_masks();
    if aura.animation.is_some() {
        return state
            .unit_index(id)
            .map(|index| movement::steps_from(state, &state.units[index], terrain).collect())
            .unwrap_or_default();
    }
    // At a wrapped edge the lowest numbered affected square need not be the anchor.
    let Some(anchor) = (0..NUM_SQUARES as u8)
        .filter(|&sq| valid_aura_anchor(sq, terrain.wrap))
        .find(|&sq| aura_mask_2x2(sq, terrain.wrap) == aura.sq_mask)
    else {
        return smallvec::SmallVec::new();
    };
    CardinalDirection::ALL
        .into_iter()
        .filter_map(|direction| direction.adjacent(anchor, terrain.wrap))
        .filter(|&sq| valid_aura_anchor(sq, terrain.wrap))
        .map(|sq| Loc {
            sq,
            region: if terrain.void & bit(sq) != 0 {
                Region::Void
            } else {
                Region::Surface
            },
        })
        .collect()
}

pub(crate) fn step<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let index = state
        .auras
        .iter()
        .position(|aura| aura.id == id)
        .expect("validated aura step");
    if state.auras[index].animation.is_some() {
        let path = MovePath::from_steps(&[dest]).expect("one-step aura move");
        movement::walk::<TRACE, R>(state, id, path, registry, trace);
    } else {
        state.auras[index].sq_mask = aura_mask_2x2(dest.sq, state.edges_connected());
        state.refresh_ongoing_effects();
    }
}

pub(crate) fn west_or_dispel<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.auras.iter().position(|a| a.id == id) else { return };
    let aura = &state.auras[index];
    let terrain = state.terrain_masks();
    let west = |sq| CardinalDirection::West.adjacent(sq, terrain.wrap);
    if aura.animation.is_some() {
        if let Some(unit) = state.unit_index(id)
            && let Some(sq) = west(state.units[unit].sq)
            && let Some(dest) = steps(state, id).into_iter().find(|at| at.sq == sq)
        {
            step::<TRACE, R>(state, id, dest, registry, trace);
            return;
        }
    } else if let Some(shift) = crate::ecs::relocate::AuraShift::plan(aura, terrain, west) {
        shift.commit::<TRACE>(state, index, trace);
        state.refresh_ongoing_effects();
        return;
    }
    remove(state, id);
}

pub(crate) fn rite_of_eruption<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura_id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(aura) = state.auras.iter().copied().find(|aura| aura.id == aura_id) else {
        return;
    };
    if forms::aura_is_silenced(state, &aura) {
        return;
    }
    let controller = forms::aura_controller(state, &aura);
    let center_sq = aura.sq_mask.trailing_zeros() as u8;
    if TRACE {
        trace.push(TraceHit {
            card: aura.card,
            controller,
            hook_kind: crate::effects::HookKind::StartOfTurn,
        });
    }
    let wrap = state.edges_connected();
    let ortho = crate::grid::adjacent_mask(center_sq, wrap);
    let diag = crate::grid::nearby_mask(center_sq, wrap) & !ortho & !bit(center_sq);
    let mut hits = Vec::new();
    for unit in &state.units {
        for at in geometry::locations(state, unit) {
            if at.region == Region::Void || state.sites[usize::from(at.sq)].is_none() {
                continue;
            }
            let amount = if at.sq == center_sq {
                5
            } else if ortho & bit(at.sq) != 0 {
                3
            } else if diag & bit(at.sq) != 0 {
                1
            } else {
                0
            };
            if amount > 0 {
                hits.push((unit.id, amount));
            }
        }
    }
    let ctx = EffectCtx {
        source_card: aura.card,
        source_unit: aura.animation.map(|_| aura.id),
        controller,
        sq: center_sq,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(
        state,
        ctx,
        hits,
        Return::RiteOfEruption {
            aura_id,
            sq: center_sq,
            controller,
        },
        registry,
        trace,
    );
}

pub(crate) fn destroy_rite_square<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    aura_id: u16,
    sq: u8,
    controller: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    state.begin_destruction();
    let cremating = state.cremating;
    crate::effects::destroy_site::<TRACE>(state, sq, controller, trace);
    while let Some(index) = state
        .auras
        .iter()
        .position(|aura| aura.id == aura_id || aura.sq_mask & bit(sq) != 0)
    {
        lifecycle::dispel_aura(state, index)
            .expect("dispelled aura must fit in its owner's cemetery");
    }
    let target_ids: smallvec::SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && !unit.marked_for_death
                && geometry::locations(state, unit)
                    .any(|at| at.sq == sq && at.region != Region::Void)
        })
        .map(|unit| unit.id)
        .collect();
    for id in target_ids {
        if let Some(index) = state.unit_index(id) {
            state.units[index].request_destruction();
        }
    }
    crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
    // The artifacts here were destroyed along with the minions.
    let settling = state.cremating;
    state.cremating = cremating;
    let mut index = 0;
    while index < state.artifacts.len() {
        let artifact = state.artifacts[index];
        if artifact.sq == sq
            && artifact.region != Region::Void
            && state.unit_index(artifact.id).is_none()
        {
            lifecycle::remove_artifact_at(
                state,
                index,
                lifecycle::ArtifactDestination::Cemetery,
                lifecycle::ArtifactOrder::KeepOrder,
            )
            .expect("destroyed artifact must fit in its owner's cemetery");
        } else {
            index += 1;
        }
    }
    state.cremating = settling;
}
