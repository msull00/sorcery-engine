use crate::engine::Placement;
use crate::ecs::{
    access::{AccessPayload, AccessPrompt},
    geometry, relocate::AuraShift,
};
use crate::effects::{HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, DisplaceTarget, FootprintRotation};
use crate::grid::{CardinalDirection, Loc, NUM_SQUARES, Region, TerrainMasks, bit};
use crate::movement::ForcedMoves;
use crate::state::{GameState, PlayerId};
use crate::unit_magic::FinalZone;

impl DisplaceTarget {
    pub(crate) fn choices(
        card: crate::cards::CardId,
        state: &GameState,
        caster: u16,
        player: PlayerId,
        origin: Loc,
        mut offer: impl FnMut(Self),
    ) {
        for unit in &state.units {
            for at in geometry::locations(state, unit) {
                let target = Self::Minion {
                    unit_id: unit.id,
                    at,
                };
                if target.valid(card,state, caster, player, origin) {
                    offer(target);
                }
            }
        }
        for artifact in &state.artifacts {
            let target = Self::Artifact(artifact.id);
            if target.valid(card,state, caster, player, origin) {
                offer(target);
            }
        }
        for aura in &state.auras {
            let target = Self::Aura(aura.id);
            if target.valid(card,state, caster, player, origin) {
                offer(target);
            }
        }
    }

    pub(crate) fn valid(
        self,
        card:crate::cards::CardId,
        state: &GameState,
        caster: u16,
        player: PlayerId,
        origin: Loc,
    ) -> bool {
        let Some(crate::generated_rule_permissions::RelocationSpell::DiagonalTeleport {minions,artifacts,auras})=card.relocation() else {return false};
        if !match self {Self::Minion{..}=>minions,Self::Artifact(_)=>artifacts,Self::Aura(_)=>auras} {return false;}
        let regions = geometry::regions_at(state, origin);
        let shares_region = |at| regions & geometry::regions_at(state, at) != 0;
        match self {
            Self::Minion { unit_id, at } => {
                usize::from(at.sq) < NUM_SQUARES
                    && state.unit_index(unit_id).is_some_and(|index| {
                        let unit = &state.units[index];
                        !unit.is_avatar
                            && super::magic::can_target_unit_from(state, caster, player, card, unit)
                            && geometry::occupies(state, unit, at)
                            && shares_region(at)
                    })
            }
            Self::Artifact(id) => state.artifacts.iter().any(|artifact| {
                artifact.id == id
                    && shares_region(Loc {
                        sq: artifact.sq,
                        region: artifact.region,
                    })
                    && artifact
                        .carried_by
                        .and_then(|bearer| state.unit_index(bearer))
                        .is_none_or(|index| state.sees_past_stealth(caster, player, &state.units[index]))
            }),
            Self::Aura(id) => {
                let terrain = state.terrain_masks();
                state.auras.iter().any(|aura| {
                    aura.id == id
                        && aura.animation.is_none()
                        && geometry::squares(aura.sq_mask).any(|sq| {
                            let region = if terrain.void & bit(sq) == 0 {
                                Region::Surface
                            } else {
                                Region::Void
                            };
                            shares_region(Loc { sq, region })
                        })
                })
            }
        }
    }

    fn destinations(self, state: &GameState, mut offer: impl FnMut(Loc)) {
        let terrain = state.terrain_masks();
        let wrap = terrain.wrap;
        match self {
            Self::Minion { unit_id, at } => {
                let Some(index) = state.unit_index(unit_id) else {
                    return;
                };
                let unit = &state.units[index];
                let from = Loc {
                    sq: unit.sq,
                    region: unit.region,
                };
                let steps = diagonals(at.sq, wrap).fold(0, |mask, (_, sq)| mask | bit(sq));
                let steps = steps & terrain.locations(at.region);
                if unit.footprint.is_none() {
                    for sq in geometry::squares(steps) {
                        let dest = Loc {
                            sq,
                            region: at.region,
                        };
                        if geometry::legal_placement(state, unit, dest, terrain) {
                            offer(dest);
                        }
                    }
                    return;
                }
                for sq in 0..NUM_SQUARES as u8 {
                    let dest = Loc {
                        sq,
                        region: unit.region,
                    };
                    if dest != from
                        && geometry::legal_placement(state, unit, dest, terrain)
                        && geometry::translation_retains_regions(unit, dest, terrain)
                        && geometry::locations(state, &geometry::at_anchor(unit, dest))
                            .any(|part| part.region == at.region && steps & bit(part.sq) != 0)
                    {
                        offer(dest);
                    }
                }
            }
            Self::Artifact(id) => {
                let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == id)
                else {
                    return;
                };
                for (_, sq) in diagonals(artifact.sq, wrap) {
                    if terrain.locations(artifact.region) & bit(sq) != 0 {
                        offer(Loc {
                            sq,
                            region: artifact.region,
                        });
                    }
                }
            }
            Self::Aura(id) => {
                let Some(aura) = state.auras.iter().find(|aura| aura.id == id) else {
                    return;
                };
                for shift in diagonal_shifts(aura, terrain) {
                    offer(shift.dest);
                }
            }
        }
    }

    fn placement_choices(self, state: &GameState, mut offer: impl FnMut(Action)) {
        self.destinations(state, |dest| {
            offer(Action::ChooseDestination { dest })
        });
        let Self::Minion { unit_id, at } = self else {
            return;
        };
        let Some(index) = state.unit_index(unit_id) else {
            return;
        };
        let unit = &state.units[index];
        if unit.footprint.is_none() {
            return;
        }
        let terrain = state.terrain_masks();
        for (_, sq) in diagonals(at.sq, terrain.wrap) {
            let dest = Loc {
                sq,
                region: at.region,
            };
            for rotation in [
                FootprintRotation::Clockwise,
                FootprintRotation::HalfTurn,
                FootprintRotation::Counterclockwise,
            ] {
                if geometry::rotated_teleport_anchor(state, unit, at, dest, rotation, terrain)
                    .is_some()
                {
                    offer(Action::ChoosePlacement { placement: Some(Placement::Footprint { dest, rotation }) });
                }
            }
        }
    }

    fn uses_facing(self, state: &GameState) -> bool {
        let Self::Artifact(id) = self else {
            return false;
        };
        state
            .artifacts
            .iter()
            .any(|row| row.id == id && crate::casting::artifact::uses_facing(row.card))
    }
}

type Diagonal = (CardinalDirection, CardinalDirection);

const DIAGONALS: [Diagonal; 4] = {
    use CardinalDirection::*;
    [(North, East), (North, West), (South, East), (South, West)]
};

fn diagonal(sq: u8, (vertical, horizontal): Diagonal, wrap: bool) -> Option<u8> {
    horizontal.adjacent(vertical.adjacent(sq, wrap)?, wrap)
}

fn diagonals(sq: u8, wrap: bool) -> impl Iterator<Item = (Diagonal, u8)> {
    DIAGONALS.into_iter()
        .filter_map(move |direction| diagonal(sq, direction, wrap).map(|dest| (direction, dest)))
}

fn diagonal_shifts(
    aura: &crate::state::Aura, terrain: TerrainMasks,
) -> impl Iterator<Item = AuraShift> + '_ {
    DIAGONALS.into_iter()
        .filter_map(move |direction| {
            AuraShift::plan(aura, terrain, |sq| diagonal(sq, direction, terrain.wrap))
        })
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct Displace {
    player: PlayerId,
    target: DisplaceTarget,
    zone: FinalZone,
    facing_at: Option<Loc>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    parts: Option<u32>,
}

impl AccessPayload for Displace {
    fn source(self, _: &GameState) -> Option<crate::cards::CardId> {
        Some(self.zone.card())
    }

    fn player(self) -> PlayerId {
        self.player
    }

    fn actions(self, state: &GameState, _: PlayerId, mut offer: impl FnMut(Action)) {
        if let (Some(parts), DisplaceTarget::Minion { unit_id, .. }) = (self.parts, self.target) {
            let Some(index) = state.unit_index(unit_id) else {
                return;
            };
            for at in geometry::locations(state, &state.units[index]) {
                if parts & bit(at.sq) != 0 {
                    offer(Action::ChooseEntityAt {
                        entity_id: unit_id,
                        at,
                    });
                }
            }
        } else if self.facing_at.is_some() {
            let DisplaceTarget::Artifact(artifact_id) = self.target else {
                unreachable!("only artifacts have a facing")
            };
            for direction in CardinalDirection::ALL {
                offer(Action::ChooseFacing { artifact_id, direction });
            }
        } else {
            self.target.placement_choices(state, offer);
        }
    }
}

pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    caster: u16,
    player: PlayerId,
    origin: Loc,
    target: DisplaceTarget,
    zone: FinalZone,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // An aura can become a minion after declaration. No part was chosen at cast time.
    let mut target = target;
    let mut parts = 0;
    if let DisplaceTarget::Aura(unit_id) = target
        && state
            .auras
            .iter()
            .any(|aura| aura.id == unit_id && aura.animation.is_some())
        && let Some(index) = state.unit_index(unit_id)
    {
        for at in geometry::locations(state, &state.units[index]) {
            let part = DisplaceTarget::Minion { unit_id, at };
            if part.valid(zone.card(), state, caster, player, origin) {
                if parts == 0 {
                    target = part;
                }
                part.placement_choices(state, |_| parts |= bit(at.sq));
            }
        }
    }
    if !target.valid(zone.card(), state, caster, player, origin) {
        zone.transfer(state);
        return;
    }
    // An enemy's Ward protects the target as the spell resolves, even with nowhere to move it.
    if let DisplaceTarget::Minion { unit_id, .. } = target
        && let Some(index) = state.unit_index(unit_id)
    {
        if crate::effects::unit_ward_blocks(&mut state.units[index], player) {
            // Losing the Ward can kill a minion that has more power while it's Warded.
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
            zone.after_deaths(state);
            return;
        }
        if crate::movement::protected_from_forced_move(state, player, &state.units[index]) {
            zone.transfer(state);
            return;
        }
    }
    let choice = Displace {
        player,
        target,
        zone,
        facing_at: None,
        parts: (parts.count_ones() > 1).then_some(parts),
    };
    if let Some(prompt) = AccessPrompt::new_if(state, choice, |actions| !actions.is_empty()) {
        state.spell_prompts.displace = Some(prompt);
    } else {
        zone.transfer(state);
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let mut choice = state.spell_prompts.displace.as_ref().expect("pending Displace").payload();
    AccessPrompt::complete(
        &mut state.spell_prompts.displace,
        player,
        action,
        "illegal Displace choice",
    )?;
    let moves = match action {
        Action::ChooseEntityAt { entity_id, at } => {
            choice.target = DisplaceTarget::Minion {
                unit_id: entity_id,
                at,
            };
            choice.parts = None;
            state.spell_prompts.displace = Some(AccessPrompt::new(state, choice));
            return Ok(());
        }
        Action::ChooseDestination { dest } if choice.target.uses_facing(state) => {
            choice.facing_at = Some(dest);
            state.spell_prompts.displace = Some(AccessPrompt::new(state, choice));
            return Ok(());
        }
        Action::ChooseDestination { dest } => {
            choice.relocate::<TRACE>(state, dest, None, trace)
        }
        Action::ChooseFacing { direction, .. } => {
            let dest = choice.facing_at.expect("pending Sentinel facing");
            let facing = crate::casting::artifact::facing_index(direction);
            choice.relocate::<TRACE>(state, dest, Some(facing), trace)
        }
        Action::ChoosePlacement { placement: Some(Placement::Footprint { dest, rotation }) } => {
            choice.relocate_footprint(state, dest, rotation).unwrap_or_default()
        }
        _ => unreachable!("validated Displace reply"),
    };
    crate::catalog::cage::Arrivals::new(moves).with_spell(choice.zone)
        .resume::<TRACE, R>(state, registry, trace);
    Ok(())
}

impl Displace {
    fn relocate_footprint(
        self,
        state: &mut GameState,
        dest: Loc,
        rotation: FootprintRotation,
    ) -> Option<ForcedMoves> {
        let DisplaceTarget::Minion { unit_id, at } = self.target else {
            return None;
        };
        let index = state.unit_index(unit_id)?;
        let anchor = geometry::rotated_teleport_anchor(
            state,
            &state.units[index],
            at,
            dest,
            rotation,
            state.terrain_masks(),
        )?;
        crate::ecs::relocate::teleport_rotated_unit(state, index, anchor, rotation)
    }

    fn relocate<const TRACE: bool>(
        self,
        state: &mut GameState,
        dest: Loc,
        facing: Option<u8>,
        trace: &mut Vec<TraceHit>,
    ) -> ForcedMoves {
        match self.target {
            DisplaceTarget::Minion { unit_id, .. } => {
                let Some(index) = state.unit_index(unit_id) else {
                    return ForcedMoves::new();
                };
                crate::catalog::cage::teleport_unit_with_moves(state, index, dest)
            }
            DisplaceTarget::Artifact(id) => {
                let Some((artifact, prisoners)) =
                    crate::ecs::relocate::teleport_artifact(state, id, dest, facing)
                else {
                    return ForcedMoves::new();
                };
                if TRACE {
                    trace.push(TraceHit {
                        card: artifact.card,
                        controller: self.player,
                        hook_kind: HookKind::ArtifactTeleport {
                            artifact: id,
                            to: dest,
                        },
                    });
                }
                prisoners
            }
            DisplaceTarget::Aura(id) => {
                let Some(index) = state.auras.iter().position(|aura| aura.id == id) else {
                    return ForcedMoves::new();
                };
                let shift = diagonal_shifts(&state.auras[index], state.terrain_masks())
                    .find(|shift| shift.dest == dest)
                    .expect("validated aura move");
                shift.commit::<TRACE>(state, index, trace);
                state.refresh_ongoing_effects();
                ForcedMoves::new()
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(prompt) = state.spell_prompts.displace.take() {
        prompt.payload().zone.transfer(state);
    }
}
