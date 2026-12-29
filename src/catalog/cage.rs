//! Cage of Sidrak's artifact-to-minion carrying relation.

use crate::engine::{Placement, UnitPlacementTarget};
use crate::ecs::{
    access::{AccessPayload, AccessPrompt},
    geometry,
};
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, FootprintRotation, check_state_based_with};
use crate::grid::Loc;
use crate::movement::{ForcedMoves, RelocationHooks, protected_from_forced_move};
use crate::unit_magic::FinalZone;
use crate::state::{Artifact, GameState, Phase, PlayerId};

pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    cage_id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(cage) = state
        .artifacts
        .iter()
        .find(|artifact| artifact.id == cage_id)
        .copied()
    else {
        return false;
    };
    let Some(crate::generated_rule_permissions::EntryChoice::CageMinions{max_power})=cage.card.entry_choice() else {return false};
    if state.artifact_silenced_by_acid_rain(&cage) {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        return true;
    }

    if TRACE {
        trace.push(TraceHit {
            card: cage.card,
            controller: cage.controller,
            hook_kind: HookKind::Genesis,
        });
    }
    let remaining = state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && !unit.marked_for_death
                && state.unit_power(unit) <= max_power
                && !protected_from_forced_move(state, cage.controller, unit)
        })
        .map(|unit| unit.id)
        .collect();
    Capture {
        cage,
        remaining,
        placements: Vec::new(),
        choice: None,
    }
    .advance::<TRACE, R>(state, registry, trace);
    true
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct CapturePlacement {
    pub(crate) unit_id: u16,
    pub(crate) to: Loc,
    pub(crate) rotation: Option<FootprintRotation>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct PlacementChoice {
    cage: Artifact,
    unit_id: u16,
}

impl PlacementChoice {
    fn destination(self) -> Loc {
        Loc {
            sq: self.cage.sq,
            region: self.cage.region,
        }
    }
}

impl AccessPayload for PlacementChoice {
    fn source(self, _: &GameState) -> Option<crate::cards::CardId> {
        Some(self.cage.card)
    }

    fn player(self) -> PlayerId {
        self.cage.controller
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        let Some(index) = state.unit_index(self.unit_id) else {
            return;
        };
        let unit = &state.units[index];
        let terrain = state.terrain_masks();
        for from in geometry::locations(state, unit) {
            for rotation in std::iter::once(None).chain(FootprintRotation::ALL.map(Some)) {
                if geometry::teleport_footprint_to(
                    state,
                    unit,
                    from,
                    self.destination(),
                    rotation,
                    terrain,
                )
                .is_some()
                {
                    offer(Action::ChoosePlacement {
                        placement: Some(Placement::Unit {
                            unit_id: unit.id,
                            from,
                            to: UnitPlacementTarget::Carrier { artifact_id: self.cage.id, rotation },
                        }),
                    });
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Capture {
    cage: Artifact,
    remaining: std::collections::VecDeque<u16>,
    placements: Vec<CapturePlacement>,
    choice: Option<AccessPrompt<PlacementChoice>>,
}

impl Capture {
    pub(crate) fn prompt(&self) -> Option<&AccessPrompt<impl AccessPayload>> {
        self.choice.as_ref()
    }

    fn advance<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        while let Some(unit_id) = self.remaining.pop_front() {
            let Some(index) = state.unit_index(unit_id) else {
                continue;
            };
            let unit = &state.units[index];
            let choice = PlacementChoice {
                cage: self.cage,
                unit_id,
            };
            if unit.footprint.is_some() {
                if let Some(prompt) = AccessPrompt::new_if(state, choice, |offers| !offers.is_empty()) {
                    self.choice = Some(prompt);
                    state.cage_genesis = Some(Box::new(self));
                    return;
                }
            } else if geometry::legal_placement(
                state,
                unit,
                choice.destination(),
                state.terrain_masks(),
            ) {
                self.placements.push(CapturePlacement {
                    unit_id,
                    to: choice.destination(),
                    rotation: None,
                });
            }
        }
        if let Some(moves) =
            crate::ecs::relocate::teleport_captives(state, self.cage.id, &self.placements)
        {
            Arrivals::new(moves).resume::<TRACE, R>(state, registry, trace);
        }
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Action::ChoosePlacement {
        placement: Some(Placement::Unit {
            unit_id,
            from,
            to: UnitPlacementTarget::Carrier { artifact_id, rotation },
        }),
    } = action
    else {
        return Err("choose a Cage placement");
    };
    let pending = state.cage_genesis.as_ref().expect("pending Cage Genesis");
    let choice = pending
        .choice
        .as_ref()
        .expect("pending Cage placement")
        .payload();
    let index = state.unit_index(unit_id).ok_or("missing Cage minion")?;
    let unit = &state.units[index];
    if artifact_id != choice.cage.id
        || unit_id != choice.unit_id
        || !geometry::occupies(state, unit, from)
    {
        return Err("illegal Cage placement");
    }
    let to = geometry::teleport_footprint_to(
        state,
        unit,
        from,
        choice.destination(),
        rotation,
        state.terrain_masks(),
    )
    .ok_or("illegal Cage placement")?;
    let capture = state.cage_genesis.as_mut().expect("pending Cage Genesis");
    AccessPrompt::complete(
        &mut capture.choice,
        player,
        action,
        "illegal Cage placement",
    )?;
    let mut capture = *state.cage_genesis.take().expect("accepted Cage placement");
    capture.placements.push(CapturePlacement {
        unit_id,
        to,
        rotation,
    });
    capture.advance::<TRACE, R>(state, registry, trace);
    Ok(())
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Arrivals {
    moves: ForcedMoves,
    grouped: u32,
    next: usize,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    relocation: Option<RelocationHooks>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    spell: Option<FinalZone>,
    /// The rest of the effect, once everything the arrival triggers is over.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    then: Option<Landed>,
}

/// What an effect does after the unit it moved has landed.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Landed {
    Strike { source: u16, target: u16 },
    Burrow { player: PlayerId, target: u16 },
    TapOthers { id: u16, at: Loc },
}

impl Landed {
    fn resolve(self, state: &mut GameState) {
        match self {
            Self::Strike { source, target } => {
                if let (Some(actor), Some(victim)) = (state.live_unit(source), state.live_unit(target))
                    && geometry::units_share_location(state, &actor, &victim)
                {
                    crate::engine::strike_unit(state, source, target);
                }
            }
            Self::Burrow { player, target } => {
                crate::effects::burrow_minion(state, player, target);
            }
            Self::TapOthers { id, at } => {
                let others: Vec<u16> = state.units.iter()
                    .filter(|u| u.id != id && u.sq == at.sq && u.region == at.region && !u.tapped)
                    .map(|u| u.id)
                    .collect();
                for other in others {
                    crate::effects::tap_unit_id(state, other);
                }
            }
        }
    }
}

/// Put a unit straight at `dest`, then resolve what its arrival triggers.
pub(crate) fn land<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, id: u16, dest: Loc, then: Option<Landed>, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let moves = state.unit_index(id)
        .map_or_else(ForcedMoves::new, |index| teleport_unit_with_moves(state, index, dest));
    Arrivals { then, ..Arrivals::new(moves) }.resume::<TRACE, R>(state, registry, trace);
}

impl Arrivals {
    pub(crate) fn new(moves: ForcedMoves) -> Self {
        Self { moves, grouped: 0, next: 0, relocation: None, spell: None, then: None }
    }

    pub(crate) fn with_spell(mut self, zone: FinalZone) -> Self {
        self.spell = Some(zone);
        self
    }

    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        if let Some(zone) = self.spell {
            zone.transfer(state);
        }
    }

    pub(crate) fn moves(&self) -> &ForcedMoves {
        &self.moves
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if self.advance::<TRACE, R>(state, registry, trace) {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::TeleportArrivals(Box::new(self)));
            return;
        }
        if state.phase == Phase::Over {
            self.finish_canceled(state);
            return;
        }
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::TeleportArrivals(Box::new(self)));
            return;
        }
        // A teleport ends a move for the entire group, including riders
        // and equipment. Finish all arrivals before declaring any draws.
        if state.phase != Phase::Over {
            crate::catalog::vaults::stopped_together::<TRACE>(state, &self.moves, trace);
            if let Some(then) = self.then {
                then.resolve(state);
            }
        }
        if let Some(zone) = self.spell {
            let caller = crate::resolution::declared_draw::Continuation::TeleportSpell(zone);
            if !crate::catalog::vaults::suspend(state, caller) {
                zone.after_deaths(state);
            }
        }
    }

    pub(crate) fn advance<const TRACE: bool, R: ScriptRegistry>(
        &mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) -> bool {
        if self.next == 0 {
            self.grouped = crate::resolution::arrival_order::grouped_moves(state, &self.moves);
        }
        while state.phase != Phase::Over {
            if let Some(hooks) = self.relocation.as_mut() {
                if hooks.advance::<TRACE, R>(state, registry, trace) {
                    return true;
                }
                self.relocation = None;
                if !crate::resolution::death::wait_for_arrival(state)
                    && self.spell.is_none()
                {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
                if state.death_flow.is_some() {
                    return true;
                }
            }
            let Some((unit, to)) = self.moves.get(self.next).copied() else { break };
            self.next += 1;
            if state.unit_index(unit.id).is_none_or(|index| {
                let live = &state.units[index];
                (live.sq, live.region) != (to.sq, to.region)
            }) {
                continue;
            }
            if TRACE {
                trace.push(TraceHit {
                    card: unit.card,
                    controller: unit.controller,
                    hook_kind: HookKind::Teleport { mover: unit.id, to },
                });
            }
            self.relocation = RelocationHooks::for_relocation(state, unit, to, true, self.grouped);
        }
        false
    }
}

pub(crate) fn teleport_unit(state: &mut GameState, index: usize, dest: Loc) {
    if unlock_for_teleport(&mut state.units[index], dest) {
        state.relocate_unit(index, dest.sq, dest.region, false);
    }
}

pub(crate) fn teleport_unit_with_moves(
    state: &mut GameState,
    index: usize,
    dest: Loc,
) -> ForcedMoves {
    use crate::ecs::relocate::{Relocation, plan_unit_relocation};
    use crate::ecs::world::Location;

    if !unlock_for_teleport(&mut state.units[index], dest) {
        return ForcedMoves::new();
    }
    let dest = Location::try_from(dest).expect("checked teleport location");
    plan_unit_relocation(state, index, dest, Relocation::Forced)
        .expect("teleport must preserve world invariants")
        .commit_with_moves()
}

fn unlock_for_teleport(unit: &mut crate::state::Unit, dest: Loc) -> bool {
    if (unit.sq, unit.region) == (dest.sq, dest.region) {
        return false;
    }
    unit.cage_prison = None;
    unit.cage_disabled = false;
    true
}

pub(crate) fn release(state: &mut GameState, cage: u16) {
    for unit in &mut state.units {
        if unit.cage() == Some(cage) {
            unit.cage_prison = None;
            unit.cage_disabled = false;
        }
    }
}

/// Where a Cage of Sidrak is, also while an effect makes it a minion.
pub(crate) fn location(state: &GameState, cage: u16) -> Option<(u8, crate::grid::Region)> {
    let is_cage = |card: crate::cards::CardId|
        matches!(card.entry_choice(), Some(crate::generated_rule_permissions::EntryChoice::CageMinions { .. }));
    if let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == cage) {
        return is_cage(artifact.card).then_some((artifact.sq, artifact.region));
    }
    crate::ecs::animation::form(state, cage).filter(|form| is_cage(form.card()))?;
    let unit = &state.units[state.unit_index(cage)?];
    Some((unit.sq, unit.region))
}

/// Bring the minions locked in a Cage that is a minion itself to where it has moved.
pub(crate) fn follow_animated(state: &mut GameState) {
    for index in 0..state.units.len() {
        if let Some(cage) = state.units[index].cage()
            && crate::ecs::animation::form(state, cage).is_some()
            && let Some((sq, region)) = location(state, cage)
            && !crate::ecs::geometry::holds_artifact(state, &state.units[index], (sq, region))
        {
            let prisoner = &mut state.units[index];
            prisoner.sq = sq;
            prisoner.region = region;
        }
    }
}

pub(crate) fn release_separated(state: &mut GameState, moved_cage: Option<u16>) {
    for index in 0..state.units.len() {
        let unit = state.units[index];
        if let Some(cage) = unit.cage()
            && moved_cage.is_none_or(|id| cage == id)
            && !location(state, cage).is_some_and(|at| crate::ecs::geometry::holds_artifact(state, &unit, at))
        {
            state.units[index].cage_prison = None;
            state.units[index].cage_disabled = false;
        }
    }
}

pub(crate) fn refresh_disables(state: &mut GameState) {
    if !state
        .artifacts
        .iter()
        .any(|artifact| matches!(artifact.card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::CageMinions{..})))
    {
        return;
    }
    for index in 0..state.units.len() {
        let unit = state.units[index];
        if unit.cage_prison.is_some() {
            let disabled = !state.unit_cannot_be_modified(&unit);
            let prisoner = &mut state.units[index];
            prisoner.tapped = true;
            prisoner.cage_disabled = disabled;
            if disabled {
                prisoner.ward = false;
                prisoner.stealth = false;
            }
        }
    }
}
