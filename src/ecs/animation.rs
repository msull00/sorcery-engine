//! An animated artifact keeps its entity ID. Only its Unit row is live.
use crate::engine::Activation;
use crate::{
    ecs::geometry,
    engine::Action,
    grid::{Loc, Region, adjacent_area, bit, nearby_mask},
    state::{Artifact, GameState, PlayerId, Unit},
};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Form {
    pub artifact: Artifact,
    factory_power:i16,
    control: Option<Possession>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
struct Possession {
    source: u16,
    player: PlayerId,
    began: u16,
}

// Possession sets the controller when the artifact animates, before its own
// bearer abilities apply. Also order it against independent control effects.
pub(super) fn control_grants(state: &GameState) -> impl Iterator<Item = (u16, PlayerId, u16)> + '_ {
    state.animated_artifacts.iter().filter_map(|form| {
        let control = form.control?;
        Some((form.artifact.id, control.player, control.began))
    })
}

use crate::generated_rule_permissions::AnimationRule::*;

// A bounded location lookup keeps artifact synchronization linear in the board and cargo.
fn factory_area(state:&GameState)->(Reach,[i16;crate::grid::NUM_SQUARES]){
    let mut area=Reach::default();
    let mut powers=[0;crate::grid::NUM_SQUARES];
    for site in state.sites.iter().flatten() {
        let Some(AnimateAdjacentArtifacts {power})=site.card.animation_rule() else {continue};
        if site.is_rubble || state.site_is_silenced(site.sq) || crate::courts::site_is_disabled(state,site) {continue;}
        let adjacent=adjacent_area(site.sq,state.edges_connected());
        for region in geometry::site_regions(state,site.sq) {*area.mask(region)|=adjacent;}
        for sq in geometry::squares(adjacent){powers[sq as usize]=power;}
    }
    (area,powers)
}
/// The squares beside a Factory, for each region that a Factory is in.
#[derive(Clone, Copy, Default)]
struct Reach {
    surface: u32,
    underground: u32,
    underwater: u32,
    /// No site is in the void.
    void: u32,
}

impl Reach {
    fn mask(&mut self, region: Region) -> &mut u32 {
        match region {
            Region::Surface => &mut self.surface,
            Region::Underground => &mut self.underground,
            Region::Underwater => &mut self.underwater,
            Region::Void => &mut self.void,
        }
    }

    fn covers(mut self, sq: u8, region: Region) -> bool {
        *self.mask(region) & bit(sq) != 0
    }
}

pub(crate) fn form(state: &GameState, id: u16) -> Option<&Form> {
    state
        .animated_artifacts
        .iter()
        .find(|f| f.artifact.id == id)
}

impl Form {
    pub(crate) fn power(&self) -> i16 {
        if self.control.is_some() {
            i16::from(self.artifact.card.def().cost.unwrap_or(0))
        } else {
            self.factory_power
        }
    }
}

fn animate(state: &mut GameState, slot: usize, control: Option<Possession>, factory_power: i16) {
    let mut artifact = state.artifacts.remove(slot);
    // An Automaton has no bearer. Keep the conjurer on the stored form
    // for when Poltergeist leaves or a Factory animates the item again.
    if let Some(i) = state
        .artifact_conjurers
        .iter()
        .position(|&(id, _)| id == artifact.id)
    {
        artifact.controller = state.artifact_conjurers.swap_remove(i).1;
    }
    let mut unit = crate::summon::entry_unit(
        state,
        artifact.card,
        artifact.owner,
        control.map_or(artifact.controller, |grant| grant.player),
        Loc {
            sq: artifact.sq,
            region: artifact.region,
        },
    );
    unit.id = artifact.id;
    unit.copied_from = state.artifact_original(artifact.id);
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

// The next refresh reapplies ongoing effects. Discard the controller
// saved under them so it cannot return when those effects end.
fn set_animation_controller(unit: &mut Unit, player: PlayerId) {
    unit.reset_control();
    unit.controller = player;
}

pub(crate) fn sync(state: &mut GameState) {
    if state.artifacts.is_empty() && state.animated_artifacts.is_empty() {
        return;
    }
    let (area,powers) = factory_area(state);
    for i in (0..state.animated_artifacts.len()).rev() {
        let mut f = state.animated_artifacts[i];
        let id = f.artifact.id;
        let Some(slot) = state.unit_index(id) else {
            state.animated_artifacts.swap_remove(i);
            state.artifact_copies.retain(|&a| a != id);
            state.artifact_originals.retain(|&(a, _)| a != id);
            state.artifact_entry_turns.retain(|&(a, _)| a != id);
            state.artifact_counters.retain(|&(a, _)| a != id);
            continue;
        };
        let u = state.units[slot];
        f.artifact.sq = u.sq;
        f.artifact.region = u.region;
        f.artifact.tapped = u.tapped;
        if let Some(Possession { source, .. }) = f.control
            && state.unit_index(source).is_none()
        {
            f.control = None;
            set_animation_controller(&mut state.units[slot], f.artifact.controller);
        }
        f.factory_power=powers[u.sq as usize];
        state.animated_artifacts[i] = f;
        if f.control.is_some()
            || area.covers(u.sq, u.region)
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
    // Every Factory is on the surface.
    if area.surface == 0 {
        return;
    }
    for slot in (0..state.artifacts.len()).rev() {
        if state.remaining_unit_slots() == 0 {
            break;
        }
        let a = state.artifacts[slot];
        if area.covers(a.sq, a.region) {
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
            || !state.can_pay_tap_cost(source)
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
    // Date the grant at activation, even when the Factory already animated the item.
    let control = Some(Possession {
        source: source_id,
        player,
        began: state.control_timestamp(),
    });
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
        set_animation_controller(&mut state.units[slot], player);
    }
    Ok(())
}
