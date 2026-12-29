//! An animated artifact keeps its entity ID. Only its Unit row is live.
use crate::engine::Activation;
use crate::{
    catalog::artifacts_avatars::can_tap_unit,
    ecs::geometry,
    engine::Action,
    grid::{Loc, Region, adjacent_area, bit, nearby_mask},
    state::{Artifact, GameState, PlayerId, Unit},
};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Form {
    pub artifact: Artifact,
    factory_power:i16,
    control: Option<(u16, PlayerId)>,
}

use crate::generated_rule_permissions::AnimationRule::*;

// A bounded location lookup keeps artifact synchronization linear in the board and cargo.
fn factory_area(state:&GameState)->(u32,[i16;crate::grid::NUM_SQUARES]){
    let mut area=0;
    let mut powers=[0;crate::grid::NUM_SQUARES];
    for site in state.sites.iter().flatten() {
        let Some(AnimateAdjacentArtifacts {power})=site.card.animation_rule() else {continue};
        if site.is_rubble || state.site_is_silenced(site.sq) || crate::courts::site_is_disabled(state,site) {continue;}
        let adjacent=adjacent_area(site.sq,state.edges_connected());
        area |= adjacent;
        for sq in geometry::squares(adjacent){powers[sq as usize]=power;}
    }
    (area,powers)
}
fn in_area(area: u32, sq: u8, region: Region) -> bool {
    region == Region::Surface && area & bit(sq) != 0
}

pub(crate) fn form(state: &GameState, id: u16) -> Option<&Form> {
    state
        .animated_artifacts
        .iter()
        .find(|f| f.artifact.id == id)
}

impl Form {
    pub(crate) fn card(&self) -> crate::cards::CardId {
        self.artifact.card
    }

    pub(crate) fn power(&self) -> i16 {
        if self.control.is_some() {
            i16::from(self.artifact.card.def().cost.unwrap_or(0))
        } else {
            self.factory_power
        }
    }
}

fn animate(state: &mut GameState, slot: usize, control: Option<(u16, PlayerId)>,factory_power:i16) {
    let mut artifact = state.artifacts.remove(slot);
    let controller = control
        .map(|(_, p)| p)
        .or_else(|| state.artifact_controller(&artifact))
        .unwrap_or(artifact.controller);
    let mut unit = crate::summon::entry_unit(
        state,
        artifact.card,
        artifact.owner,
        controller,
        Loc {
            sq: artifact.sq,
            region: artifact.region,
        },
    );
    unit.id = artifact.id;
    unit.entered_turn = state
        .artifact_entry_turns
        .iter()
        .find_map(|&(id, turn)| (id == artifact.id).then_some(turn))
        .unwrap_or(0);
    unit.tapped = artifact.tapped;
    artifact.carried_by = None;
    if state.artifact_copies.contains(&artifact.id) {
        state.copied_tokens.push(artifact.id);
    }
    state.units.push(unit);
    state.animated_artifacts.push(Form { artifact, control,factory_power });
}

pub(crate) fn sync(state: &mut GameState) {
    if state.artifacts.is_empty() && state.animated_artifacts.is_empty() {
        return;
    }
    crate::catalog::cage::follow_animated(state);
    let (area,powers) = factory_area(state);
    for i in (0..state.animated_artifacts.len()).rev() {
        let mut f = state.animated_artifacts[i];
        let id = f.artifact.id;
        let Some(slot) = state.unit_index(id) else {
            state.animated_artifacts.swap_remove(i);
            state.artifact_copies.retain(|&a| a != id);
            state.artifact_entry_turns.retain(|&(a, _)| a != id);
            state.artifact_counters.retain(|&(a, _)| a != id);
            continue;
        };
        let u = state.units[slot];
        f.artifact.sq = u.sq;
        f.artifact.region = u.region;
        f.artifact.tapped = u.tapped;
        if let Some((source, _)) = f.control
            && state.unit_index(source).is_none()
        {
            f.control = None;
            state.units[slot].controller = f.artifact.controller;
        }
        f.factory_power=powers[u.sq as usize];
        state.animated_artifacts[i] = f;
        if f.control.is_some()
            || in_area(area, u.sq, u.region)
            || u.marked_for_death
            || u.death_request.is_some()
        {
            continue;
        }
        // Never discard a live unit if a malformed input lacks its return slot.
        if state.artifacts.is_full() {
            continue;
        }
        state.animated_artifacts.swap_remove(i);
        state.units.swap_remove(slot);
        state.remove_unit_components(id);
        state.copied_tokens.retain(|&a| a != id);
        state.realm.release_cargo(id, |_, _| false);
        state.artifacts.push(f.artifact);
    }
    if area == 0 {
        return;
    }
    for slot in (0..state.artifacts.len()).rev() {
        if state.remaining_unit_slots() == 0 {
            break;
        }
        let a = state.artifacts[slot];
        if in_area(area, a.sq, a.region) {
            animate(state, slot, None,powers[a.sq as usize]);
        }
    }
}

fn nearby(state: &GameState, source: &Unit, a: &Artifact) -> bool {
    let Some(TapToControlAndAnimateAtCost {diagonal})=source.card.animation_rule() else {return false};
    let reach=if diagonal {nearby_mask} else {adjacent_area};
    geometry::locations(state, source).any(|loc| {
        loc.region == a.region && reach(loc.sq, state.edges_connected()) & bit(a.sq) != 0
    })
}
pub(crate) fn offer(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for source in &state.units {
        if source.controller != player
            || !matches!(source.card.animation_rule(),Some(TapToControlAndAnimateAtCost{..}))
            || source.silenced
            || !can_tap_unit(state, source)
        {
            continue;
        }
        for a in state
            .artifacts
            .iter()
            .filter(|_| state.remaining_unit_slots() > 0)
            .chain(
                state
                    .animated_artifacts
                    .iter()
                    .filter(|f| f.control.is_none())
                    .map(|f| &f.artifact),
            )
        {
            if nearby(state, source, a) {
                out.push(Action::ActivateAbility {
                    source_id: source.id,
                    ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(a.id) },
                });
            }
        }
    }
}
pub(crate) fn activate(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
) -> Result<(), &'static str> {
    let mut legal = Vec::new();
    offer(state, player, &mut legal);
    if !legal.contains(&action) {
        return Err("illegal artifact animation");
    }
    let Action::ActivateAbility { source_id, ability: Activation::Printed { target_unit: Some(id), .. } } = action
    else {
        unreachable!()
    };
    let source = state.unit_index(source_id).unwrap();
    state.units[source].tapped = true;
    let control = Some((source_id, player));
    if let Some(slot) = state.artifacts.iter().position(|a| a.id == id) {
        animate(state, slot, control,0);
    } else {
        let f = state
            .animated_artifacts
            .iter_mut()
            .find(|f| f.artifact.id == id)
            .unwrap();
        f.control = control;
        let slot = state.unit_index(id).unwrap();
        state.units[slot].controller = player;
    }
    if let Some(slot) = state.unit_index(source_id) {
        state.units[slot].interact();
    }
    Ok(())
}
