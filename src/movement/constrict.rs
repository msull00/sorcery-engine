//! The carrier link is the lifetime of the disable and the next untap replacement.
use crate::{
    ecs::{credit::Cause, geometry},
    effects::{HookKind, ScriptRegistry, TraceHit},
    engine::{Action, check_state_based_with},
    movement::forced::{ForcedMovement, Leg, Tail},
    grid::Loc,
    state::{GameState, PlayerId, Unit},
};
fn eligible(state: &GameState, source: &Unit, target: &Unit, at: Loc) -> bool {
    if target.id == source.id
        || !target.is_alive()
        || target.is_avatar
        || target.carried_by.is_some()
        || target.cage().is_some()
        || !geometry::occupies(state, target, at)
        || !state.can_see_unit(source, target)
    {
        return false;
    }
    let mut parent = source.carried_by;
    while let Some(slot) = parent.and_then(|id| state.unit_index(id)) {
        if state.units[slot].id == target.id {
            return false;
        }
        parent = state.units[slot].carried_by;
    }
    true
}
fn constriction(state: &GameState, unit: &Unit) -> Option<(crate::cards::CardId, bool)> {
    use crate::generated_rule_permissions::Interaction;
    crate::abilities_layer::active_rule(state, unit, |card| match card.interaction()? {
        Interaction::ConstrictUntilUntapKill { may_step } => Some((card, may_step)),
        _ => None,
    })
}

pub(crate) fn offer(state: &GameState, p: PlayerId, out: &mut Vec<Action>) {
    for u in &state.units {
        if u.controller != p {
            continue;
        }
        let Some((_, step)) = constriction(state, u) else { continue };
        if !state.can_pay_tap_cost(u)
            || state.units.iter().any(|r| r.carried_by == Some(u.id))
        {
            continue;
        }
        let here = geometry::locations(state, u);
        for at in here.chain(super::steps_from(state, u, state.terrain_masks()).filter(|_|step)) {
            for t in &state.units {
                if eligible(state, u, t, at) {
                    out.push(Action::Constrict {
                        source_id: u.id,
                        target_id: t.id,
                        at,
                    });
                }
            }
        }
    }
}
pub(crate) fn activate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    p: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let mut choices = Vec::new();
    offer(state, p, &mut choices);
    if !choices.contains(&action) {
        return Err("illegal constriction");
    }
    let Action::Constrict {
        source_id,
        target_id,
        at,
    } = action
    else {
        unreachable!()
    };
    let slot = state.unit_index(source_id).unwrap();
    state.units[slot].tapped = true;
    if TRACE {
        trace.push(TraceHit {
            card: constriction(state, &state.units[slot]).expect("validated constriction").0,
            controller: p,
            hook_kind: HookKind::Activate,
        });
    }
    let leg = (!geometry::occupies(state, &state.units[slot], at))
        .then(|| Leg::along(state, source_id, &[at]).unwrap().lure());
    ForcedMovement::new(
        p,
        leg,
        Tail::Constrict {
            source_id,
            target_id,
            at,
        },
    )
    .run::<TRACE, R>(state, registry, trace);
    Ok(())
}
pub(crate) fn bind<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: u16,
    target: u16,
    at: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let (Some(i), Some(j)) = (state.unit_index(source), state.unit_index(target))
        && geometry::occupies(state, &state.units[i], at)
        && eligible(state, &state.units[i], &state.units[j], at)
    {
        let player = state.units[i].controller;
        let t = &mut state.units[j];
        if !crate::effects::unit_ward_blocks(t, player) {
            t.carried_by = Some(source);
            t.constricted_by = std::num::NonZeroU16::new(source);
        }
    }
    // Finish the interaction after the optional step, even if Ward stopped the bind.
    if let Some(i) = state.unit_index(source) {
        state.units[i].begin_interaction();
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
}

impl GameState {
    pub(crate) fn untap_at(&mut self, index: usize) {
        if !self.units[index].tapped || self.untap_blocked(index) {
            return;
        }
        let u = &mut self.units[index];
        if std::mem::take(&mut u.skip_untap) || u.cage().is_some() {
            return;
        }
        let id = u.id;
        if constriction(self, &self.units[index]).is_some()
            && let Some(victim) = self.realm
                .units
                .iter_mut()
                .find(|t| t.constricted_by.map(std::num::NonZeroU16::get) == Some(id) && t.carried_by == Some(id))
        {
            victim.request_destruction();
            self.kill_credit
                .record(Cause::Ability, Some(id), Some(victim.id));
        } else {
            self.units[index].tapped = false;
        }
    }
}
