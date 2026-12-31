use crate::ecs::geometry;
use crate::resolution::declared_draw::Continuation;
use crate::effects::{Duration, HookKind, ScriptRegistry, TraceHit, apply_flood_sites};
use crate::engine::{MovementTarget, check_state_based_with};
use crate::grid::{CardinalDirection, NUM_SQUARES, bit};
use crate::movement::{CrossingWalls, ForcedMoves, PushSource, push_units};
use crate::movement::spell::{AfterFire, AfterFireTail};
use crate::sites::rules::resolve_vindictive;
use crate::state::{GameState, Phase, PlayerId};
use crate::unit_magic::FinalZone;

pub(crate) fn valid_origin(state: &GameState, player: PlayerId, origin: u8) -> bool {
    state.sites.get(origin as usize).is_some_and(|slot| {
        slot.is_some_and(|site| !site.is_rubble && site.controller == player)
            && state.terrain_masks().water & bit(origin) != 0
    })
}

pub(crate) fn offer(
    state: &GameState,
    player: PlayerId,
    water: u32,
    mut push: impl FnMut(MovementTarget),
) {
    let mut choices = water & state.site_owner_mask(player);
    while choices != 0 {
        let origin = choices.trailing_zeros() as u8;
        choices &= choices - 1;
        for direction in CardinalDirection::ALL {
            push(MovementTarget::Line { origin, direction });
        }
    }
}

pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    origin: u8,
    direction: CardinalDirection,
    enemies_only: bool,
    zone: FinalZone,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    Wave { player, direction, enemies_only, zone, next: Some(origin), flooded: 0 }.resume::<TRACE, R>(state, registry, trace);
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Wave {
    zone: FinalZone,
    enemies_only:bool,
    player: PlayerId,
    direction: CardinalDirection,
    next: Option<u8>,
    flooded: u32,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct AfterPush {
    wave: Wave,
    moved: ForcedMoves,
}

impl AfterPush {
    pub(crate) fn finish_canceled(&self, state: &mut GameState) {
        self.wave.finish_canceled(state);
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        self.wave.after_push::<TRACE, R>(state, &self.moved, registry, trace);
    }
}

impl Wave {
    pub(crate) fn finish_canceled(self, state: &mut GameState) {
        self.zone.transfer(state);
    }

    pub(crate) fn after_push<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, moved: &ForcedMoves, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        if state.phase == Phase::Over {
            self.finish_canceled(state);
        } else if !self.resolve_stops::<TRACE>(state, moved, trace) {
            self.resume::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn settle_batch<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, moved: ForcedMoves, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.phase == Phase::Over {
            self.finish_canceled(state);
            return;
        }
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::Wave(Box::new(AfterPush { wave: self, moved })));
        } else {
            self.after_push::<TRACE, R>(state, &moved, registry, trace);
        }
    }

    fn resolve_stops<const TRACE: bool>(self, state: &mut GameState, moved: &ForcedMoves, trace: &mut Vec<TraceHit>) -> bool {
        // The next push selects units after this push's reactions have resolved.
        crate::catalog::vaults::stopped_together::<TRACE>(state, moved, trace);
        crate::catalog::vaults::suspend(state, Continuation::WaveOfEviction(self))
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self, state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let player = self.player;
        while let Some(sq) = self.next {
            if state.phase == Phase::Over {
                self.finish_canceled(state);
                return;
            }
            self.next = self.direction.step(sq, 1);
            if state.sites[sq as usize].is_none() {
                continue;
            }
            let destination = self.next.filter(|&dest| state.sites[dest as usize].is_some());
            let wet = bit(sq) | destination.map_or(0, bit);
            // The destination floods at the same time as the occupants arrive.
            let reactions = apply_flood_sites(state, wet & !self.flooded, player, Duration::EndOfTurn);
            self.flooded |= wet;
            let walls = CrossingWalls::capture(state, state.edges_connected());
            let moved = if let Some(to) = destination {
                let mut enemies = 0;
                let mut destinations = [None; NUM_SQUARES];
                for (index, unit) in state.units.iter().enumerate() {
                    if geometry::occupied_squares(unit) & bit(sq) != 0 && (!self.enemies_only || unit.controller != player) {
                        enemies |= 1u64 << index;
                        destinations[usize::from(unit.sq)] = Some(geometry::translated_square(sq, to, unit.sq));
                    }
                }
                push_units(state, PushSource::Magic(player), &destinations, enemies)
            } else {
                ForcedMoves::new()
            };
            resolve_vindictive::<TRACE>(state, player, &reactions, 1, HookKind::SiteModified, trace);
            let crossings = walls.batch(&moved);
            if !crossings.is_empty() {
                AfterFire::crossed::<TRACE, R>(moved, Some(AfterFireTail::Wave(self)), crossings, false, state, registry, trace);
                return;
            }
            if !moved.is_empty() {
                AfterFire::batch::<TRACE, R>(moved, Some(AfterFireTail::Wave(self)), state, registry, trace);
                return;
            }
            check_state_based_with::<TRACE, R>(state, registry, trace);
            if state.phase == Phase::Over {
                self.finish_canceled(state);
                return;
            }
            if state.death_flow.is_some() {
                crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::Wave(Box::new(AfterPush { wave: self, moved })));
                return;
            }

            if self.resolve_stops::<TRACE>(state, &moved, trace) {
                return;
            }
        }
        self.zone.after_deaths(state);
    }
}
