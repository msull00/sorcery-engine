//! Minions: Genesis choices and flights.
//!
//! Prompts offer `ChooseEntity` for unit and aura choices, `ChooseDestination` for
//! locations and `MoveByPath` for tied routes. Movement runs through `forced_movement`, and the
//! card's follow-up (Ward, a strike, the next step) is the `AfterMove` tail.

use super::minion_genesis::genesis_source;
use crate::cards::{CardId, CardType};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::generated_rule_permissions::{EncounterGenesis::*, EndMovement::*, UnitAction::*, UnitResponse::*};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, check_state_based_with, CemeteryCard, Activation};
use crate::movement::forced::{ForcedMovement, Leg, Tail, own_shortest_routes, shortest_routes};
use crate::generated_cards::{DEMON_MINION_TYPE, SPIRIT_MINION_TYPE};
use crate::grid::{CardinalDirection, Loc, Region, bit, nearby_mask};
use crate::movement::MovePath;
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::summon::{Arrival, EntryBatch};
use smallvec::SmallVec;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// The entry batch waiting on `prompt`.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) entry: Option<Box<(EntryBatch, Option<Arrival>)>>,
    /// Mana drained by Bridge Trolls, owed to the troll's controller at their next turn.
    owed: Vec<(PlayerId, u16)>,
    /// Minions wrapped in a Gargantula cocoon, disabled until freed.
    pub(crate) cocooned: Vec<u16>,
    /// A Balor volley in progress.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    eye: Option<Box<Volley>>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        entry: None,
        owed: Vec::new(),
        cocooned: Vec::new(),
        eye: None,
    };
}

/// One Balor volley: the units still to choose among at each location, and the picks so far.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Volley {
    damage:i16,
    player: PlayerId,
    source: u16,
    groups: Vec<Vec<u16>>,
    picks: Vec<u16>,
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.entry.is_none()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Arjaro Exorcist: the Demon, Spirit or aura to banish.
    Exorcist { player: PlayerId, source: u16, definition:CardId },
    /// Instigator Imp: the nearby location whose enemy minions fight.
    ImpLocation { player: PlayerId, source: u16, diagonal:bool },
    /// Instigator Imp: the first, then the second, enemy minion at `at`.
    ImpFighter { player: PlayerId, at: Loc, first: Option<u16> },
    Contact { player: PlayerId, source: u16, rule: &'static Contact },
    Route { player: PlayerId, source: u16, target: u16, rule: &'static Contact },
    /// Vesper Swarm: the route to the minion it flies to.
    Fly { player: PlayerId, source: u16, target: u16 },
    /// Hotwheel: the unit to strike at the location it just entered, with `left` steps to go.
    HotwheelStrike { player: PlayerId, source: u16, left: u8 },
    /// Lord of Greed: the artifact to snatch.
    Snatch { player: PlayerId, source: u16, loose_only:bool },
    /// Ghost Ship: the Spirit to summon from any cemetery at the site it entered.
    Haunt { player: PlayerId, at: Loc,either_cemetery:bool },
    /// Aino: whether to step across the realm's top and bottom edges.
    EdgeStep { player: PlayerId, source: u16, dest: Loc, gain_stealth:bool },
    /// Balor: the unit to hit at the next location along the chosen line.
    Eye { player: PlayerId },
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Exorcist { player, .. }
            | Self::ImpLocation { player, .. }
            | Self::ImpFighter { player, .. }
            | Self::Contact { player, .. }
            | Self::Route { player, .. }
            | Self::Fly { player, .. }
            | Self::HotwheelStrike { player, .. }
            | Self::Snatch { player, .. }
            | Self::Haunt { player, .. }
            | Self::EdgeStep { player, .. }
            | Self::Eye { player } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Exorcist { source, definition,.. } => {
                for id in exorcist_targets(state, source,definition) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
            }
            Self::ImpLocation { source, diagonal,.. } => {
                for dest in imp_locations(state, source,diagonal) {
                    offer(Action::ChooseDestination { dest });
                }
            }
            Self::ImpFighter { player, at, first } => {
                for id in enemy_minions_at(state, player, at).into_iter().filter(|&id| Some(id) != first) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
            }
            Self::Contact { player, source, rule } => {
                for id in contact_targets(state, player, source, rule) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                if rule.optional { offer(Action::ChooseEntity { entity_id: None }); }
            }
            Self::Route { source, target, .. } | Self::Fly { source, target, .. } => {
                for path in flights(state, source, target) {
                    offer(Action::MoveByPath { unit_id: source, path, attack: None });
                }
            }
            Self::HotwheelStrike { source, .. } => {
                for id in hotwheel_victims(state, source) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
            }
            Self::Snatch { source, loose_only, .. } => {
                for id in snatchable(state, source,loose_only) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
            }
            Self::Eye { .. } => {
                if let Some(volley) = state.minion_flights.eye.as_ref().and_then(|volley| volley.groups.first()) {
                    for &id in volley {
                        offer(Action::ChooseEntity { entity_id: Some(id) });
                    }
                }
            }
            Self::EdgeStep { dest, .. } => {
                offer(Action::ChooseDestination { dest });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Haunt { player, at, either_cemetery } => {
                for card in haunt_cards(state, player, at, either_cemetery) {
                    offer(Action::ChooseCemeteryCard { card: Some(card) });
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
        }
    }
}

fn here(unit: &Unit) -> Loc {
    Loc { sq: unit.sq, region: unit.region }
}

fn unit_at(state: &GameState, id: u16) -> Option<Loc> {
    state.live_unit(id).map(|unit| here(&unit))
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.minion_flights.prompt = Some(AccessPrompt::new(state, prompt));
}

// --- Arjaro Exorcist ---

/// Adjacent Demons, Spirits and auras. A unit must be visible, and the banish must be possible.
fn exorcist_targets(state: &GameState, source: u16,definition:CardId) -> SmallVec<[u16; 8]> {
    let mut out = SmallVec::new();
    let Some(Banish {demons,spirits,auras,diagonal})=definition.encounter_genesis() else {return out};
    let types = if demons {DEMON_MINION_TYPE} else {0} | if spirits {SPIRIT_MINION_TYPE} else {0};
    let Some(exorcist) = state.live_unit(source) else { return out };
    let wrap = state.edges_connected();
    for unit in &state.units {
        if unit.id != source
            && unit.is_alive()
            && !unit.is_avatar
            && state.belongs_to(unit, types)
            && geometry::in_proximity(state, &exorcist, unit, diagonal)
            && state.can_see_unit(&exorcist, unit)
            && !crate::catalog::minion_restrictions::cannot_be_banished(state, unit)
        {
            out.push(unit.id);
        }
    }
    if !auras {return out;}
    let area = if diagonal {nearby_mask(exorcist.sq,wrap)} else {crate::grid::adjacent_area(exorcist.sq, wrap)};
    for aura in &state.auras {
        if aura.sq_mask & area != 0 && !out.contains(&aura.id) {
            out.push(aura.id);
        }
    }
    out
}

fn banish_target(state: &mut GameState, player: PlayerId, id: u16) {
    if let Some(index) = state.auras.iter().position(|aura| aura.id == id) {
        crate::ecs::lifecycle::banish_aura(state, index);
    } else if let Some(index) = state.unit_index(id)
        && !crate::effects::unit_ward_blocks(&mut state.units[index], player)
    {
        crate::effects::banish_minion(state, id, false);
    }
}

// --- Instigator Imp ---

fn enemy_minions_at(state: &GameState, player: PlayerId, at: Loc) -> SmallVec<[u16; 8]> {
    state
        .units
        .iter()
        .filter(|unit| {
            unit.controller != player && !unit.is_avatar && unit.is_alive() && geometry::occupies(state, unit, at)
        })
        .map(|unit| unit.id)
        .collect()
}

/// Nearby locations in the Imp's region that hold at least two enemy minions.
fn imp_locations(state: &GameState, source: u16,diagonal:bool) -> SmallVec<[Loc; 8]> {
    let mut out = SmallVec::new();
    let Some(imp) = state.live_unit(source) else { return out };
    let origin = here(&imp);
    let area = if diagonal {nearby_mask(imp.sq, state.edges_connected())} else {crate::grid::adjacent_area(imp.sq,state.edges_connected())};
    for sq in geometry::squares(area) {
        for region in [Region::Surface, Region::Underground, Region::Underwater, Region::Void] {
            let at = Loc { sq, region };
            if geometry::regions_at(state, at) & geometry::regions_at(state, origin) != 0
                && enemy_minions_at(state, imp.controller, at).len() >= 2
            {
                out.push(at);
            }
        }
    }
    out
}

fn start_imp<const TRACE: bool, R: ScriptRegistry>(
    diagonal:bool,
    state: &mut GameState,
    player: PlayerId,
    source: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    match imp_locations(state, source,diagonal).as_slice() {
        [] => {}
        [only] => pick_fighters::<TRACE, R>(state, player, *only, registry, trace),
        _ => open(state, Prompt::ImpLocation { player, source,diagonal }),
    }
}

fn pick_fighters<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    at: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if crate::catalog::targeted_magic::site_ward_blocks(state, player, at.sq) { return; }
    let minions = enemy_minions_at(state, player, at);
    match minions.as_slice() {
        [first, second] => fight::<TRACE, R>(state, *first, *second, registry, trace),
        [_, _, ..] => open(state, Prompt::ImpFighter { player, at, first: None }),
        _ => {}
    }
}

fn fight<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    first: u16,
    second: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let (Some(attacker), Some(target)) = (state.live_unit(first), state.live_unit(second)) else { return };
    let at = geometry::locations(state, &target).next().unwrap_or(here(&target));
    crate::combat::spell_fight::<TRACE, R>(state, attacker, target.id, at, registry, trace);
}

use crate::generated_rule_permissions::resolution::{Contact, ContactEffect, Participants, Program, Travel};
use crate::ecs::attachment::UnitTransport;

/// The routes by which `source` can fly to `target`. Codex, Moving to a Specific Location: the
/// fewest possible steps, and its controller chooses between equal routes.
fn flights(state: &GameState, source: u16, target: u16) -> Vec<MovePath> {
    let mut routes = unit_at(state, target)
        .map_or_else(Vec::new, |dest| own_shortest_routes(state, source, dest, |_| true));
    routes.retain(|route| !route.is_empty());
    routes
}

fn fly(player: PlayerId, source: u16, path: MovePath, dest: Loc) -> ForcedMovement {
    ForcedMovement::new(player, [Leg { id: source, path: Some(path), dest, own_step: true }], Tail::None)
}

/// Vesper Swarm: fly to a minion, by the route its controller chooses.
pub(crate) fn fly_to(state: &mut GameState, player: PlayerId, source: u16, target: u16) {
    let Some(dest) = unit_at(state, target) else { return };
    match flights(state, source, target)[..] {
        [] => {}
        [route] => crate::catalog::forced_travel::queue(state, fly(player, source, route, dest)),
        _ => open(state, Prompt::Fly { player, source, target }),
    }
}

fn contact_targets(state: &GameState, player: PlayerId, source: u16, rule: &Contact) -> SmallVec<[u16; 8]> {
    let Some(actor) = state.live_unit(source) else { return SmallVec::new() };
    state.units.iter().filter(|unit| {
        if unit.id == source || unit.is_avatar || !unit.is_alive() { return false }
        let together = geometry::units_share_location(state, &actor, unit);
        let eligible = match rule.select.subject() {
            Participants::WeakerAllyInRegion => unit.controller == player
                && state.unit_power(unit) < state.unit_power(&actor)
                && geometry::shares_region(state, here(&actor), unit),
            Participants::AdjacentMinion => geometry::in_proximity(state, &actor, unit, false),
            Participants::OtherHere => together,
        };
        eligible && rule.select.visible(state, &actor, unit) && match rule.travel {
            Travel::FlyTo => !together && !flights(state, source, unit.id).is_empty(),
            Travel::AlreadyHere => together,
            Travel::PullHere => true,
        }
    }).map(|u| u.id).collect()
}

fn on_contact(state: &mut GameState, source: u16, target: u16, effect: ContactEffect) {
    let (Some(actor), Some(unit)) = (state.live_unit(source), state.live_unit(target)) else { return };
    if !geometry::units_share_location(state, &actor, &unit) { return }
    match effect {
        ContactEffect::GiveWard => crate::effects::grant_ward(state, target),
        ContactEffect::CarryDisabled => swallow(state, source, target),
        ContactEffect::Cocoon => {
            if !state.minion_flights.cocooned.contains(&target) {
                state.minion_flights.cocooned.push(target);
                state.refresh_ongoing_effects();
            }
        }
    }
}

fn meet<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, source: u16, target: u16, rule: &'static Contact,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let (Some(actor), Some(index)) = (state.live_unit(source), state.unit_index(target)) else { return };
    let unit = state.units[index];
    if !unit.is_alive() || rule.select.ward_blocks(player, &mut state.units[index]) {
        return;
    }
    if geometry::units_share_location(state, &actor, &unit) {
        on_contact(state, source, target, rule.then);
        return;
    }
    let (mover, dest) = match rule.travel {
        Travel::AlreadyHere => return,
        Travel::FlyTo => (source, here(&unit)),
        Travel::PullHere => (target, here(&actor)),
    };
    let own_flight = rule.travel == Travel::FlyTo;
    let routes = if own_flight { flights(state, source, target) } else { shortest_routes(state, mover, dest) };
    let Some(&route) = routes.first() else { return };
    if routes.len() > 1 && own_flight {
        open(state, Prompt::Route { player, source, target, rule });
        return;
    }
    let after = AfterMove::Contact { source, target, mover, effect: rule.then };
    follow_route::<TRACE, R>(state, player, mover, route, own_flight, after, registry, trace);
}

fn follow_route<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    mover: u16,
    path: MovePath,
    own_step: bool,
    arrival: AfterMove,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(dest) = path.destination() else { return };
    if state.unit_index(mover).is_none() {
        return;
    }
    let leg = Leg { id: mover, path: Some(path), dest, own_step };
    ForcedMovement::new(player, [leg], Tail::MinionFlight(arrival))
        .run::<TRACE, R>(state, registry, trace);
}

// --- Hotwheel ---

fn forward(player: PlayerId) -> CardinalDirection {
    if player == 0 { CardinalDirection::North } else { CardinalDirection::South }
}

/// Other units at Hotwheel's location.
fn hotwheel_victims(state: &GameState, source: u16) -> SmallVec<[u16; 8]> {
    let Some(wheel) = state.live_unit(source) else { return SmallVec::new() };
    state
        .units
        .iter()
        .filter(|unit| unit.id != source && unit.is_alive() && geometry::units_share_location(state, &wheel, unit))
        .map(|unit| unit.id)
        .collect()
}

/// Roll one step forward, then strike. `left` counts the steps still to take, this one included.
fn roll<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: u16,
    left: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if left == 0 || state.phase == Phase::Over {
        return;
    }
    let Some(wheel) = state.live_unit(source) else { return };
    let Some(next) = forward(wheel.controller).adjacent(wheel.sq, state.edges_connected()) else { return };
    let step = Loc { sq: next, region: wheel.region };
    if let Some(leg) = Leg::along(state, source, &[step]) {
        ForcedMovement::new(wheel.controller, [leg], Tail::MinionFlight(AfterMove::Rolled { wheel: source, left }))
            .after_strike::<TRACE, R>(state, registry, trace);
    }
}

/// The unit struck at a location Hotwheel entered, or the choice of one.
fn strike_then_roll<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: u16,
    left: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(wheel) = state.live_unit(source) else { return };
    match hotwheel_victims(state, source).as_slice() {
        [] => roll::<TRACE, R>(state, source, left - 1, registry, trace),
        [only] => {
            crate::damage::scripted::start_ability_strikes::<TRACE, R>(state, source, &[*only], registry, trace);
            roll::<TRACE, R>(state, source, left - 1, registry, trace);
        }
        _ => open(state, Prompt::HotwheelStrike { player: wheel.controller, source, left }),
    }
}

// --- Brobdingnag Bullfrog and Hyperparasite ---

fn swallow(state: &mut GameState, source: u16, target: u16) {
    let (Some(frog), Some(rider)) = (state.unit_index(source), state.unit_index(target)) else { return };
    if let Ok(plan) = crate::ecs::attachment::plan_cargo(state, frog, 0, 1 << rider, true) {
        plan.commit();
    }
}

/// True while a Bullfrog holds the unit in its belly.
pub(crate) fn in_belly(state: &GameState, unit: &Unit) -> bool {
    unit.carried_by
        .and_then(|id| state.unit_index(id))
        .is_some_and(|slot| UnitTransport::of(state, &state.units[slot]) == Some(UnitTransport::Belly))
}

/// A unit held in a Bullfrog's belly, or by a Hyperparasite that still has its ability, is disabled.
pub(crate) fn carried_disabled(state: &GameState, unit: &Unit) -> bool {
    state.minion_flights.cocooned.contains(&unit.id)
        || unit.carried_by.and_then(|id| state.unit_index(id)).map(|slot| &state.units[slot]).is_some_and(|carrier| {
            matches!(UnitTransport::of(state, carrier), Some(UnitTransport::Belly | UnitTransport::OneAnyMinion))
    })
}

/// A Hyperparasite cannot take its own steps while it carries a minion.
pub(crate) fn conditional_keywords(state: &GameState, unit: &Unit, kw: &mut crate::cards::Keywords) {
    if unit.silenced || unit.card.unit_transport() != Some(UnitTransport::OneAnyMinion) {
        return;
    }
    if state.units.iter().any(|rider| rider.carried_by == Some(unit.id)) {
        kw.0 |= crate::cards::Keywords::IMMOBILE;
    }
}

// --- Balor of the Evil Eye ---


fn volley_locations(state: &GameState, origin: u8, direction: CardinalDirection) -> impl Iterator<Item = Loc> {
    let terrain = state.terrain_masks();
    (1..).map_while(move |distance| direction.step(origin, distance)).flat_map(move |sq| {
        [Region::Surface, Region::Underground, Region::Underwater, Region::Void]
            .into_iter()
            .filter(move |&region| terrain.locations(region) & bit(sq) != 0)
            .map(move |region| Loc { sq, region })
    })
}

fn occupants(state: &GameState, at: Loc) -> impl Iterator<Item = u16> + '_ {
    state.units.iter()
        .filter(move |unit| unit.is_alive() && geometry::occupies(state, unit, at))
        .map(|unit| unit.id)
}

pub(super) fn has_volley_target(state: &GameState, source: &Unit, direction: CardinalDirection) -> bool {
    volley_locations(state, source.sq, direction).any(|at| occupants(state, at).next().is_some())
}

fn eye_groups(state: &GameState, source: &Unit, direction: CardinalDirection) -> Vec<Vec<u16>> {
    volley_locations(state, source.sq, direction)
        .map(|at| occupants(state, at).collect::<Vec<_>>())
        .filter(|group| !group.is_empty())
        .collect()
}

pub(crate) fn start_volley<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    slot: usize,
    direction: CardinalDirection,
    damage: i16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let source = state.units[slot];
    let groups = eye_groups(state, &source, direction);
    debug_assert!(!groups.is_empty(), "accepted volley must have targets");
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source.id), None);
    state.minion_flights.eye = Some(Box::new(Volley { damage, player, source: source.id, groups, picks: Vec::new() }));
    volley_next::<TRACE, R>(state, registry, trace);
    state.refresh_ongoing_effects();
}

/// Settle singleton groups, then ask about the next contested location or strike.
fn volley_next<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    loop {
        let Some(volley) = state.minion_flights.eye.as_mut() else { return };
        match volley.groups.first() {
            None => break,
            Some(group) if group.len() == 1 => {
                let only = group[0];
                volley.groups.remove(0);
                if !volley.picks.contains(&only) {
                    volley.picks.push(only);
                }
            }
            Some(_) => {
                let player = volley.player;
                open(state, Prompt::Eye { player });
                return;
            }
        }
    }
    let Some(volley) = state.minion_flights.eye.take() else { return };
    let Some(balor) = state.live_unit(volley.source) else { return };
    let ctx = EffectCtx {
        source_card: balor.card,
        source_unit: Some(balor.id),
        controller: volley.player,
        sq: balor.sq,
        region: balor.region,
        target_unit: None,
        target_sq: None,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(
        state, ctx, volley.picks.into_iter().map(|id| (id, volley.damage)),
        crate::damage::scripted::Return::Settlement, registry, trace,
    );
}

// --- Lady Iseult ---

/// Another nearby allied minion that would die goes back to hand instead.
pub(crate) fn iseult_saves(state: &GameState, dying: &Unit) -> bool {
    !dying.is_avatar
        && state.units.iter().any(|lady| {
            let Some(crate::generated_rule_permissions::Mortality::ReturnOtherAllyInstead {diagonal})=lady.card.mortality() else {return false};
            lady.id != dying.id
                && lady.controller == dying.controller
                && !lady.silenced
                && !lady.is_disabled()
                && geometry::in_proximity(state, lady, dying, diagonal)
        })
}

// --- Lord of Greed ---

/// Carriable artifacts anywhere in the realm other than those in Greed's hands. This does not
/// target, so Stealth on a bearer does not protect an artifact.
fn snatchable(state: &GameState, source: u16, loose_only:bool) -> SmallVec<[u16; 8]> {
    state
        .artifacts
        .iter()
        .filter(|artifact| {
            let def = artifact.card.def();
            (!loose_only || artifact.carried_by.is_none()) && artifact.carried_by != Some(source)
                && !def.is_monument
                && !def.keywords.has(crate::cards::Keywords::AUTOMATON)
        })
        .map(|artifact| artifact.id)
        .collect()
}

fn snatch(state: &mut GameState, source: u16, artifact: u16) {
    let (Some(lord), Some(slot)) = (state.live_unit(source), state.artifacts.iter().position(|a| a.id == artifact)) else {
        return;
    };
    let held = &mut state.artifacts[slot];
    held.carried_by = Some(lord.id);
    held.sq = lord.sq;
    held.region = lord.region;
    held.controller = lord.controller;
    state.refresh_ongoing_effects();
}

pub(crate) fn has_end_trigger(card: CardId) -> bool {
    card.end_movement().is_some()
}

// --- Aino ---

/// The square across the realm's top or bottom edge, when Aino stands on one and may stand there.
fn edge_step(state: &GameState, aino: &Unit) -> Option<Loc> {
    if state.edge_crossings_forbidden() {
        return None;
    }
    let sq = match aino.sq / 5 {
        0 => aino.sq + 15,
        3 => aino.sq - 15,
        _ => return None,
    };
    let dest = Loc { sq, region: aino.region };
    geometry::legal_placement(state, aino, dest, state.terrain_masks()).then_some(dest)
}

fn edge_hop<const TRACE: bool, R: ScriptRegistry>(
    gain_stealth:bool,
    state: &mut GameState,
    source: u16,
    dest: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(path) = MovePath::from_steps(&[dest]) else { return };
    crate::movement::Walk::edge_hop(source, path).finish::<TRACE, R>(state, registry, trace);
    if gain_stealth && let Some(index) = state.unit_index(source)
        && geometry::occupies(state, &state.units[index], dest)
    {
        state.units[index].stealth = true;
    }
}

/// Whether `step` is the square across the top or bottom edge from the unit.
pub(crate) fn edge_pair(unit: &Unit, step: Loc) -> bool {
    step.region == unit.region && matches!((unit.sq / 5, step.sq / 5, unit.sq % 5 == step.sq % 5), (0, 3, true) | (3, 0, true))
}

/// End-of-turn triggers owned by this module. Returns whether the card is handled here.
pub(crate) fn end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_end_trigger(ctx.source_card) {
        return false;
    }
    let Some(source) = ctx.source_unit.filter(|&id| state.live_unit(id).is_some()) else { return true };
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::EndOfTurn);
    if let Some(MayCrossTopBottom {gain_stealth}) = ctx.source_card.end_movement() {
        let aino = state.live_unit(source).expect("live source");
        if let Some(dest) = edge_step(state, &aino) {
            open(state, Prompt::EdgeStep { player: ctx.controller, source, dest, gain_stealth });
        }
        return true;
    }
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source), None);
    let Some(TakeArtifact {loose_only})=ctx.source_card.end_movement() else {return false};
    match snatchable(state, source,loose_only).as_slice() {
        [] => {}
        [only] => snatch(state, source, *only),
        _ => open(state, Prompt::Snatch { player: ctx.controller, source,loose_only }),
    }
    true
}

// --- Ghost Ship ---

fn haunt_cards(
    state: &GameState, player: PlayerId, at: Loc, either_cemetery: bool,
) -> SmallVec<[CemeteryCard; 8]> {
    let mut out = SmallVec::new();
    if state.available_mana(player) < u16::from(crate::collection::access_cost(state)) {
        return out;
    }
    for owner in 0..2u8 {
        if !either_cemetery && player != owner {continue;}
        if crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player) {
            continue;
        }
        for (index, &card) in state.players[usize::from(owner)].cemetery.iter().enumerate() {
            if card.def().cast_type() == CardType::Minion
                && crate::generated_cards::MINION_TYPES[usize::from(card.0)] & SPIRIT_MINION_TYPE != 0
                && crate::summon::MinionEntry::prepare(state, card, owner, player, at).is_ok()
            {
                out.push(CemeteryCard { owner, index });
            }
        }
    }
    out
}

/// A Ghost Ship entering a site from the void may summon a Spirit from any cemetery there.
/// Returns true when a choice is now pending.
pub(crate) fn on_minion_entered_site(state: &mut GameState, id: u16, from: Option<Loc>, to: Loc) -> bool {
    let Some(unit) = state.live_unit(id) else { return false };
    let Some(FromVoidMaySummonSpirit {either_cemetery})=unit.card.unit_response() else {return false};
    if unit.silenced
        || unit.is_disabled()
        || from.is_none_or(|from| from.region != Region::Void)
        || to.region == Region::Void
    {
        return false;
    }
    if haunt_cards(state, unit.controller, to,either_cemetery).is_empty() {
        return false;
    }
    open(state, Prompt::Haunt { player: unit.controller, at: to,either_cemetery });
    true
}

fn haunt<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    at: Loc,
    CemeteryCard { owner, index }: CemeteryCard,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let card = state.players[usize::from(owner)].cemetery[index];
    let Ok(plan) = crate::summon::MinionEntry::prepare(state, card, owner, player, at) else { return };
    state.record_mana_spent(player, u16::from(crate::collection::access_cost(state)));
    state.players[usize::from(owner)].remove_cemetery_card(index);
    if let Some(id) = plan.enter(state) {
        crate::engine::finish_minion_entry::<TRACE, R>(state, id, registry, trace);
    }
}

// --- Bridge Troll ---

/// An enemy attacks a Bridge Troll: they spend all their remaining mana, owed to its controller next turn.
pub(crate) fn on_attacked(state: &mut GameState, attacker_player: PlayerId, target: &Unit) {
    // The first trigger spends the entire pool, leaving nothing for a
    // second copy of the ability on the same defender.
    if !crate::abilities_layer::has_active_rule(state, target, |card| {
        matches!(card.unit_response(), Some(OnAttackBankRemainingMana { enemy_only })
            if !enemy_only || target.controller != attacker_player)
    }) {
        return;
    }
    let amount = state.available_mana(attacker_player);
    if amount == 0 {
        return;
    }
    state.record_mana_spent(attacker_player, amount);
    state.minion_flights.owed.push((target.controller, amount));
}

/// The new turn's mana pool is fresh: pay out what Bridge Trolls took.
pub(crate) fn on_mana_reset(state: &mut GameState, player: PlayerId) {
    let mut due = 0u16;
    state.minion_flights.owed.retain(|&(to, amount)| {
        if to == player {
            due = due.saturating_add(amount);
        }
        to != player
    });
    while due > 0 {
        let chunk = due.min(u16::from(u8::MAX)) as u8;
        state.gain_mana(player, chunk);
        due -= u16::from(chunk);
    }
}

// --- Lord of Destruction ---

/// The Lord struck an undefended site: it is destroyed along with every other minion there.
pub(crate) fn after_site_strike<const TRACE: bool>(state: &mut GameState, attacker: u16, sq: u8, trace: &mut Vec<TraceHit>) {
    let Some(lord) = state.live_unit(attacker) else { return };
    let Some(other_minions) = crate::abilities_layer::active_rule(state, &lord, |card| {
        match card.unit_response() {
            Some(DestroyStruckSite { other_minions }) => Some(other_minions),
            _ => None,
        }
    }) else { return };
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(lord.id), None);
    // A site's "there" covers its surface and its subsurface.
    let victims: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| other_minions && unit.id != lord.id && !unit.is_avatar
            && geometry::locations(state, unit).any(|at| at.sq == sq && at.region != Region::Void))
        .map(|unit| unit.id)
        .collect();
    for id in victims {
        crate::effects::kill_unit_id(state, id);
    }
    if state.sites[usize::from(sq)].is_some() {
        crate::effects::destroy_site::<TRACE>(state, sq, lord.controller, trace);
    }
}

// --- Activated abilities ---


/// Visible units at an adjacent location, other than the thrower.
fn assassin_targets(state: &GameState, assassin: &Unit) -> SmallVec<[u16; 8]> {
    let Some(TapThrowForCost {diagonal}) = assassin.card.unit_action() else {return SmallVec::new()};
    state
        .units
        .iter()
        .filter(|unit| {
            unit.id != assassin.id
                && unit.is_alive()
                && geometry::in_proximity(state, assassin, unit, diagonal)
                && state.can_see_unit(assassin, unit)
        })
        .map(|unit| unit.id)
        .collect()
}

fn visit_unit_abilities(state: &GameState, unit: &Unit, mut offer: impl FnMut(Activation)) {
    if unit.silenced || unit.is_disabled() || !unit.is_alive() {
        return;
    }
    match unit.card.unit_action() {
        Some(BreakStealthDestroyOthers { .. }) if unit.stealth => offer(Activation::BreakStealth),
        Some(TapThrowForCost { .. }) if state.can_pay_tap_cost(unit) => {
            let targets = assassin_targets(state, unit);
            for artifact in state.artifacts.iter().filter(|a| a.carried_by == Some(unit.id)) {
                for &target_id in &targets {
                    offer(Activation::ThrowArtifact { artifact_id: artifact.id, target_id });
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.active_player != player || state.phase != Phase::Main {
        return;
    }
    for unit in state.units.iter().filter(|unit| unit.controller == player) {
        visit_unit_abilities(state, unit, |ability| out.push(Action::activate(unit.id, ability)));
    }
}

pub(crate) fn activate_ability<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source_id: u16,
    ability: Activation,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let slot = state.unit_index(source_id).ok_or("missing unit")?;
    let source = state.units[slot];
    let mut legal = false;
    if state.active_player == player && state.phase == Phase::Main && source.controller == player {
        visit_unit_abilities(state, &source, |candidate| legal |= candidate == ability);
    }
    if !legal {
        return Err("illegal ability");
    }
    TraceHit::record::<TRACE>(trace, source.card, player, HookKind::Activate);
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source_id), None);
    if ability == Activation::BreakStealth {
        // Losing the Stealth mark is the cost, and the activation interacts with the realm.
        state.units[slot].interact();
        break_everything_here::<TRACE>(state, player, &source, trace);
    } else if let Activation::ThrowArtifact { artifact_id, target_id } = ability {
        let artifact = state.artifacts.iter().position(|a| a.id == artifact_id).expect("offered artifact");
        state.units[slot].tapped = true;
        throw_artifact::<TRACE, R>(state, player, &source, artifact, target_id, registry, trace);
    } else {
        unreachable!("validated flight activation");
    }
    state.refresh_ongoing_effects();
    Ok(())
}

/// Asmodeus: every other minion and artifact at his location, and the site beneath, is destroyed.
fn break_everything_here<const TRACE: bool>(state: &mut GameState, player: PlayerId, source: &Unit, trace: &mut Vec<TraceHit>) {
    let Some(BreakStealthDestroyOthers {site,artifacts})=source.card.unit_action() else {return};
    let at = here(source);
    let victims: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| unit.id != source.id && !unit.is_avatar && geometry::occupies(state, unit, at))
        .map(|unit| unit.id)
        .collect();
    for id in victims {
        crate::effects::kill_unit_id(state, id);
    }
    let loose: SmallVec<[u16; 8]> = state
        .artifacts
        .iter()
        .filter(|artifact| {
            let place = artifact
                .carried_by
                .and_then(|id| unit_at(state, id))
                .unwrap_or(Loc { sq: artifact.sq, region: artifact.region });
            artifacts && place == at
        })
        .map(|artifact| artifact.id)
        .collect();
    for id in loose {
        if let Some(index) = state.artifacts.iter().position(|artifact| artifact.id == id) {
            let _ = crate::ecs::lifecycle::remove_artifact_at(
                state,
                index,
                crate::ecs::lifecycle::ArtifactDestination::Cemetery,
                crate::ecs::lifecycle::ArtifactOrder::KeepOrder,
            );
        }
    }
    if at == geometry::aura_location(state, at.sq) {
        while let Some(index) = state.auras.iter().position(|aura| aura.sq_mask & bit(at.sq) != 0) {
            if crate::ecs::lifecycle::dispel_aura(state, index).is_err() { break; }
        }
    }
    if site && at.region == Region::Surface && state.sites[usize::from(at.sq)].is_some() {
        crate::effects::destroy_site::<TRACE>(state, at.sq, player, trace);
    }
}

/// Far East Assassin: the thrown artifact lands uncarried at the target and hurts it for its mana cost.
fn throw_artifact<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, source: &Unit, slot: usize, target: u16,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let (Some(artifact), Some(victim)) = (state.artifacts.get(slot).copied(), state.live_unit(target)) else { return };
    let cost = i16::from(artifact.card.def().cost.unwrap_or(0));
    let held = &mut state.artifacts[slot];
    held.carried_by = None;
    held.sq = victim.sq;
    held.region = victim.region;
    let ctx = EffectCtx {
        source_card: source.card,
        source_unit: Some(source.id),
        controller: player,
        sq: source.sq,
        region: source.region,
        target_unit: Some(target),
        target_sq: None,
    };
    crate::damage::scripted::start_effect::<TRACE, R>(
        state, ctx, [(target, cost)], crate::damage::scripted::Return::Settlement, registry, trace,
    );
}

// --- Movement tails ---

/// What a card does once its units have finished moving.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum AfterMove {
    Contact { source: u16, target: u16, mover: u16, effect: ContactEffect },
    Rolled { wheel: u16, left: u8 },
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
            Self::Contact { source, target, mover, effect } => {
                if outcome.entered(state, mover) {
                    on_contact(state, source, target, effect);
                }
            }
            Self::Rolled { wheel, left } => {
                if outcome.entered(state, wheel) {
                    strike_then_roll::<TRACE, R>(state, wheel, left, registry, trace);
                }
            }
        }
    }
}

// --- Genesis ---

pub(crate) fn encounter_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    let definition = ctx.source_card;
    let Some(rule) = definition.encounter_genesis() else {return false};
    let Some(source) = genesis_source::<TRACE>(state, ctx, trace) else { return true };
    let player = ctx.controller;
    match rule {
        Banish {..} => match exorcist_targets(state,source,definition).as_slice() {
            [] => {}
            [only] => banish_target(state, player, *only),
            _ => open(state, Prompt::Exorcist { player, source,definition }),
        },
        FightTwoEnemyMinions {diagonal} => start_imp::<TRACE, R>(diagonal,state,player,source,registry,trace),
    }
    true
}

pub(crate) fn travel_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(source) = genesis_source::<TRACE>(state, ctx, trace) else { return true };
    let player = ctx.controller;
    match ctx.source_card.genesis_program() {
        Some(Program::ForwardStrike { steps }) => roll::<TRACE, R>(state, source, *steps, registry, trace),
        Some(Program::Meet(rule)) => match contact_targets(state, player, source, rule).as_slice() {
            [] => {}
            [only] if !rule.optional => meet::<TRACE, R>(state, player, source, *only, rule, registry, trace),
            _ => open(state, Prompt::Contact { player, source, rule }),
        },
        _ => return false,
    }
    true
}

// --- Prompt plumbing ---

pub(crate) fn defer_entry(state: &mut GameState, batch: EntryBatch, arrival: Option<Arrival>) {
    EntryBatch::append_parent(&mut state.minion_flights.entry, Box::new((batch, arrival)));
}

pub(crate) fn cancel(state: &mut GameState) {
    state.minion_flights.prompt = None;
    state.minion_flights.eye = None;
    if let Some(entry) = state.minion_flights.entry.take() {
        entry.0.finish_canceled(state);
    }
}

pub(crate) fn resolve_encounter<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, payload: Prompt, action: Action, registry: &R, trace: &mut Vec<TraceHit>,
) {
    match (payload, action) {
        (Prompt::Exorcist { player, .. }, Action::ChooseEntity { entity_id: Some(id) }) => banish_target(state, player, id),
        (Prompt::ImpLocation { player, .. }, Action::ChooseDestination { dest }) => {
            pick_fighters::<TRACE, R>(state, player, dest, registry, trace);
        }
        (Prompt::Contact { player, source, rule }, Action::ChooseEntity { entity_id: Some(target) }) => {
            if contact_targets(state, player, source, rule).contains(&target) {
                meet::<TRACE, R>(state, player, source, target, rule, registry, trace);
            }
        }
        (Prompt::Contact { .. }, Action::ChooseEntity { entity_id: None }) => {}
        _ => unreachable!("validated encounter"),
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = state.minion_flights.prompt.as_ref().ok_or("no minion choice pending")?.payload();
    if let (Prompt::Haunt { player: actor, at, either_cemetery }, Action::ChooseCemeteryCard { card: Some(card) }) = (payload, action)
        && !haunt_cards(state, actor, at, either_cemetery).contains(&card)
    {
        return Err("unavailable cemetery summon");
    }
    AccessPrompt::complete(&mut state.minion_flights.prompt, player, action, "invalid minion choice")?;
    match (payload, action) {
        (Prompt::Exorcist { .. } | Prompt::ImpLocation { .. } | Prompt::Contact { .. }, _) =>
            resolve_encounter::<TRACE, R>(state, payload, action, registry, trace),
        (Prompt::ImpFighter { player, at, first: None }, Action::ChooseEntity { entity_id: Some(id) }) => {
            open(state, Prompt::ImpFighter { player, at, first: Some(id) });
        }
        (Prompt::ImpFighter { first: Some(first), .. }, Action::ChooseEntity { entity_id: Some(second) }) => {
            fight::<TRACE, R>(state, first, second, registry, trace);
        }
        (Prompt::Route { player, source, target, rule }, Action::MoveByPath { path, .. }) => {
            if contact_targets(state, player, source, rule).contains(&target)
                && flights(state, source, target).contains(&path)
            {
                let after = AfterMove::Contact { source, target, mover: source, effect: rule.then };
                follow_route::<TRACE, R>(state, player, source, path, true, after, registry, trace);
            }
        }
        (Prompt::Fly { player, source, target }, Action::MoveByPath { path, .. }) => {
            if let Some(dest) = unit_at(state, target) {
                fly(player, source, path, dest).run::<TRACE, R>(state, registry, trace);
            }
        }
        (Prompt::HotwheelStrike { source, left, .. }, Action::ChooseEntity { entity_id: Some(id) }) => {
            crate::damage::scripted::start_ability_strikes::<TRACE, R>(state, source, &[id], registry, trace);
            roll::<TRACE, R>(state, source, left - 1, registry, trace);
        }
        (Prompt::Haunt { player, at, .. }, Action::ChooseCemeteryCard { card: Some(card) }) => {
            haunt::<TRACE, R>(state, player, at, card, registry, trace);
        }
        (Prompt::Eye { .. }, Action::ChooseEntity { entity_id: Some(id) }) => {
            if let Some(volley) = state.minion_flights.eye.as_mut() {
                volley.groups.remove(0);
                if !volley.picks.contains(&id) {
                    volley.picks.push(id);
                }
            }
            volley_next::<TRACE, R>(state, registry, trace);
        }
        (Prompt::Snatch { source, .. }, Action::ChooseEntity { entity_id: Some(id) }) => snatch(state, source, id),
        (Prompt::Haunt { .. }, Action::ChooseCemeteryCard { card: None })
        | (Prompt::EdgeStep { .. }, Action::ChooseEntity { entity_id: None }) => {}
        (Prompt::EdgeStep { source, gain_stealth, .. }, Action::ChooseDestination { dest }) => {
            edge_hop::<TRACE, R>(gain_stealth, state, source, dest, registry, trace);
        }
        _ => unreachable!("validated minion choice"),
    }
    if state.minion_flights.prompt.is_none() {
        if let Some(entry) = state.minion_flights.entry.take() {
            let (batch, arrival) = *entry;
            batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
        } else if state.death_flow.is_none() && state.phase != Phase::Over {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn a_visible_neighbor_can_receive_a_ward_after_a_pull_instead_of_a_cocoon() {
    use crate::engine::{DeckSpec, create_game};
    use crate::state::Site;
    let card = |name| crate::cards::card_by_name(name).unwrap();
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game([deck(), deck()], 1);
    state.phase = Phase::Main;
    for sq in [6, 7] {
        state.sites[usize::from(sq)] = Some(Site::played(card("Valley"), 0, sq));
    }
    let source = crate::effects::summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let target = crate::effects::summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    use crate::generated_rule_permissions::selection::Selection::{Choose, Target};
    const RULE: Contact = Contact {
        select: Target(Participants::AdjacentMinion), travel: Travel::PullHere, optional: false, then: ContactEffect::GiveWard,
    };
    assert!(contact_targets(&state, 0, source, &RULE).contains(&target));
    let local = Contact { select: Choose(Participants::OtherHere), ..RULE };
    assert!(!contact_targets(&state, 0, source, &local).contains(&target));
    let free = Contact { select: Choose(Participants::AdjacentMinion), ..RULE };
    let i = state.unit_index(target).unwrap();
    state.units[i].stealth = true;
    assert!(!contact_targets(&state, 0, source, &RULE).contains(&target));
    assert!(contact_targets(&state, 0, source, &free).contains(&target));
    state.units[i].stealth = false;
    state.units[i].ward = true;
    meet::<false, _>(&mut state, 0, source, target, &RULE, &crate::effects::NoopRegistry, &mut vec![]);
    assert_eq!(state.units[i].sq, 7);
    assert!(!state.units[i].ward);
    meet::<false, _>(&mut state, 0, source, target, &RULE, &crate::effects::NoopRegistry, &mut vec![]);
    let unit = state.live_unit(target).unwrap();
    assert_eq!(unit.sq, 6);
    assert!(unit.ward && !unit.is_disabled());
}
