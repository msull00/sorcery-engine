use crate::generated_rule_permissions::{COLLECTION_BOULDER,RelicEvent};
use crate::ecs::{
    geometry,
    lifecycle::{NewEntity, Spawned, spawn_one},
};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, Activation};
use crate::grid::{CardinalDirection, Loc, Region, bit};
use crate::state::{Artifact, GameFormat, GameState, PlayerId, Site, Unit};

#[derive(Clone, Copy)]
enum Source {
    Collection(usize),
    Limited,
}

fn source(state: &GameState, player: PlayerId) -> Option<Source> {
    if state.format == GameFormat::Limited {
        Some(Source::Limited)
    } else {
        let boulder = COLLECTION_BOULDER;
        state.players[usize::from(player)]
            .collection
            .iter()
            .position(|&candidate| candidate == boulder)
            .map(Source::Collection)
    }
}

fn can_conjure(state: &GameState, site: &Site) -> bool {
    state.next_id != 0 && state.remaining_artifact_slots() != 0 && source(state, site.controller).is_some()
}

pub(crate) fn trap_access_cost(state: &GameState, site: &Site) -> u8 {
    if can_conjure(state, site) {
        crate::collection::access_cost(state)
    } else {
        0
    }
}

pub(crate) fn trap_offer(
    state: &GameState,
    site: &Site,
    offer: &mut dyn FnMut(CardinalDirection, Region),
) {
    if !can_conjure(state, site) {
        return;
    }
    let below = if state.terrain_masks().water & bit(site.sq) != 0 {
        Region::Underwater
    } else {
        Region::Underground
    };
    for region in [Region::Surface, below] {
        for direction in CardinalDirection::ALL {
            offer(direction, region);
        }
    }
}

pub(crate) fn trap_resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    direction: CardinalDirection,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(source) = source(state, ctx.controller) else {
        return;
    };
    if state.terrain_masks().locations(ctx.region) & bit(ctx.sq) == 0 {
        return;
    }
    let entry = NewEntity::Artifact(Artifact {
        id: 0,
        card: COLLECTION_BOULDER,
        owner: ctx.controller,
        controller: ctx.controller,
        sq: ctx.sq,
        region: ctx.region,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    let Ok(Spawned::Artifact(id)) = spawn_one(state, entry) else {
        return;
    };
    if let Source::Collection(index) = source {
        state.players[usize::from(ctx.controller)]
            .collection
            .remove(index);
    }
    let index = state
        .artifacts
        .iter()
        .position(|row| row.id == u16::from(id))
        .expect("conjured Rolling Boulder");
    roll::<TRACE, R>(
        state,
        index,
        ctx.controller,
        direction,
        None,
        registry,
        trace,
    );
}

fn can_push(state: &GameState, player: PlayerId, unit: &Unit, boulder: &Artifact) -> bool {
    crate::combat::can_move_or_attack(state, player, unit)
        && !unit.marked_for_death
        && state.artifacts_modify(unit)
        && geometry::occupies(
            state,
            unit,
            Loc {
                sq: boulder.sq,
                region: boulder.region,
            },
        )
}

pub(crate) fn offer_pushes(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    for boulder in &state.artifacts {
        if !matches!(boulder.card.relic_event(),Some(RelicEvent::TapHereToRoll{..}))
            || state.artifact_silenced_by_acid_rain(boulder)
        {
            continue;
        }
        for unit in state
            .units
            .iter()
            .filter(|unit| can_push(state, player, unit, boulder))
        {
            out.extend(
                CardinalDirection::ALL.map(|direction| {
                    Action::activate(boulder.id, Activation::Push { pusher_id: unit.id, direction })
                }),
            );
        }
    }
}

pub(crate) fn push<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    artifact_id: u16,
    unit_id: u16,
    direction: CardinalDirection,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let artifact_index = state
        .artifacts
        .iter()
        .position(|boulder| {
            boulder.id == artifact_id
                && matches!(boulder.card.relic_event(),Some(RelicEvent::TapHereToRoll{..}))
                && !state.artifact_silenced_by_acid_rain(boulder)
        })
        .ok_or("no available Rolling Boulder")?;
    let unit_index = state
        .unit_index(unit_id)
        .filter(|&index| {
            can_push(
                state,
                player,
                &state.units[index],
                &state.artifacts[artifact_index],
            )
        })
        .ok_or("illegal Rolling Boulder pusher")?;
    let unit = &mut state.units[unit_index];
    unit.tapped = true;
    unit.interact();
    if TRACE {
        trace.push(TraceHit {
            card: state.artifacts[artifact_index].card,
            controller: player,
            hook_kind: HookKind::Activate,
        });
    }
    roll::<TRACE, R>(
        state,
        artifact_index,
        player,
        direction,
        Some(unit_id),
        registry,
        trace,
    );
    Ok(())
}

fn roll<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    index: usize,
    player: PlayerId,
    direction: CardinalDirection,
    spared_pusher: Option<u16>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let boulder = state.artifacts[index];
    let origin = Loc {
        sq: boulder.sq,
        region: boulder.region,
    };
    let terrain = state.terrain_masks();
    let available = terrain.locations(origin.region);
    let mut visited = bit(origin.sq);
    let mut step_from = origin.sq;
    let mut moved = false;
    while let Some(next) = direction.adjacent(step_from, terrain.wrap) {
        if available & bit(next) == 0 {
            break;
        }
        if TRACE {
            trace.push(TraceHit {
                card: boulder.card,
                controller: player,
                hook_kind: HookKind::ArtifactStep {
                    from: step_from,
                    to: next,
                },
            });
        }
        moved = true;
        step_from = next;
        if visited & bit(next) != 0 {
            // The completed circuit returns to its origin before repeating a step.
            break;
        }
        visited |= bit(next);
    }
    if moved {
        let row = &mut state.artifacts[index];
        row.sq = step_from;
        row.carried_by = None;
        state.refresh_ongoing_effects();
    }
    let Some(RelicEvent::TapHereToRoll{damage})=boulder.card.relic_event() else {return};
    let hits = state
        .units
        .iter()
        .filter(|unit| {
            Some(unit.id) != spared_pusher && geometry::overlaps_area(state, unit, origin, visited)
        })
        .map(|unit| (unit.id, damage))
        .collect::<Vec<_>>();
    let ctx = EffectCtx {
        source_card: boulder.card,
        source_unit: None,
        controller: player,
        sq: origin.sq,
        region: origin.region,
        target_unit: None,
        target_sq: None,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(
        state,
        ctx,
        hits,
        crate::damage::scripted::Return::Settlement,
        registry,
        trace,
    );
}
