//! Magic spells: damage grids, chosen allocations and resolution prompts.

use crate::engine::HandChoice;
use crate::generated_rule_permissions::allocation::{Aim, Amount, Origin, Plan, Tribe};

fn plan(ctx: EffectCtx) -> &'static Plan {
    ctx.source_card.allocation().expect("registered allocation")
}

fn tribe_mask(tribe: Tribe) -> u32 {
    match tribe {
        Tribe::Monster => MONSTER_MINION_TYPE,
        Tribe::Undead => UNDEAD_MINION_TYPE,
    }
}
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit, consume_ward};
use crate::engine::{Action, PromptReply, DeckChoice, WardBearer, check_state_based_with, CemeteryCard};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::generated_cards::{MONSTER_MINION_TYPE, UNDEAD_MINION_TYPE};
use crate::grid::{
    CardinalDirection, GRID_H, GRID_W, Loc, NUM_SQUARES, Region, bit, nearby_mask, sq_of, xy_of,
};
use crate::state::{GameState, Phase, PlayerId, Unit};

/// Resolution state for Magic spells.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct DamageAllocation {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Paid physical card held until its prompts finish.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    physical: Option<(CardId, PlayerId)>,
    /// Units or damage contributions chosen so far by the open prompt.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    picks: Vec<(u16, i16)>,
}

impl DamageAllocation {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        physical: None,
        picks: Vec::new(),
    };
}

impl DamageAllocation {
    #[cfg(feature = "ecs-replay")]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.physical.is_none() && self.picks.is_empty()
    }
}

/// A decision held by a resolving spell.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Prompt {
    ctx: EffectCtx,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
enum Step {
    /// Orient a damage grid. Burning Hands keeps its first direction.
    Direction { first: Option<CardinalDirection> },
    /// Day of Judgment: place the centre of the cross.
    CrossCentre,
    /// Day of Judgment: orient the cross around its centre.
    CrossArm { centre: u8 },
    /// Abyssal Assault: choose the allied Monster.
    Monster,
    /// Abyssal Assault: assign the next point of damage, or stop.
    AssaultPoint { monster: u16, left: u8 },
    /// Carrionette: choose a dead Undead from either cemetery.
    DeadUndead,
    /// Carrionette: choose the nearby location for the chosen Undead.
    UndeadDestination { owner: PlayerId, index: u16 },
    /// Recall: choose the next allied minion, or stop.
    RecallAlly,
    /// Which physical portion of an oversized ally lands on the caster.
    RecallPosition { unit: u16 },
    /// Spin Attack affects enemies at just one of the ally's locations.
    SpinLocation { unit: u16 },
    /// Star-seeds of Uhr: choose up to thirteen voids.
    Voids,
    /// Slide: choose the cardinal direction.
    SlideDirection { unit: u16 },
    SlideOrigin { unit: u16, direction: CardinalDirection },
    /// Polar Shift: shift the realm north or south.
    PolarShift,
    /// Snowball: choose the projectile's direction.
    Snowball,
    /// When the Peaks Fell: choose the next allied site, or stop.
    Peaks,
    /// Each accepted Ward increases a single pending damage amount.
    BoostSiteDamage { site: u8, damage: i16 },
    /// Chorus of Condemnation: the chosen player discards a card.
    Discard { player: PlayerId },
    /// Return to Nature: choose the next card from one cemetery, or stop.
    NatureCard,
}

impl AccessPayload for Prompt {
    fn source(self, _: &GameState) -> Option<CardId> {
        Some(self.ctx.source_card)
    }

    fn player(self) -> PlayerId {
        match self.step {
            Step::Discard { player } => player,
            _ => self.ctx.controller,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        let ctx = self.ctx;
        match self.step {
            Step::Direction { first } => {
                for &direction in directions(ctx.source_card) {
                    if Some(direction) != first {
                        offer(Action::ChooseDirection { direction });
                    }
                }
            }
            Step::CrossCentre => {
                for sq in 0..NUM_SQUARES as u8 {
                    if CardinalDirection::ALL.into_iter().any(|arm| cross_cells(ctx, sq, arm).is_some()) {
                        offer(Action::ChooseSquare { sq: Some(sq) });
                    }
                }
            }
            Step::CrossArm { centre } => {
                for direction in CardinalDirection::ALL {
                    if cross_cells(ctx, centre, direction).is_some() {
                        offer(Action::ChooseDirection { direction });
                    }
                }
            }
            Step::Monster => {
                for unit in state.units.iter().filter(|unit| is_allied_monster(state, unit, player, ctx)) {
                    offer(Action::ChooseUnit { unit_id: unit.id });
                }
            }
            Step::AssaultPoint { monster, .. } => {
                if let Some(index) = state.unit_index(monster) {
                    // "A square near it" includes every part of an oversized Monster.
                    // Union before enumerating victims so each unit is offered once.
                    let wrap = state.edges_connected();
                    let area = geometry::squares(geometry::occupied_squares(&state.units[index]))
                        .fold(0, |mask, sq| mask | nearby_mask(sq, wrap));
                    for id in units_in_squares(state, area) {
                        offer(Action::ChooseTarget { target_id: Some(id) });
                    }
                }
                offer(Action::ChooseTarget { target_id: None });
            }
            Step::DeadUndead => {
                for source in dead_undead(state, ctx) {
                    offer(Action::ChooseCemeteryCard { card: Some(source) });
                }
            }
            Step::UndeadDestination { owner, index } => {
                for dest in undead_destinations(state, ctx, owner, usize::from(index)) {
                    offer(Action::ChooseStep { dest: Some(dest) });
                }
            }
            Step::RecallAlly => {
                let chosen = &state.damage_allocation.picks;
                for unit in &state.units {
                    if recall_candidate(state, ctx, unit) && !chosen.iter().any(|&(id, _)| id == unit.id) {
                        offer(Action::ChooseTarget { target_id: Some(unit.id) });
                    }
                }
                offer(Action::ChooseTarget { target_id: None });
            }
            Step::RecallPosition { unit } => {
                if let Some(ally) = state.live_unit(unit) {
                    for position in recall_positions(state, ctx, &ally) {
                        offer(recall_action(position, ctx, unit));
                    }
                }
            }
            Step::SpinLocation { unit } => {
                if let Some(ally) = state.live_unit(unit) {
                    for at in geometry::locations(state, &ally) {
                        offer(Action::ChooseEntityAt { entity_id: unit, at });
                    }
                }
            }
            Step::Voids => {
                let chosen = state.damage_allocation.picks.iter().fold(0, |mask, &(sq, _)| mask | bit(sq as u8));
                if matches!(*plan(ctx), Plan::FillVoids { limit } if state.damage_allocation.picks.len() < limit as usize) {
                    for sq in geometry::squares(empty_voids(state) & !chosen) {
                        offer(Action::ChooseSquare { sq: Some(sq) });
                    }
                }
                offer(Action::ChooseSquare { sq: None });
            }
            Step::SlideDirection { .. } => {
                // A blocked direction still completes the spell and draws.
                for direction in CardinalDirection::ALL {
                    offer(Action::ChooseDirection { direction });
                }
            }
            Step::SlideOrigin { unit, direction } => {
                if let Some(mover) = state.live_unit(unit) {
                    for from in geometry::locations(state, &mover) {
                        let sq = direction.adjacent(from.sq, state.edges_connected()).unwrap_or(from.sq);
                        let to = Loc { sq, region: from.region };
                        let dest = if crate::movement::step_origins(state, &mover, to, true).any(|at| at == from) {
                            to
                        } else {
                            from
                        };
                        offer(Action::ChooseStepOrigin { unit_id: unit, from, dest });
                    }
                }
            }
            Step::PolarShift => {
                for direction in [CardinalDirection::North, CardinalDirection::South] {
                    offer(Action::ChooseDirection { direction });
                }
            }
            Step::Snowball => {
                for direction in CardinalDirection::ALL {
                    if snowball_path(state, ctx, direction).len() > 1 {
                        offer(Action::ChooseDirection { direction });
                    }
                }
            }
            Step::Peaks => {
                let chosen = &state.damage_allocation.picks;
                for site in state.sites.iter().flatten() {
                    if site.controller == player && !chosen.iter().any(|&(sq, _)| sq == u16::from(site.sq)) {
                        offer(Action::ChooseSquare { sq: Some(site.sq) });
                    }
                }
                offer(Action::ChooseSquare { sq: None });
            }
            Step::BoostSiteDamage { site, damage } => {
                for bearer in allied_wards(state, player) {
                    offer(Action::BoostSiteDamage { site, damage, ward: Some(bearer) });
                }
                offer(Action::BoostSiteDamage { site, damage, ward: None });
            }
            Step::Discard { player } => {
                for hand_idx in 0..state.players[usize::from(player)].hand.len() {
                    offer(Action::discard(hand_idx));
                }
            }
            Step::NatureCard => {
                let picks = &state.damage_allocation.picks;
                if can_return_more(ctx, picks.len()) {
                    for (source, _) in crate::cemetery::accessible_cards(state, player) {
                        let owner = i16::from(source.owner);
                        if picks.first().is_none_or(|&(_, chosen)| chosen == owner)
                            && !picks.contains(&(source.index as u16, owner))
                        {
                            offer(Action::ChooseCemeteryCard { card: Some(source) });
                        }
                    }
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
        }
    }
}

/// Minions other than spellcasters that may cast these spells.
pub(crate) fn permits_special_caster(state: &GameState, caster: &Unit, spell: CardId) -> bool {
    !caster.is_avatar && spell.directional_area().is_some_and(|area| {
        area.caster_types != 0 && state.effective_minion_types(caster) & area.caster_types != 0
    })
}

/// Shared cast preamble: trace, replay diagnostic, held physical card and kill credit.
pub(crate) fn begin<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    owner: PlayerId,
    copied: bool,
    trace: &mut Vec<TraceHit>,
) {
    let card = ctx.source_card;
    ctx.begin_cast::<TRACE>(state, trace);
    state.damage_allocation.physical = (!copied).then_some((card, owner));
    state.damage_allocation.picks.clear();
    state.kill_credit.record(crate::ecs::credit::Cause::Magic, ctx.source_unit, None);
}

/// Shared cast tail: open the first choice, or settle at once.
fn settle<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    step: Option<Step>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !step.is_some_and(|step| open(state, ctx, step)) {
        finish::<TRACE, R>(state, registry, trace);
    }
    true
}

/// Enter the shared decision system once. The immutable plan supplies
/// both the declaration domain and the parameters used after each window.
pub(crate) fn resolve<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, owner: PlayerId, copied: bool,
    registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(&rule) = ctx.source_card.allocation() else { return false };
    begin::<TRACE>(state, ctx, owner, copied, trace);
    let next = match rule {
        Plan::Directional => Some(Step::Direction { first: None }),
        Plan::Grid { aim: Aim::PlaceAndRotate, .. } => Some(Step::CrossCentre),
        Plan::Grid { .. } => {
            let hits = ctx.target_sq.map_or_else(Vec::new, |sq| {
                apply_grid(state, ctx, sq, CardinalDirection::North)
            });
            allocate::<TRACE, R>(state, ctx, hits, Vec::new(), registry, trace);
            return true;
        }
        Plan::DividePower { .. } => Some(Step::Monster),
        Plan::SummonNearby { .. } => Some(Step::DeadUndead),
        Plan::TeleportAllies { .. } => Some(Step::RecallAlly),
        Plan::FillVoids { .. } => Some(Step::Voids),
        Plan::SlideToLimit { .. } => ctx.target_unit.map(|unit| Step::SlideDirection { unit }),
        Plan::WrapColumns { .. } => Some(Step::PolarShift),
        Plan::Carry { from: Origin::Projectile, .. } => Some(Step::Snowball),
        Plan::Carry { from: Origin::AlliedSites, .. } => Some(Step::Peaks),
        Plan::BreakWards { initial, .. } => {
            if let Some(site) = ctx.target_sq {
                boost_site_damage::<TRACE, R>(state, ctx, site, initial, true, registry, trace);
                return true;
            }
            None
        }
        Plan::EachDiscards { caster_first } => {
            let first = if caster_first { ctx.controller } else { 1 - ctx.controller };
            state.damage_allocation.picks.extend([(u16::from(1-first), 0), (u16::from(first), 0)]);
            next_discard(state)
        }
        Plan::BottomFromOneCemetery { .. } => {
            if state.players.iter().all(|seat| seat.cemetery.is_empty()) {
                return_cards_to_nature::<TRACE>(state, ctx, trace);
                None
            } else { Some(Step::NatureCard) }
        }
    };
    settle::<TRACE, R>(state, ctx, next, registry, trace)
}

/// Open a choice, or report that nothing remains to choose.
fn open(state: &mut GameState, ctx: EffectCtx, step: Step) -> bool {
    let prompt = Prompt { ctx, step };
    let mut any = false;
    prompt.actions(state, prompt.player(), |_| any = true);
    if any {
        state.damage_allocation.prompt = Some(AccessPrompt::new(state, prompt));
    }
    any
}

/// Move the paid card to its owner's cemetery and settle.
fn finish<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some((card, owner)) = state.damage_allocation.physical.take() {
        state.put_resolved_card(owner, card);
    }
    state.damage_allocation.picks.clear();
    if state.phase != Phase::Over {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.damage_allocation.prompt = None;
    if let Some((card, owner)) = state.damage_allocation.physical.take() {
        state.put_resolved_card(owner, card);
    }
    state.damage_allocation.picks.clear();
}

/// Apply a reply to the open prompt.
pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let Prompt { ctx, step } = state.damage_allocation.prompt.as_ref().ok_or("no effect choice pending")?.payload();
    let mut legal = false;
    Prompt { ctx, step }.actions(state, player, |candidate| legal |= candidate == action);
    if !legal { return Err("illegal effect choice"); }
    AccessPrompt::complete(&mut state.damage_allocation.prompt, player, action, "illegal effect choice")?;
    // A forced movement finishes the spell itself once its units have stopped.
    let mut moving = false;
    let next = match (step, action) {
        (Step::Direction { first }, Action::ChooseDirection { direction }) => {
            if first.is_none() && ctx.source_card.directional_area().is_some_and(|area| area.twice) {
                Some(Step::Direction { first: Some(direction) })
            } else {
                let (hits, disable) = resolve_directional(state, ctx, first, direction);
                allocate::<TRACE, R>(state, ctx, hits, disable, registry, trace);
                return Ok(());
            }
        }
        (Step::CrossCentre, Action::ChooseSquare { sq: Some(centre) }) => Some(Step::CrossArm { centre }),
        (Step::CrossArm { centre }, Action::ChooseDirection { direction }) => {
            let hits = apply_grid(state, ctx, centre, direction);
            allocate::<TRACE, R>(state, ctx, hits, Vec::new(), registry, trace);
            return Ok(());
        }
        (Step::Monster, Action::ChooseUnit { unit_id }) => {
            let power = state.live_unit(unit_id).map_or(0, |monster| state.unit_power(&monster));
            u8::try_from(power).ok().filter(|&left| left > 0).map(|left| Step::AssaultPoint { monster: unit_id, left })
        }
        (Step::AssaultPoint { monster, left }, Action::ChooseTarget { target_id }) => {
            if let Some(id) = target_id {
                let &Plan::DividePower { per_point, .. } = plan(ctx) else { return Err("invalid point source") };
                state.damage_allocation.picks.push((id, per_point));
            }
            if target_id.is_some() && left > 1 {
                Some(Step::AssaultPoint { monster, left: left - 1 })
            } else {
                let hits = std::mem::take(&mut state.damage_allocation.picks);
                // The chosen Monster deals each point, including for unit damage modifiers.
                let index = state.unit_index(monster).ok_or("missing damage source")?;
                let source = EffectCtx { source_card: state.units[index].card, source_unit: Some(monster), ..ctx };
                allocate::<TRACE, R>(state, source, hits, Vec::new(), registry, trace);
                return Ok(());
            }
        }
        (Step::DeadUndead, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) }) => {
            Some(Step::UndeadDestination { owner, index: index as u16 })
        }
        (Step::UndeadDestination { owner, index }, Action::ChooseStep { dest: Some(dest) }) => {
            let entry = crate::cemetery::entry(state, owner, usize::from(index), ctx.controller, dest);
            hold_physical_for_entry(state);
            crate::summon::EffectEntries::new(crate::summon::EntrySource::Effect(ctx), [entry])
                .resume::<TRACE, R>(state, registry, trace);
            None
        }
        (Step::SpinLocation { unit }, Action::ChooseEntityAt { at, .. }) => {
            spin_at::<TRACE, R>(state, ctx, unit, at, registry, trace);
            return Ok(());
        }
        (Step::RecallAlly, Action::ChooseTarget { target_id: Some(id) }) => {
            let ally = state.live_unit(id).expect("offered ally");
            if ally.footprint.is_some() && recall_positions(state, ctx, &ally).len() > 1 {
                Some(Step::RecallPosition { unit: id })
            } else {
                state.damage_allocation.picks.push((id, 0));
                Some(Step::RecallAlly)
            }
        }
        (Step::RecallPosition { unit }, placement) => {
            let ally = state.live_unit(unit).expect("offered ally");
            let index = recall_positions(state, ctx, &ally).iter()
                .position(|p| recall_action(*p, ctx, unit) == placement).expect("offered placement");
            state.damage_allocation.picks.push((unit, index as i16));
            Some(Step::RecallAlly)
        }
        (Step::RecallAlly, Action::ChooseTarget { target_id: None }) => {
            recall_allies::<TRACE, R>(state, ctx, registry, trace);
            moving = true;
            None
        }
        (Step::Voids, Action::ChooseSquare { sq: Some(sq) }) => {
            state.damage_allocation.picks.push((u16::from(sq), 0));
            Some(Step::Voids)
        }
        (Step::Voids, Action::ChooseSquare { sq: None }) => {
            for (sq, _) in std::mem::take(&mut state.damage_allocation.picks) {
                crate::sites::play::create_rubble(state, ctx.controller, sq as u8);
            }
            state.refresh_ongoing_effects();
            None
        }
        (Step::SlideDirection { unit }, Action::ChooseDirection { direction })
            if state.live_unit(unit).is_some_and(|u| geometry::expands(&u) && geometry::locations(state, &u).count() > 1) =>
        {
            Some(Step::SlideOrigin { unit, direction })
        }
        (Step::SlideDirection { unit }, Action::ChooseDirection { direction }) => {
            slide_unit::<TRACE, R>(state, ctx, unit, direction, registry, trace);
            moving = true;
            None
        }
        (Step::SlideOrigin { unit, direction }, Action::ChooseStepOrigin { from, .. }) => {
            let slot = state.unit_index(unit).expect("sliding unit");
            geometry::anchor_on(&mut state.units[slot], from);
            slide_unit::<TRACE, R>(state, ctx, unit, direction, registry, trace);
            moving = true;
            None
        }
        (Step::PolarShift, Action::ChooseDirection { direction }) => {
            shift_realm::<TRACE>(state, ctx.controller, direction, trace);
            if state.phase != Phase::Over {
                crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, plan(ctx).draw(), trace);
            }
            None
        }
        (Step::Snowball, Action::ChooseDirection { direction }) => {
            roll_snowball::<TRACE, R>(state, ctx, direction, registry, trace);
            moving = true;
            None
        }
        (Step::Peaks, Action::ChooseSquare { sq: Some(sq) }) => {
            state.damage_allocation.picks.push((u16::from(sq), 0));
            Some(Step::Peaks)
        }
        (Step::Peaks, Action::ChooseSquare { sq: None }) => {
            peaks_fall::<TRACE, R>(state, ctx, registry, trace);
            moving = true;
            None
        }
        (Step::BoostSiteDamage { site, damage }, Action::BoostSiteDamage { ward, .. }) => {
            let Plan::BreakWards { per_ward, .. } = plan(ctx) else { return Err("invalid ward cost") };
            let spent = ward.is_some_and(|bearer| break_ward(state, ctx.controller, bearer));
            boost_site_damage::<TRACE, R>(state, ctx, site, damage.saturating_add(if spent { *per_ward } else { 0 }), spent, registry, trace);
            return Ok(());
        }
        (Step::Discard { player }, Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } }) => {
            crate::effects::discard_at(state, player, hand_idx);
            next_discard(state)
        }
        (Step::NatureCard, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) }) => {
            state.damage_allocation.picks.push((index as u16, i16::from(owner)));
            if can_return_more(ctx, state.damage_allocation.picks.len()) {
                Some(Step::NatureCard)
            } else {
                return_cards_to_nature::<TRACE>(state, ctx, trace);
                None
            }
        }
        (Step::NatureCard, Action::ChooseCemeteryCard { card: None }) => {
            return_cards_to_nature::<TRACE>(state, ctx, trace);
            None
        }
        _ => return Err("illegal effect choice"),
    };
    if !moving && !next.is_some_and(|step| open(state, ctx, step)) {
        finish::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

/// Carrionette's entry owns settlement; the spell card is already resolved.
fn hold_physical_for_entry(state: &mut GameState) {
    if let Some((card, owner)) = state.damage_allocation.physical.take() {
        state.put_resolved_card(owner, card);
    }
}

// ---------------------------------------------------------------------------
// Damage grids
// ---------------------------------------------------------------------------

/// Which units at a grid square the effect reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// The default: units in the same region as the origin.
    SameRegion,
    /// Units on the surface of a site.
    Atop,
    /// Units above or below a site, in any region but the void.
    AboveOrBelow,
    /// Units in any region of the square.
    Squares,
}

/// `(lateral, forward, damage)` relative to the origin, facing the chosen direction.
type Cells = [(i8, i8, i16)];

enum Shape {
    Grid(&'static Cells),
    Edge(&'static [i16]),
}

pub(crate) struct Area {
    shape: Shape,
    caster_types: u32,
    twice: bool,
    other_at_sites: bool,
    disable: bool,
}

impl Area {
    pub(crate) const fn grid(cells: &'static Cells) -> Self {
        Self { shape: Shape::Grid(cells), caster_types: 0, twice: false, other_at_sites: false, disable: false }
    }

    pub(crate) const fn edge(columns: &'static [i16]) -> Self {
        Self { shape: Shape::Edge(columns), ..Self::grid(&[]) }
    }

    pub(crate) const fn casters(self, caster_types: u32) -> Self { Self { caster_types, ..self } }
    pub(crate) const fn twice(self) -> Self { Self { twice: true, ..self } }
    pub(crate) const fn other_at_sites(self) -> Self { Self { other_at_sites: true, ..self } }
    pub(crate) const fn disable(self) -> Self { Self { disable: true, ..self } }
}

fn directions(card: CardId) -> &'static [CardinalDirection] {
    match card.directional_area().map(|a| &a.shape) {
        Some(Shape::Edge(_)) => &[CardinalDirection::East, CardinalDirection::West],
        _ => &CardinalDirection::ALL,
    }
}

/// Rotate `(lateral, forward)` so that forward points in `direction`.
fn oriented(direction: CardinalDirection, lateral: i8, forward: i8) -> (isize, isize) {
    let (lat, fwd) = (isize::from(lateral), isize::from(forward));
    match direction {
        CardinalDirection::North => (lat, fwd),
        CardinalDirection::South => (-lat, -fwd),
        CardinalDirection::East => (fwd, -lat),
        CardinalDirection::West => (-fwd, lat),
    }
}

fn offset(sq: u8, (dx, dy): (isize, isize)) -> Option<u8> {
    let (x, y) = xy_of(sq);
    let x = x.checked_add_signed(dx)?;
    let y = y.checked_add_signed(dy)?;
    (x < GRID_W && y < GRID_H).then(|| sq_of(x, y))
}

/// Grid squares in the realm. Cells outside the realm are dropped.
pub(crate) fn directed(origin: u8, direction: CardinalDirection, cells: &Cells) -> Vec<(u8, i16)> {
    cells
        .iter()
        .filter_map(|&(lat, fwd, damage)| offset(origin, oriented(direction, lat, fwd)).map(|sq| (sq, damage)))
        .collect()
}

pub(crate) fn centred(centre: u8, cells: &Cells) -> Vec<(u8, i16)> {
    directed(centre, CardinalDirection::North, cells)
}

/// The cross must lie entirely within the realm.
fn cross_cells(ctx: EffectCtx, centre: u8, direction: CardinalDirection) -> Option<Vec<(u8, i16)>> {
    let Plan::Grid { cells, .. } = plan(ctx) else { return None };
    let placed = directed(centre, direction, cells);
    (placed.len() == cells.len()).then_some(placed)
}

pub(crate) fn has_site(state: &GameState, sq: u8) -> bool {
    state.sites[usize::from(sq)].is_some()
}

/// One hit per unit location in each grid square, keeping individual contributions.
pub(crate) fn grid_hits(
    state: &GameState,
    ctx: EffectCtx,
    cells: &[(u8, i16)],
    reach: Reach,
    eligible: impl Fn(&Unit) -> bool,
) -> Vec<(u16, i16)> {
    let origin_regions = geometry::regions_at(state, Loc { sq: ctx.sq, region: ctx.region });
    let mut hits = Vec::new();
    for unit in state.units.iter().filter(|unit| eligible(unit)) {
        for at in geometry::locations(state, unit) {
            let reached = match reach {
                Reach::SameRegion => geometry::regions_at(state, at) & origin_regions != 0,
                Reach::Atop => at.region == Region::Surface && has_site(state, at.sq),
                Reach::AboveOrBelow => at.region != Region::Void && has_site(state, at.sq),
                Reach::Squares => true,
            };
            if !reached {
                continue;
            }
            for &(sq, damage) in cells {
                if sq == at.sq && damage > 0 {
                    hits.push((unit.id, damage));
                }
            }
        }
    }
    hits
}

fn resolve_directional(
    state: &GameState, ctx: EffectCtx, first: Option<CardinalDirection>, direction: CardinalDirection,
) -> (Vec<(u16, i16)>, Vec<u16>) {
    let Some(area) = ctx.source_card.directional_area() else { return Default::default() };
    let (cells, reach) = match area.shape {
        Shape::Grid(grid) => {
            let mut cells = directed(ctx.sq, direction, grid);
            // Preserve packet order and multiplicity for overlapping portions.
            if let Some(first) = first {
                cells.extend(directed(ctx.sq, first, grid));
            }
            if area.other_at_sites {
                cells.retain(|&(sq, _)| has_site(state, sq));
            }
            (cells, Reach::SameRegion)
        }
        Shape::Edge(columns) => {
            let mut cells = Vec::with_capacity(columns.len() * GRID_H);
            for (step, &damage) in columns.iter().enumerate() {
                let x = if direction == CardinalDirection::East { step } else { GRID_W - 1 - step };
                cells.extend((0..GRID_H).map(|y| (sq_of(x, y), damage)));
            }
            (cells, Reach::Atop)
        }
    };
    let eligible = |unit: &Unit| !area.other_at_sites || Some(unit.id) != ctx.source_unit;
    let hits = grid_hits(state, ctx, &cells, reach, eligible);
    let affected: Vec<u16> = if area.disable {
        let squares: Vec<(u8, i16)> = cells.iter().map(|&(sq, _)| (sq, 1)).collect();
        let mut ids: Vec<u16> = grid_hits(state, ctx, &squares, reach, eligible).into_iter().map(|(id, _)| id).collect();
        ids.dedup();
        ids
    } else {
        Vec::new()
    };
    (hits, affected)
}

// Keep the spell in allocation custody until every replacement and prevention has resolved.
pub(crate) fn allocate<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    hits: Vec<(u16, i16)>,
    disable: Vec<u16>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let after = crate::damage::scripted::Return::Allocation { controller: ctx.controller, disable };
    crate::damage::scripted::start_effect::<TRACE, R>(state, ctx, hits, after, registry, trace);
}

pub(crate) fn after_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    controller: PlayerId,
    affected: Vec<u16>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    crate::effects::disable_until_next_turn(state, controller, &affected);
    finish::<TRACE, R>(state, registry, trace);
}

fn apply_grid(state: &mut GameState, ctx: EffectCtx, centre: u8, direction: CardinalDirection) -> Vec<(u16, i16)> {
    let &Plan::Grid { aim, cells, ward_centre, banish_evil, minions_only } = plan(ctx) else { return Vec::new() };
    let (cells, reach) = if aim == Aim::PlaceAndRotate {
        let Some(placed) = cross_cells(ctx, centre, direction) else { return Vec::new() };
        (placed, Reach::Squares)
    } else {
        (centred(centre, cells), Reach::SameRegion)
    };
    if ward_centre {
        let target = Loc { sq: centre, region: ctx.region };
        for index in 0..state.units.len() {
            let unit = state.units[index];
            if !unit.is_avatar && geometry::occupies(state, &unit, target) && !state.unit_protected_from_non_unit(&unit) {
                state.grant_ward_at(index);
            }
        }
    }
    if banish_evil {
        let squares = cells.iter().fold(0u32, |mask, &(sq, _)| mask | bit(sq));
        super::magic::banish_minions_where(state, |state, unit| {
            state.treats_as_evil(unit, ctx.controller)
                && geometry::occupied_squares(unit) & squares != 0
        });
    }
    grid_hits(state, EffectCtx { sq: centre, ..ctx }, &cells, reach, |unit| !minions_only || !unit.is_avatar)
}

// ---------------------------------------------------------------------------
// Chosen allocations and placements
// ---------------------------------------------------------------------------

fn is_allied_monster(state: &GameState, unit: &Unit, player: PlayerId, ctx: EffectCtx) -> bool {
    let &Plan::DividePower { allied, .. } = plan(ctx) else { return false };
    // A disabled minion can't deal damage (Codex, Disabled).
    unit.controller == player && !unit.is_avatar && !unit.is_disabled() && state.effective_minion_types(unit) & tribe_mask(allied) != 0
}

/// Units with a location in any of the given squares, in any region.
fn units_in_squares(state: &GameState, squares: u32) -> Vec<u16> {
    state
        .units
        .iter()
        .filter(|unit| geometry::locations(state, unit).any(|at| squares & bit(at.sq) != 0))
        .map(|unit| unit.id)
        .collect()
}

fn can_return_more(ctx: EffectCtx, count: usize) -> bool {
    matches!(*plan(ctx), Plan::BottomFromOneCemetery { limit, .. } if count < limit as usize)
}

fn dead_undead(state: &GameState, ctx: EffectCtx) -> impl Iterator<Item = CemeteryCard> + '_ {
    let mask = match *plan(ctx) {
        Plan::SummonNearby { dead } => tribe_mask(dead),
        _ => 0,
    };
    crate::cemetery::dead_minions(state, ctx.controller).filter_map(move |(source, card)| {
        (state.types_off_realm(source.owner, card) & mask != 0).then_some(source)
    })
}

fn undead_destinations(state: &GameState, ctx: EffectCtx, owner: PlayerId, index: usize) -> Vec<Loc> {
    let Some(&card) = state.players[usize::from(owner)].cemetery.get(index) else {
        return Vec::new();
    };
    if card.def().cast_type() != CardType::Minion || state.remaining_unit_slots() == 0 {
        return Vec::new();
    }
    let origin = Loc { sq: ctx.sq, region: ctx.region };
    let allowed = crate::casting::minion::nearby_effect_locations(state, ctx.controller, card, [origin]);
    crate::casting::minion::REGIONS
        .into_iter()
        .zip(allowed)
        .flat_map(|(region, squares)| geometry::squares(squares).map(move |sq| Loc { sq, region }))
        .collect()
}

/// The ally is already fixed at declaration. An oversized ally chooses
/// which of its locations the strikes are made at while the spell resolves.
pub(crate) fn spin<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, owner: PlayerId, copied: bool,
    registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    begin::<TRACE>(state, ctx, owner, copied, trace);
    let Some(ally) = ctx.target_unit.and_then(|id| state.live_unit(id)) else {
        return settle::<TRACE, R>(state, ctx, None, registry, trace);
    };
    if geometry::locations(state, &ally).nth(1).is_some() {
        return settle::<TRACE, R>(state, ctx, Some(Step::SpinLocation { unit: ally.id }), registry, trace);
    }
    let at = Loc { sq: ally.sq, region: ally.region };
    spin_at::<TRACE, R>(state, ctx, ally.id, at, registry, trace);
    true
}

fn spin_at<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: EffectCtx, id: u16, at: Loc, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let enemy = 1 - state.live_unit(id).expect("active striker").controller;
    let targets: Vec<_> = state.units.iter()
        .filter(|u| u.controller == enemy && geometry::occupies(state, u, at))
        .map(|u| u.id).collect();
    let strikes = crate::engine::strike_units_together(state, id, &targets);
    let paid = state.damage_allocation.physical.take();
    let spell = crate::unit_magic::FinalZone::resolved(
        ctx.source_card, paid.map_or(ctx.controller, |(_, owner)| owner), paid.is_none(),
    );
    crate::damage::scripted::start_group::<TRACE, R>(state, strikes, Some(spell), registry, trace);
}

fn recall_action(position: geometry::TeleportPosition, ctx: EffectCtx, unit_id: u16) -> Action {
    match position.rotation {
        None => Action::ChooseEntityAt { entity_id: unit_id, at: position.from },
        Some(rotation) => Action::TeleportFootprint {
            unit_id, from: position.from, dest: Loc { sq: ctx.sq, region: ctx.region }, rotation,
        },
    }
}

fn recall_positions(state: &GameState, ctx: EffectCtx, unit: &Unit) -> Vec<geometry::TeleportPosition> {
    geometry::teleport_positions(state, unit, Loc { sq: ctx.sq, region: ctx.region })
}

fn recall_candidate(state: &GameState, ctx: EffectCtx, unit: &Unit) -> bool {
    let dest = Loc { sq: ctx.sq, region: ctx.region };
    unit.controller == ctx.controller
        && (!unit.is_avatar || matches!(plan(ctx), Plan::TeleportAllies { include_avatar: true }))
        && unit.carried_by.is_none()
        && !geometry::occupies(state, unit, dest)
        && !recall_positions(state, ctx, unit).is_empty()
}

/// Teleport the chosen allies to the caster's location together, then run their arrivals.
fn recall_allies<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let chosen = std::mem::take(&mut state.damage_allocation.picks);
    let zone = state.damage_allocation.physical.take().map(|(card, owner)| crate::unit_magic::FinalZone::spell(card, owner));
    // Resolve every selection against the same board before moving any
    // of the allies. No state changes occur during the picking sequence.
    let placements: Vec<_> = chosen.into_iter().filter_map(|(id, choice)| {
        let index = state.unit_index(id)?;
        let position = recall_positions(state, ctx, &state.units[index]).get(choice as usize).copied()?;
        Some((index, position))
    }).collect();
    let mut moves = crate::movement::ForcedMoves::new();
    for (index, position) in placements {
        let moved = if let Some(turn) = position.rotation {
            crate::ecs::relocate::teleport_rotated_unit(state, index, position.anchor, turn)
                .unwrap_or_default()
        } else {
            crate::catalog::cage::teleport_unit_with_moves(state, index, position.anchor)
        };
        moves.extend_from_slice(&moved);
    }
    let arrivals = crate::catalog::cage::Arrivals::new(moves);
    match zone {
        Some(zone) => arrivals.with_spell(zone),
        None => arrivals,
    }
    .resume::<TRACE, R>(state, registry, trace);
}

fn empty_voids(state: &GameState) -> u32 {
    (0..NUM_SQUARES as u8)
        .filter(|&sq| !has_site(state, sq))
        .fold(0, |mask, sq| mask | bit(sq))
}

/// Squares a slid unit passes through, ending where it can go no further.
fn slide_path(state: &GameState, actor: PlayerId, id: u16, direction: CardinalDirection) -> Option<Vec<u8>> {
    let unit = state.units[state.unit_index(id)?];
    if crate::movement::protected_from_forced_move(state, actor, &unit)
        || crate::catalog::minion_flights::in_belly(state, &unit)
    {
        return None;
    }
    let terrain = state.terrain_masks();
    let mut path = Vec::new();
    let mut here = unit;
    while path.len() < NUM_SQUARES {
        let Some(next) = direction.adjacent(here.sq, terrain.wrap) else { break };
        let to = Loc { sq: next, region: here.region };
        if next == unit.sq || !geometry::may_force_to(state, &here, to, terrain) {
            break;
        }
        path.push(next);
        geometry::retain_location(&mut here, to);
        here.sq = next;
    }
    (!path.is_empty()).then_some(path)
}

/// Enemies are only eligible while disabled, so none can have a Ward.
/// An allied Ward does not prevent the slide.
fn slide_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    id: u16,
    direction: CardinalDirection,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let leg = slide_path(state, ctx.controller, id, direction)
        .and_then(|path| {
            let region = state.units[state.unit_index(id)?].region;
            let steps: Vec<Loc> = path.into_iter().map(|sq| Loc { sq, region }).collect();
            Leg::along(state, id, &steps)
        });
    ForcedMovement::new(ctx.controller, leg, Tail::DamageAllocation(AfterMove::Slide { ctx }))
        .run::<TRACE, R>(state, registry, trace);
}

// ---------------------------------------------------------------------------
// Moving sites and rolling snow
// ---------------------------------------------------------------------------

/// Move every movable site one step with the top and bottom edges connected.
/// A site stays when the site ahead of it stays, so sites behind Bedrock are stuck.
fn shift_realm<const TRACE: bool>(
    state: &mut GameState,
    actor: PlayerId,
    direction: CardinalDirection,
    trace: &mut Vec<TraceHit>,
) {
    if state.units.iter().any(|unit| !unit.silenced && !unit.is_disabled()
        && matches!(unit.card.edge_rule(), Some(crate::generated_rule_permissions::EdgeRule::Forbid { shifting: true, .. })))
    {
        return;
    }
    let ahead = |sq: u8| direction.adjacent_vwrap(sq, false, true).expect("vertical wrap stays in the realm");
    let mut moving = state
        .sites
        .iter()
        .flatten()
        .filter(|site| crate::movement::site::site_can_move(state, site))
        .fold(0u32, |mask, site| mask | bit(site.sq));
    loop {
        let stuck = geometry::squares(moving)
            .filter(|&sq| has_site(state, ahead(sq)) && moving & bit(ahead(sq)) == 0)
            .fold(0u32, |mask, sq| mask | bit(sq));
        if stuck == 0 {
            break;
        }
        moving &= !stuck;
    }
    if moving == 0 {
        return;
    }
    // An Edge of the World left without an adjacent void makes the whole shift fail.
    let occupied = state.sites.iter().flatten().fold(0u32, |mask, site| mask | bit(site.sq));
    let after = geometry::squares(moving).fold(occupied & !moving, |mask, sq| mask | bit(ahead(sq)));
    let vacancies = crate::grid::ALL_SQUARES_MASK & !after;
    if !crate::movement::site::preserves_void(state, state.terrain_masks(), vacancies, |sq| {
        if moving & bit(sq) != 0 { ahead(sq) } else { sq }
    }) {
        return;
    }
    let reactions = crate::sites::rules::vindictive_reactions(state, actor, moving);
    let mut destinations = [None; NUM_SQUARES];
    let mut filled = 0u32;
    let sites = state.sites;
    for from in geometry::squares(moving) {
        state.sites[usize::from(from)] = None;
    }
    for from in geometry::squares(moving) {
        let to = ahead(from);
        let site = sites[usize::from(from)].expect("moving site");
        destinations[usize::from(from)] = Some(to);
        if sites[usize::from(to)].is_none() {
            filled |= bit(to);
        }
        state.sites[usize::from(to)] = Some(crate::state::Site { sq: to, ..site });
        if TRACE {
            trace.push(TraceHit {
                card: site.card,
                controller: site.controller,
                hook_kind: HookKind::SiteShift { from, to, actor },
            });
        }
    }
    crate::movement::site::shift_occupants(state, &destinations, None, None);
    // Cards in the void stay put; a site arriving above them puts them on its surface.
    // Oversized units stay put too; a site leaving puts that part, and what it carries, in the void.
    for index in 0..state.units.len() {
        let unit = state.units[index];
        if unit.region == Region::Void && filled & bit(unit.sq) != 0 {
            state.units[index].region = Region::Surface;
        } else if !has_site(state, unit.sq) {
            state.units[index].region = Region::Void;
        }
    }
    for index in 0..state.artifacts.len() {
        let artifact = state.artifacts[index];
        let sited = has_site(state, artifact.sq);
        if (artifact.region == Region::Void && filled & bit(artifact.sq) != 0) || (artifact.region != Region::Void && !sited) {
            let carrier = artifact.carried_by.and_then(|id| state.live_unit(id));
            state.artifacts[index].region = match carrier {
                Some(carrier) => geometry::held_region(state, &carrier, &artifact),
                _ if sited => Region::Surface,
                _ => Region::Void,
            };
        }
    }
    crate::sites::rules::resolve_vindictive::<TRACE>(state, actor, &reactions, 3, HookKind::SiteMoved, trace);
    state.refresh_ongoing_effects();
}

/// The projectile's locations from the caster, including the start.
fn snowball_path(state: &GameState, ctx: EffectCtx, direction: CardinalDirection) -> Vec<(u8, u8)> {
    crate::combat::projectile::flight_locations(state, Loc { sq: ctx.sq, region: ctx.region }, direction, false).collect()
}

fn units_at(state: &GameState, sq: u8, regions: u8) -> impl Iterator<Item = u16> + '_ {
    state
        .units
        .iter()
        .filter(move |unit| {
            geometry::locations(state, unit)
                .any(|at| at.sq == sq && geometry::regions_at(state, at) & regions != 0)
        })
        .map(|unit| unit.id)
}

/// The squares a unit is carried through when the snow in `direction` has `count` locations left to roll.
fn carry_steps(state: &GameState, id: u16, direction: CardinalDirection, count: usize) -> Option<Vec<Loc>> {
    let unit = state.units[state.unit_index(id)?];
    let wrap = state.terrain_masks().wrap;
    let mut sq = unit.sq;
    let mut steps = Vec::with_capacity(count);
    for _ in 0..count {
        sq = direction.adjacent(sq, wrap)?;
        steps.push(Loc { sq, region: unit.region });
    }
    Some(steps)
}

/// One unit picked up `behind` locations from the end of the snow's path.
fn carry_leg(state: &GameState, id: u16, direction: CardinalDirection, behind: usize) -> Option<Leg> {
    Leg::along(state, id, &carry_steps(state, id, direction, behind)?)
}

/// Plan all paths before movement. Overlapping paths carry each unit only once.
fn collect_passengers(
    state: &GameState,
    legs: &mut Vec<Leg>,
    path: &[(u8, u8)],
    direction: CardinalDirection,
    excluded: Option<u16>,
) {
    for (index, &(sq, regions)) in path.iter().enumerate() {
        for id in units_at(state, sq, regions) {
            if Some(id) != excluded
                && !legs.iter().any(|leg| leg.id == id)
                && let Some(leg) = carry_leg(state, id, direction, path.len() - 1 - index)
            {
                legs.push(leg);
            }
        }
    }
}

/// Roll every other unit along the path into the snowball, then damage them by its size.
fn roll_snowball<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    direction: CardinalDirection,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let path = snowball_path(state, ctx, direction);
    let mut legs: Vec<Leg> = Vec::new();
    collect_passengers(state, &mut legs, &path, direction, ctx.source_unit);
    let tail = AfterMove::DamageArrivals { ctx };
    ForcedMovement::new(ctx.controller, legs, Tail::DamageAllocation(tail))
        .run::<TRACE, R>(state, registry, trace);
}

/// Snow from each chosen site rolls forward over consecutive sites. Units that end
/// where moving snow stops take 3 damage and are disabled until the caster's next turn.
fn peaks_fall<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let forward = if ctx.controller == 0 { CardinalDirection::North } else { CardinalDirection::South };
    let starts: Vec<u8> = std::mem::take(&mut state.damage_allocation.picks)
        .into_iter()
        .map(|(sq, _)| sq as u8)
        .collect();
    let mut legs: Vec<Leg> = Vec::new();
    for start in starts {
        let surface = 1 << Region::Surface as u8;
        let mut path = vec![(start, surface)];
        let mut end = start;
        while let Some(next) = forward.step(end, 1).filter(|&next| has_site(state, next)) {
            path.push((next, surface));
            end = next;
        }
        if end != start {
            collect_passengers(state, &mut legs, &path, forward, None);
        }
    }
    let tail = AfterMove::DamageArrivals { ctx };
    ForcedMovement::new(ctx.controller, legs, Tail::DamageAllocation(tail))
        .run::<TRACE, R>(state, registry, trace);
}

/// What a spell does once its units have stopped moving.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AfterMove {
    /// Slide: draw a spell.
    Slide { ctx: EffectCtx },
    DamageArrivals { ctx: EffectCtx },
}

impl AfterMove {
    pub(crate) fn run<const TRACE: bool, R: ScriptRegistry>(
        self,
        state: &mut GameState,
        outcome: &crate::movement::forced::Outcome<'_>,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        match self {
            Self::Slide { ctx } => {
                if state.phase != Phase::Over {
                    crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, plan(ctx).draw(), trace);
                }
            }
            Self::DamageArrivals { ctx } => {
                let &Plan::Carry { damage: amount, disable: disable_until_next_turn, .. } = plan(ctx) else { unreachable!("carry tail") };
                let arrived = outcome.arrived(state);
                let amount = match amount {
                    Amount::Fixed(n) => n,
                    Amount::ArrivalCount => arrived.len() as i16,
                };
                let hits = arrived.iter().map(|&id| (id, amount)).collect();
                let disable = if disable_until_next_turn { arrived } else { Vec::new() };
                return allocate::<TRACE, R>(state, ctx, hits, disable, registry, trace);
            }
        }
        finish::<TRACE, R>(state, registry, trace);
    }
}

// ---------------------------------------------------------------------------
// Wards, hands and cemeteries
// ---------------------------------------------------------------------------

fn allied_wards(state: &GameState, player: PlayerId) -> impl Iterator<Item = WardBearer> + '_ {
    let sites = state.sites.iter().flatten()
        .filter(move |site| site.controller == player && site.ward)
        .map(|site| WardBearer::Site(site.sq));
    let units = state.units.iter()
        .filter(move |unit| unit.controller == player && unit.ward && !unit.is_disabled())
        .map(|unit| WardBearer::Unit(unit.id));
    sites.chain(units)
}

fn break_ward(state: &mut GameState, player: PlayerId, bearer: WardBearer) -> bool {
    match bearer {
        WardBearer::Unit(id) => state.unit_index(id).is_some_and(|index| {
            let unit = &mut state.units[index];
            unit.controller == player && consume_ward(unit)
        }),
        WardBearer::Site(sq) => state.sites.get_mut(usize::from(sq)).and_then(Option::as_mut)
            .is_some_and(|site| site.controller == player && std::mem::take(&mut site.ward)),
    }
}

/// Spend Wards before building the batch, so a spent mark cannot also prevent its damage.
fn boost_site_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    site: u8,
    damage: i16,
    may_boost: bool,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if may_boost && allied_wards(state, ctx.controller).next().is_some() {
        open(state, ctx, Step::BoostSiteDamage { site, damage });
        return;
    }
    let hits: Vec<_> = units_in_squares(state, bit(site)).into_iter()
        .filter(|&id| state.unit_index(id).is_some_and(|index| !state.units[index].is_avatar))
        .map(|id| (id, damage))
        .collect();
    let after = match state.damage_allocation.physical.take() {
        Some((card, owner)) => crate::damage::scripted::Return::Spell(crate::unit_magic::FinalZone::spell(card, owner)),
        None => crate::damage::scripted::Return::Settlement,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(state, ctx, hits, after, registry, trace);
}

/// The next queued player with a card to discard.
fn next_discard(state: &mut GameState) -> Option<Step> {
    while let Some((player, _)) = state.damage_allocation.picks.pop() {
        let player = player as PlayerId;
        if !state.players[usize::from(player)].hand.is_empty() {
            return Some(Step::Discard { player });
        }
    }
    None
}

/// Put the chosen cemetery cards on the bottom of their owner's decks, then draw a spell.
fn return_cards_to_nature<const TRACE: bool>(state: &mut GameState, ctx: EffectCtx, trace: &mut Vec<TraceHit>) {
    let mut picks = std::mem::take(&mut state.damage_allocation.picks);
    let order: Vec<(u16, i16)> = picks.clone();
    picks.sort_unstable_by_key(|pick| std::cmp::Reverse(pick.0));
    let mut cards = Vec::new();
    for (index, owner) in picks {
        let seat = &mut state.players[owner as usize];
        cards.push(((index, owner), seat.remove_cemetery_card(usize::from(index))));
    }
    for pick in order {
        let Some(&(_, card)) = cards.iter().find(|(chosen, _)| *chosen == pick) else { continue };
        let seat = &mut state.players[pick.1 as usize];
        if card.def().card_type == CardType::Site {
            seat.atlas.insert(0, card);
        } else {
            seat.forget_spellbook_order();
            seat.spellbook.insert(0, card);
        }
    }
    crate::resolution::draw::cards::<TRACE>(state, ctx.controller, DeckChoice::Spellbook, plan(ctx).draw(), trace);
}
