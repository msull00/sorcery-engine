use crate::effects::{HookKind, ScriptRegistry, TargetSpec, TraceHit, valid_aura_anchor};
use crate::engine::{MovementTarget, check_state_based_with};
use crate::grid::{CardinalDirection, Loc, NUM_SQUARES, Region, bit};
use crate::movement::{
    CrossingDamage, CrossingWalls, ForcedMoves, PushSource, RelocationHooks, push_units, trace_step,
};
use super::subsurface::Raise;
use crate::state::{GameState, Phase, PlayerId};
use crate::unit_magic::FinalZone;

/// A simultaneous push declares each moving pseudopod before committing
/// any of the positions. The shape stays intact while its anchor is chosen.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) enum Push {
    Spell { card: crate::cards::CardId, target: MovementTarget, zone: FinalZone },
    Column { col: u8, east: bool },
}

impl Push {
    pub(crate) fn choices(
        self, state: &GameState, player: PlayerId, unit: &crate::state::Unit,
        destinations: &super::PushDestinations, mut offer: impl FnMut(Loc, Loc),
    ) {
        use crate::ecs::geometry;
        let source = match self {
            Self::Spell { .. } => PushSource::Magic(player),
            Self::Column { .. } => PushSource::Site(player),
        };
        if !geometry::expands(unit) || !source.can_move(state, unit) {
            return;
        }
        let terrain = state.terrain_masks();
        for from in geometry::locations(state, unit) {
            let applies = match self {
                Self::Spell { .. } => from.region == Region::Surface,
                Self::Column { col, .. } => from.sq % crate::grid::GRID_W as u8 == col
                    && terrain.land & bit(from.sq) != 0,
            };
            let Some(sq) = destinations[usize::from(from.sq)].filter(|_| applies) else { continue };
            let dest = Loc { sq, region: from.region };
            let mut part = *unit;
            geometry::anchor_on(&mut part, from);
            if super::forced::step_from_anchor(state, &part, dest, terrain) {
                offer(from, dest);
            }
        }
    }

    pub(super) fn declare(
        self, state: &mut GameState, player: PlayerId, destinations: &super::PushDestinations, after: Option<u16>,
    ) -> bool {
        use crate::ecs::{access::AccessPrompt, forms::Choice, geometry};
        let mut movers: smallvec::SmallVec<[u16; 2]> = state.units.iter()
            .filter(|u| geometry::expands(u) && after.is_none_or(|last| u.id > last))
            .map(|u| u.id).collect();
        movers.sort_unstable();
        for id in movers {
            let slot = state.unit_index(id).expect("declaring mover");
            let mut origins = smallvec::SmallVec::<[Loc; 4]>::new();
            self.choices(state, player, &state.units[slot], destinations, |from, _| origins.push(from));
            match origins.as_slice() {
                [] => {}
                [only] => geometry::anchor_on(&mut state.units[slot], *only),
                _ => {
                    let choice = Choice::PushOrigin { player, id, effect: self, destinations: *destinations };
                    state.form_choice = Some(AccessPrompt::new(state, choice));
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        self, state: &mut GameState, player: PlayerId, id: u16, registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Spell { card, target, zone } => target.resolve_after::<TRACE, R>(card, zone, state, player, Some(id), registry, trace),
            Self::Column { col, east } => super::site_displacement::slide_after::<TRACE, R>(
                state, player, col, east, Some(id), registry, trace,
            ),
        }
    }
}

impl MovementTarget {
    pub(crate) fn valid(&self, state: &GameState, player: PlayerId, spec: TargetSpec) -> bool {
        match self {
            Self::Line { origin, .. } => {
                spec == TargetSpec::WaterLine
                    && crate::catalog::wave_of_eviction::valid_origin(state, player, *origin)
            }
            Self::Direction(_) => spec == TargetSpec::CardinalDirection,
            Self::Rotation { anchor, .. } => {
                spec == TargetSpec::SquareRotation && valid_aura_anchor(*anchor, state.edges_connected())
            }
        }
    }

    pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
        self,
        card: crate::cards::CardId,
        zone: FinalZone,
        state: &mut GameState,
        player: PlayerId,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        self.resolve_after::<TRACE, R>(card, zone, state, player, None, registry, trace);
    }

    fn resolve_after<const TRACE: bool, R: ScriptRegistry>(
        self, card: crate::cards::CardId, zone: FinalZone, state: &mut GameState, player: PlayerId, after: Option<u16>,
        registry: &R, trace: &mut Vec<TraceHit>,
    ) {
        let terrain = state.terrain_masks();
        let site_mask = terrain.land | terrain.water;
        use crate::generated_rule_permissions::RelocationSpell::*;
        let mut destinations = [None; NUM_SQUARES];
        let (artifacts,auras)=match card.relocation() {
            Some(PushSurfaceCardinal {artifacts,auras}|RotateSurfaceSquare {artifacts,auras})=>(artifacts,auras),
            Some(FloodLineFromAlliedWater {enemies_only})=>{
                if let Self::Line {origin,direction}=self {
                    crate::catalog::wave_of_eviction::resolve::<TRACE,R>(state,player,origin,direction,enemies_only,zone,registry,trace);
                }
                return;
            }
            _=>return,
        };
        match self {
            Self::Line { .. } => return,
            Self::Direction(direction) => {
                for (sq, dest) in destinations.iter_mut().enumerate() {
                    *dest = direction.adjacent(sq as u8, terrain.wrap);
                }
            }
            Self::Rotation { anchor, clockwise } => {
                let east = CardinalDirection::East
                    .adjacent(anchor, terrain.wrap)
                    .unwrap();
                let north = CardinalDirection::North
                    .adjacent(anchor, terrain.wrap)
                    .unwrap();
                let northeast = CardinalDirection::East
                    .adjacent(north, terrain.wrap)
                    .unwrap();
                let ring = if clockwise {
                    [anchor, north, northeast, east]
                } else {
                    [anchor, east, northeast, north]
                };
                for (index, &from) in ring.iter().enumerate() {
                    destinations[from as usize] = Some(ring[(index + 1) % ring.len()]);
                }
            }
        }

        // Auras can enter the void. Other cards need a site at both ends.
        let aura_destinations = destinations;
        for (from, to) in destinations.iter_mut().enumerate() {
            if site_mask & bit(from as u8) == 0 || to.is_some_and(|sq| site_mask & bit(sq) == 0) {
                *to = None;
            }
        }
        if (Push::Spell { card, target: self, zone }).declare(state, player, &destinations, after) {
            return;
        }
        let selected = state
            .units
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.region == Region::Surface)
            .fold(0, |mask, (index, _)| mask | (1u64 << index));
        let walls = CrossingWalls::capture(state, terrain.wrap);
        let mut moves = push_units(state, PushSource::Magic(player), &destinations, selected);

        for index in 0..state.artifacts.len() {
            let artifact = state.artifacts[index];
            if artifacts && artifact.carried_by.is_none()
                && artifact.region == Region::Surface
                && let Some(to) = destinations[artifact.sq as usize]
            {
                if TRACE {
                    trace.push(TraceHit {
                        card: artifact.card,
                        controller: artifact.controller,
                        hook_kind: HookKind::ArtifactStep {
                            from: artifact.sq,
                            to,
                        },
                    });
                }
                state.artifacts[index].sq = to;
                crate::ecs::relocate::relocate_cage_prisoners(
                    state, &artifact, Loc { sq: to, region: artifact.region }, &mut moves,
                );
            }
        }

        if auras {
            for index in 0..state.auras.len() {
                let aura = &state.auras[index];
                if aura.sq_mask & site_mask != 0
                    && let Some(shift) = crate::ecs::relocate::AuraShift::plan(
                        aura, terrain, |sq| aura_destinations[usize::from(sq)],
                    )
                {
                    shift.commit::<TRACE>(state, index, trace);
                }
            }
        }

        AfterFire::pushed::<TRACE, R>(moves, walls, Some(zone), state, registry, trace);
    }
}

fn finish_batch<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    moves: &ForcedMoves,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    crate::catalog::vaults::stopped_together::<TRACE>(state, moves, trace);
    if state.declared_draw.is_none() && state.vault_order.is_none() {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct AfterFire {
    pub(super) moves: ForcedMoves,
    grouped: u32,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "CrossingDamage::is_empty"))]
    crossings: CrossingDamage,
    next: usize,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    relocation: Option<RelocationHooks>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
    batched_arrivals: bool,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "zero"))]
    next_stop: usize,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    tail: Option<AfterFireTail>,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    move_attack: Option<crate::engine::MoveAttack>,
}

#[cfg(feature = "ecs-replay")]
fn zero(index: &usize) -> bool { *index == 0 }

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AfterFireTail {
    Push(FinalZone),
    Wave(crate::catalog::wave_of_eviction::Wave),
    Avalanche(crate::catalog::avalanche::Sweep),
    Flight(crate::traps::flight::Flight),
    CallOfTheSea { actor: PlayerId, square: u8, zone: FinalZone },
    Depth { spell: Option<FinalZone> },
    Raise { actor: PlayerId, sq: u8, source: Raise },
    DrawAfterPull(crate::effects::EffectCtx),
    Cohort,
}

impl AfterFire {
    /// All selected pieces have moved. Use the walls from before the push, and
    /// finish the whole group before returning to the spell or site.
    pub(crate) fn pushed<const TRACE: bool, R: ScriptRegistry>(
        moves: ForcedMoves,
        walls: CrossingWalls,
        spell: Option<FinalZone>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let crossings = walls.batch(&moves);
        let tail = spell.map(AfterFireTail::Push);
        if crossings.is_empty() {
            Self::batch::<TRACE, R>(moves, tail, state, registry, trace);
        } else {
            Self::crossed::<TRACE, R>(moves, tail, crossings, false, state, registry, trace);
        }
    }

    pub(crate) fn entry_depth(state: &mut GameState, moves: ForcedMoves) {
        for (index, &(unit, to)) in moves.iter().enumerate() {
            if let Some(choice) = super::subsurface::eel_drag(state, unit, to) {
                let mut pending = Self::step_callback();
                pending.next = index + 1;
                pending.moves = moves;
                choice.ask(state, pending);
                return;
            }
        }
    }

    pub(crate) fn step_callback() -> Self {
        Self {
            moves: ForcedMoves::new(),
            grouped: 0,
            crossings: CrossingDamage::default(),
            next: 0,
            relocation: None,
            batched_arrivals: false,
            next_stop: 0,
            tail: Some(AfterFireTail::Depth { spell: None }),
            move_attack: None,
        }
    }

    pub(crate) fn hold_move_attack(&mut self, movement: crate::engine::MoveAttack) {
        self.move_attack = Some(movement);
    }

    pub(crate) fn finish_spell(&self, state: &mut GameState) {
        match self.tail {
            Some(AfterFireTail::Raise { source: Raise::Spell { physical: Some((card, owner)), .. }, .. }) => {
                state.put_in_cemetery(owner, card);
            }
            Some(AfterFireTail::Push(zone) | AfterFireTail::Depth { spell: Some(zone) }
                | AfterFireTail::CallOfTheSea { zone, .. }) => zone.transfer(state),
            Some(AfterFireTail::Wave(wave)) => wave.finish_canceled(state),
            _ => {}
        }
    }

    pub(crate) fn resume_with_depth_moves<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        added: ForcedMoves,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if !added.is_empty() {
            self.moves.insert_from_slice(self.next, &added);
            // An arrival interrupt already owns a settlement and its caller.
            if state.death_flow.is_some() {
                self.resume::<TRACE, R>(state, registry, trace);
            } else {
                self.settle_depth::<TRACE, R>(state, registry, trace);
            }
        } else {
            self.resume::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn settle_depth<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if !crate::resolution::death::wait_for_arrival(state) {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
        } else {
            self.resume::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn start<const TRACE: bool, R: ScriptRegistry>(
        moves: ForcedMoves,
        tail: Option<AfterFireTail>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let grouped = crate::resolution::arrival_order::grouped_moves(state, &moves);
        check_state_based_with::<TRACE, R>(state, registry, trace);
        let pending = Self {
            grouped,
            moves, crossings: CrossingDamage::default(), next: 0, next_stop: 0,
            relocation: None, batched_arrivals: false, tail, move_attack: None,
        };
        if state.death_flow.is_some() {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(pending)));
        } else {
            pending.resume::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn crossed<const TRACE: bool, R: ScriptRegistry>(
        moves: ForcedMoves,
        tail: Option<AfterFireTail>,
        crossings: CrossingDamage,
        own_step: bool,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if TRACE {
            for &(unit, to) in &moves {
                trace_step(trace, unit, to, own_step);
            }
        }
        if crossings.is_empty() {
            Self::start::<TRACE, R>(moves, tail, state, registry, trace);
        } else {
            Self {
                grouped: crate::resolution::arrival_order::grouped_moves(state, &moves),
                moves, crossings, next: 0, next_stop: 0,
                relocation: None, batched_arrivals: false, tail, move_attack: None,
            }.resume::<TRACE, R>(state, registry, trace);
        }
    }

    pub(crate) fn batch<const TRACE: bool, R: ScriptRegistry>(
        moves: ForcedMoves,
        tail: Option<AfterFireTail>,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        Self {
            grouped: crate::resolution::arrival_order::grouped_moves(state, &moves),
            moves, crossings: CrossingDamage::default(), next: 0, next_stop: 0,
            relocation: None, batched_arrivals: true, tail, move_attack: None,
        }.resume::<TRACE, R>(state, registry, trace);
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        if self.crossings.advance::<TRACE, R>(state, registry, trace) {
            crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
            return;
        }
        while state.phase != Phase::Over {
            if let Some(hooks) = self.relocation.as_mut() {
                if hooks.advance::<TRACE, R>(state, registry, trace) {
                    crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
                    return;
                }
                self.relocation = None;
                if !crate::resolution::death::wait_for_arrival(state) && !self.batched_arrivals {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
                if state.death_flow.is_some() {
                    crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
                    return;
                }
            }
            let Some(&(unit, to)) = self.moves.get(self.next) else { break };
            self.next += 1;
            if TRACE && self.batched_arrivals {
                let own_step = matches!(self.tail, Some(AfterFireTail::CallOfTheSea { .. }));
                trace_step(trace, unit, to, own_step);
            }
            if state.unit_index(unit.id).is_none_or(|slot| {
                let unit = &state.units[slot];
                (unit.sq, unit.region) != (to.sq, to.region)
            }) {
                continue;
            }
            if matches!(self.tail, Some(AfterFireTail::Depth { .. } | AfterFireTail::Raise { .. })) {
                // Depth changes enter a location within the same site.
                if let Some(choice) = crate::movement::subsurface::eel_drag(state, unit, to)
                    .or_else(|| super::subsurface::unburrow_desert(state, unit.id, super::at(&unit), to))
                {
                    choice.ask(state, self);
                    return;
                }
                continue;
            }
            let final_step = match self.tail {
                Some(AfterFireTail::Flight(flight)) => !flight.will_continue(state),
                _ => true,
            };
            self.relocation = RelocationHooks::for_relocation(state, unit, to, final_step, self.grouped);
        }
        // Settle the whole group before offering a hunt. A moved artifact
        // may cease to be a minion when it leaves its animation source.
        if self.batched_arrivals && super::pursuit::ordering_arrivals(state) {
            check_state_based_with::<TRACE, R>(state, registry, trace);
            if state.death_flow.is_some() {
                crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
                return;
            }
        }
        if state.phase == Phase::Over {
            self.finish_spell(state);
            return;
        }
        if super::pursuit::ordering_arrivals(state) {
            super::pursuit::interrupt_effect(state, super::pursuit::Interrupted::Spell(Box::new(self)));
            return;
        }
        match self.tail {
            Some(AfterFireTail::Wave(wave)) => {
                if self.batched_arrivals {
                    wave.settle_batch::<TRACE, R>(state, self.moves, registry, trace);
                } else {
                    wave.after_push::<TRACE, R>(state, &self.moves, registry, trace);
                }
            }
            Some(AfterFireTail::Avalanche(sweep)) => {
                sweep.after_push::<TRACE, R>(state, &self.moves, registry, trace);
            }
            Some(AfterFireTail::Flight(flight)) if flight.will_continue(state) => {
                flight.advance::<TRACE, R>(state, registry, trace);
            }
            Some(AfterFireTail::CallOfTheSea { actor, square, zone }) => {
                if self.batched_arrivals {
                    self.batched_arrivals = false;
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                    if state.death_flow.is_some() {
                        crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MovementSpellAfterFire(Box::new(self)));
                        return;
                    }
                }
                let moved = super::subsurface::submerge_after_call::<TRACE>(state, actor, square, trace);
                Self::start::<TRACE, R>(moved, Some(AfterFireTail::Depth { spell: Some(zone) }), state, registry, trace);
            }
            Some(AfterFireTail::Depth { .. } | AfterFireTail::Raise { .. }
                | AfterFireTail::Cohort | AfterFireTail::DrawAfterPull(_)) => {
                while let Some(&(unit, to)) = self.moves.get(self.next_stop) {
                    self.next_stop += 1;
                    if let Some(choice) = crate::movement::subsurface::adtonitum_stop(state, unit, to) {
                        choice.ask(state, self);
                        return;
                    }
                }
                if let Some(AfterFireTail::DrawAfterPull(ctx)) = self.tail {
                    finish_batch::<TRACE, R>(state, &self.moves, registry, trace);
                    crate::catalog::zone_choices::draw_after_pull::<TRACE, R>(state, ctx, registry, trace);
                } else if matches!(self.tail, Some(AfterFireTail::Cohort)) {
                    finish_batch::<TRACE, R>(state, &self.moves, registry, trace);
                } else {
                    crate::catalog::vaults::stopped_together::<TRACE>(state, &self.moves, trace);
                    let mut tokens = crate::summon::EntryBatch::default();
                    if let Some(AfterFireTail::Raise { actor, sq, source }) = self.tail {
                        match source {
                            Raise::Spell { token, count, .. } => {
                                crate::catalog::targeted_magic::summon_tokens_at(
                                    state, &mut tokens, token, actor, sq, Region::Surface, count,
                                );
                                check_state_based_with::<TRACE, R>(state, registry, trace);
                            }
                            Raise::Engine { .. } => crate::catalog::permanent_actions::continue_engine(state, actor, sq),
                            Raise::Site => {}
                        }
                    }
                    self.finish_spell(state);
                    tokens.resume::<TRACE, R>(state, registry, trace);
                    if let Some(movement) = self.move_attack.take() {
                        movement.resume::<TRACE, R>(state, registry, trace);
                    }
                }
            }
            None | Some(AfterFireTail::Flight(_) | AfterFireTail::Push(_)) => {
                finish_batch::<TRACE, R>(state, &self.moves, registry, trace);
                if let Some(AfterFireTail::Push(zone)) = self.tail {
                    zone.after_movement(state);
                }
            }
        }
    }
}

/// Enumerate geometry directly for every zone and for copied spells.
pub(crate) fn offer(
    state: &GameState,
    player: PlayerId,
    spec: TargetSpec,
    terrain: crate::grid::TerrainMasks,
    mut push: impl FnMut(MovementTarget),
) {
    match spec {
        TargetSpec::WaterLine => crate::catalog::wave_of_eviction::offer(state, player, terrain.water, push),
        TargetSpec::CardinalDirection => {
            for direction in CardinalDirection::ALL {
                push(MovementTarget::Direction(direction));
            }
        }
        TargetSpec::SquareRotation => {
            for anchor in 0..NUM_SQUARES as u8 {
                if valid_aura_anchor(anchor, terrain.wrap) {
                    for clockwise in [true, false] {
                        push(MovementTarget::Rotation { anchor, clockwise });
                    }
                }
            }
        }
        _ => unreachable!("movement target required"),
    }
}

#[cfg(test)]
#[test]
#[ignore = "release measurement, run with --ignored --nocapture"]
fn continuation_profile() {
    use crate::{cards::card_by_name, engine::{DeckSpec, create_game_with_first}};
    use std::{hint::black_box, mem::size_of, time::Instant};
    let deck = || DeckSpec {
        avatar: card_by_name("Sorcerer").unwrap(),
        atlas: vec![], spellbook: vec![], collection: vec![],
    };
    let state = create_game_with_first([deck(), deck()], 42, 0);
    let unit = state.units[0];
    for count in [0, 1, 3, 4, 16, 40] {
        let mut pending = AfterFire::step_callback();
        pending.moves.resize(count, (unit, Loc { sq: 3, region: Region::Surface }));
        let mut samples = Vec::new();
        for _ in 0..101 {
            let start = Instant::now();
            for _ in 0..100 {
                black_box(black_box(&pending).clone());
            }
            samples.push(start.elapsed().as_nanos() / 100);
        }
        samples.sort_unstable();
        let bytes = count * size_of::<(crate::state::Unit, Loc)>();
        eprintln!("moves={count} live_bytes={bytes} spilled={} ns/clone p50={} p95={}",
            pending.moves.spilled(), samples[50], samples[95]);
    }
}
