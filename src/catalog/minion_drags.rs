//! Minions: hooked drags, Genesis choices and unit abilities.
//!
//! Prompt choices reuse existing `Action` variants: `ChooseEntity { entity_id: Some(id) }` picks a
//! unit (or says yes) and `ChooseEntity { entity_id: None }` declines or picks the second mode.

use super::minion_genesis::genesis_source;
use crate::engine::SummonSource;
use smallvec::SmallVec;

use crate::generated_rule_permissions::EncounterRule as Rule;
use crate::cards::{CardId, CardType, Keywords};
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit, consume_ward};
use crate::engine::{Action, PromptReply, DeckChoice, check_state_based_with, CemeteryCard, WardBearer, Activation};
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::generated_cards::{BEAST_MINION_TYPE, MINION_TYPES, MORTAL_MINION_TYPE};
use crate::generated_rule_permissions::resolution::{Program, Reach, Timing, TurnAction};
use crate::grid::{Loc, Region, TerrainMasks, adjacent_area, adjacent_mask, bit, nearby_mask};
use crate::state::{GameState, Phase, PlayerId, Unit};
use crate::summon::reveal::Revealed;
use crate::summon::{AfterEntry, Arrival, EffectEntries, EffectEntry, EntryBatch, EntrySource, Placement};

type Entry = (EntryBatch, Option<Arrival>);

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// The entry batch waiting on `prompt`.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    entry: Vec<Entry>,
    /// Deaths of the last two turns: (turn, victim controller, killer).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    deaths: Vec<Death>,
    /// Sir Yvain and the Beast he chose: (Yvain, Beast).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    companions: Vec<(u16, u16)>,
    /// Thing in the Ice: (unit, controller turns left until the ice melts).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    ice: Vec<(u16, u8)>,
    /// Victims still waiting on Nightmare's push choice, last first.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    pushes: Vec<u16>,
    /// Scourge Zombies triggers waiting for a prompt: (controller, where the Mortal died, the Mortal).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    zombies: Vec<(PlayerId, Loc, u16, CardId)>,
    /// Successful re-entries subject to repeat-death banishment this turn.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    returned: Vec<u16>,
    /// Draws waiting for a deck choice.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    draws: Vec<PendingDraw>,
    /// Sir Perceval and the site the opponent chose for him. A zero timestamp denotes an unstamped setup site.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    quests: Vec<(u16, u8, u32)>,
    /// Held search window until the adjacent entry batch commits.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    deployment: Option<deployment::Deployment>,
    /// Ultimate Horror's dead Voidwalk minions still to place: (owner, card).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    horror: Vec<HorrorSearch>,
    /// Ghouls summoned by Those Who Linger, which carry a Deathrite.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    lingering: Vec<(u16, CardId)>,
    /// Sir Agravaine strikes owed once the attack that triggered them ends: (knight, enemy).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    strikes: Vec<(u16, u16)>,
    /// Siege Giants that already threw this turn: (giant, turn).
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    throws: Vec<(u16, u16)>,
    /// Monastery Gargoyles currently in their Monument form.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    monuments: Vec<u16>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        entry: Vec::new(),
        deaths: Vec::new(),
        companions: Vec::new(),
        ice: Vec::new(),
        pushes: Vec::new(),
        zombies: Vec::new(),
        returned: Vec::new(),
        draws: Vec::new(),
        quests: Vec::new(),
        deployment: None,
        horror: Vec::new(),
        lingering: Vec::new(),
        strikes: Vec::new(),
        throws: Vec::new(),
        monuments: Vec::new(),
    };
}

mod deployment;
pub(crate) use deployment::looked_deck;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct HorrorSearch {
    definition: CardId,
    player: PlayerId,
    source: Option<u16>,
    sq: u8,
    queue: Vec<(PlayerId, CardId)>,
}

/// A "draw a card" owed to `player`, and what follows it.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct PendingDraw {
    player: PlayerId,
    rule: DrawRule,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum DrawRule {
    Required,
    Optional,
    CatchUp(PlayerId),
    RepeatGenesis(u16),
    /// All killers share the ranking captured at the time of death.
    StrongestKill { victim: u16, candidates: Vec<u16>, draws: usize },
}

impl Effects {
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none() && self.entry.is_empty() && self.deaths.is_empty() && self.companions.is_empty()
            && self.ice.is_empty() && self.pushes.is_empty()
            && self.zombies.is_empty() && self.returned.is_empty()
            && self.draws.is_empty() && self.quests.is_empty()
            && self.deployment.is_none() && self.horror.is_empty() && self.lingering.is_empty()
            && self.strikes.is_empty() && self.throws.is_empty() && self.monuments.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Death {
    turn: u16,
    controller: PlayerId,
    killer: Option<u16>,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// One-shot Wizard: shoot a projectile (`Some`) or gain Spellcaster (`None`).
    Wizard { player: PlayerId, source: u16, damage:i16 },
    /// Nelly Longarms may submerge the unit she dragged here.
    Submerge { player: PlayerId, victim: u16 },
    SummonRevealed { player: PlayerId, source: u16, revealed: Revealed },
    /// Megalurker may drag one of the killers (`Some(killer)`) here.
    Lurker { player: PlayerId, source: u16 },
    /// The Lady of the Lake may bring a Mortal or artifact back from the cemetery.
    Lady { player: PlayerId, source: u16 },
    /// Sir Yvain chooses an allied Beast as his companion.
    Yvain { player: PlayerId, source: u16 },
    /// Wind Sylph may push one unit here one step.
    Sylph { player: PlayerId, source: u16, definition: CardId },
    /// Seraphim transfers a nearby Ward: first the `Ward` to take, then where to put it.
    Transfer { player: PlayerId, source: u16, from: Option<WardAt>, reach: Reach, sites: bool },
    /// Nightmare may push `victim` to an adjacent location or the void.
    Push { player: PlayerId, source: u16, victim: u16, allow_void: bool },
    /// Scourge Zombies may return from the cemetery to where `dead` died.
    Zombies { player: PlayerId, at: Loc, dead: u16, card: CardId },
    /// Choose a deck to draw a card from.
    Draw { player: PlayerId, repeat: Option<u16>, may: bool },
    /// The active player breaks a tie before the killer's controller draws.
    StrongestKill { player: PlayerId },
    /// The opponent chooses Sir Perceval's site.
    Perceval { player: PlayerId, source: u16 },
    /// Reserve spells for adjacent sites, then order the rest.
    Deploy { player: PlayerId },
    /// Ultimate Horror: pick a nearby site or void for the next dead Voidwalk minion.
    Horror { player: PlayerId },
    /// Monastery Gargoyle: Airborne (`Some`) or a Monument (`None`).
    FlightOrMonument { player: PlayerId, source: u16 },
}

/// A unit or a site square holding a Ward mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum WardAt {
    Unit(u16),
    Site(crate::ecs::site_genesis::Occurrence),
}

impl WardAt {
    fn bearer(self) -> WardBearer {
        match self {
            Self::Unit(id) => WardBearer::Unit(id),
            Self::Site(site) => WardBearer::Site(site.sq),
        }
    }
}

impl AccessPayload for Prompt {
    fn player(self) -> PlayerId {
        match self {
            Self::Wizard { player, .. }
            | Self::Submerge { player, .. }
            | Self::SummonRevealed { player, .. }
            | Self::Lurker { player, .. }
            | Self::Lady { player, .. }
            | Self::Yvain { player, .. }
            | Self::Sylph { player, .. }
            | Self::Transfer { player, .. }
            | Self::Push { player, .. }
            | Self::Zombies { player, .. }
            | Self::Draw { player, .. }
            | Self::StrongestKill { player }
            | Self::Perceval { player, .. }
            | Self::Deploy { player }
            | Self::Horror { player }
            | Self::FlightOrMonument { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if self.player() != player {
            return;
        }
        match self {
            Self::Wizard { source, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(source) });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Submerge { victim, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(victim) });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::SummonRevealed { source, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(source) });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Sylph { source, definition, .. } => {
                sylph_pushes(state, source, definition, &mut offer);
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Transfer { source, from, reach, sites, .. } => {
                for ward in ward_options(state, source, from, reach, sites) {
                    offer(Action::ChooseWard { bearer: Some(ward.bearer()) });
                }
                offer(Action::ChooseWard { bearer: None });
            }
            Self::StrongestKill { .. } => {
                let DrawRule::StrongestKill { candidates, .. } = &state.minion_drags.draws[0].rule
                    else { unreachable!("pending strongest kill") };
                for &unit_id in candidates {
                    offer(Action::ChooseUnit { unit_id });
                }
            }
            Self::Draw { player, may, .. } => {
                if may {
                    offer(Action::ChooseDeck { deck: None });
                }
                offer(Action::ChooseDeck { deck: Some(DeckChoice::Spellbook) });
                if !state.has_no_atlas(player) {
                    offer(Action::ChooseDeck { deck: Some(DeckChoice::Atlas) });
                }
            }
            Self::FlightOrMonument { source, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(source) });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Deploy { .. } => {
                if let Some(search) = &state.minion_drags.deployment {
                    search.actions(state, offer);
                }
            }
            Self::Horror { .. } => {
                if let Some(search) = state.minion_drags.horror.last()
                    && let Some(&(_, card)) = search.queue.first()
                {
                    for dest in horror_destinations(state, search.player, search.sq, card) {
                        offer(Action::ChooseDestination { dest });
                    }
                }
            }
            Self::Perceval { .. } => {
                for site in state.sites.iter().flatten() {
                    offer(Action::ChooseSquare { sq: Some(site.sq) });
                }
            }
            Self::Zombies { dead, .. } => {
                offer(Action::ChooseEntity { entity_id: Some(dead) });
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Push { player, victim, allow_void, .. } => {
                push_choices(state, player, victim, allow_void, &mut offer);
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Yvain { player, source } => {
                for beast in yvain_choices(state, player, source) {
                    offer(Action::ChooseEntity { entity_id: Some(beast) });
                }
            }
            Self::Lady { player, source } => {
                let owner = state.effective_cemetery_owner(player);
                for index in lady_choices(state, player, source) {
                    offer(Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
                }
                offer(Action::ChooseCemeteryCard { card: None });
            }
            Self::Lurker { source, .. } => {
                for killer in lurker_targets(state, source) {
                    offer(Action::ChooseEntity { entity_id: Some(killer) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.minion_drags.prompt = None;
    if let Some(search) = state.minion_drags.deployment.take() {
        search.cancel(state);
    }
    // The cemetery queue holds references only.
    state.minion_drags.horror.clear();
    while let Some(entry) = state.minion_drags.entry.pop() {
        entry.0.finish_canceled(state);
    }
}

pub(crate) fn defer_entry(state: &mut GameState, batch: EntryBatch, arrival: Option<Arrival>) {
    state.minion_drags.entry.push((batch, arrival));
}

pub(crate) fn take_entry(state: &mut GameState) -> Option<Box<Entry>> {
    state.minion_drags.entry.pop().map(Box::new)
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.minion_drags.prompt = Some(AccessPrompt::new(state, prompt));
}

fn open_if_target(state: &mut GameState, prompt: Prompt) -> bool {
    let Some(pending) = AccessPrompt::new_if(state, prompt, |choices| {
        choices.iter().any(|choice| !matches!(choice,
            Action::ChooseEntity { entity_id: None } | Action::ChooseWard { bearer: None }
        ))
    }) else { return false };
    state.minion_drags.prompt = Some(pending);
    true
}

// --- Genesis ---

fn active(unit:&Unit)->Option<Rule> {
    if unit.silenced || unit.is_disabled(){return None}
    unit.card.encounter_rule()
}

pub(crate) fn genesis<const TRACE:bool,R:ScriptRegistry>(
    state:&mut GameState,ctx:&EffectCtx,registry:&R,trace:&mut Vec<TraceHit>
)->bool{
    let Some(source)=genesis_source::<TRACE>(state,ctx,trace) else {return true};
    let player=ctx.controller;
    match ctx.source_card.encounter_rule(){
        Some(Rule::ShootOrGainSpellcaster{damage})=>open(state,Prompt::Wizard{player,source,damage}),
        Some(Rule::ConjureBrokenArtifact) => {
            crate::catalog::site_triggers::Recovery::Any.begin(state, ctx);
        }
        Some(Rule::PullAdjacentKiller)=>if !lurker_targets(state,source).is_empty(){open(state,Prompt::Lurker{player,source});},
        Some(Rule::QuestSite{opponent_chooses})=>{open_if_target(state,Prompt::Perceval{player:if opponent_chooses {1-player}else{player},source});}
        Some(Rule::RaiseNearbyVoidwalkers)=>ultimate_horror_search::<TRACE,R>(state,*ctx,registry,trace),
        Some(Rule::Frozen{turns})=>if let Some(index)=state.unit_index(source){
            state.units[index].disabled=true;
            state.minion_drags.ice.retain(|&(id,_)|id!=source);
            state.minion_drags.ice.push((source,turns));
            state.refresh_ongoing_effects();
        },
        Some(Rule::BeastCompanion{..})=>if !yvain_choices(state,player,source).is_empty(){open(state,Prompt::Yvain{player,source});},
        Some(Rule::RaiseMortalOrArtifactThenShuffleSelf)=>if !lady_choices(state,player,source).is_empty(){open(state,Prompt::Lady{player,source});},
        _=>return false
    }
    true
}

pub(crate) fn deploy_adjacent<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if genesis_source::<TRACE>(state, ctx, trace).is_none() {
        return true;
    }
    if let Some(Program::DeployAdjacent { top, eligible, .. }) = ctx.source_card.genesis_program() {
        deployment::begin::<TRACE, R>(state, *ctx, *top, eligible, registry, trace);
    }
    true
}

pub(crate) fn bind_on_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    _registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(source) = genesis_source::<TRACE>(state, ctx, trace) else { return true };
    if matches!(ctx.source_card.zone_plan(),Some(crate::generated_rule_permissions::ZonePlan::BindUntilSpellcaster {on_entry:true})) {
        crate::catalog::zone_choices::bind_until_released(state, source);
    }
    true
}

/// Run one forced step for `victim`, as `actor` pushes it.
fn push_one<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    actor: PlayerId,
    victim: u16,
    to: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if to.region == Region::Void {
        // The void is not a step the unit can take: it is placed there and banished unless it has Voidwalk.
        if state.live_unit(victim).is_some_and(|unit| !crate::movement::protected_from_forced_move(state, actor, &unit)) {
            crate::catalog::cage::land::<TRACE, R>(state, victim, to, None, registry, trace);
        }
        return;
    }
    let Some(leg) = Leg::along(state, victim, &[to]) else { return };
    ForcedMovement::new(actor, [leg], Tail::None).run::<TRACE, R>(state, registry, trace);
}

// --- Thing in the Ice ---

/// The ice protects its unit from Magic until it melts.
pub(crate) fn ice_protected(state: &GameState, unit: &Unit) -> bool {
    !state.minion_drags.ice.is_empty() && state.minion_drags.ice.iter().any(|&(id, _)| id == unit.id) && !unit.silenced
}

/// The printed magic protection ends with the ice.
pub(crate) fn ice_melted(state: &GameState, unit: &Unit) -> bool {
    matches!(active(unit), Some(Rule::Frozen { .. }))
        && !state.minion_drags.ice.iter().any(|&(id, _)| id == unit.id)
}

/// End phase step 3: effects that last for "your turn" end. Each of the controller's turns,
/// including the one the Thing entered in, melts one layer.
pub(crate) fn expire_end(state: &mut GameState) {
    if state.minion_drags.ice.is_empty() {
        return;
    }
    let active = state.active_player;
    let mut melted = SmallVec::<[u16; 2]>::new();
    for (id, left) in &mut state.minion_drags.ice {
        let Some(index) = state.realm.units.iter().position(|unit| unit.id == *id) else {
            *left = 0;
            continue;
        };
        if state.realm.units[index].controller == active {
            *left = left.saturating_sub(1);
            if *left == 0 {
                melted.push(*id);
            }
        }
    }
    state.minion_drags.ice.retain(|&(_, left)| left > 0);
    for id in melted {
        if let Some(index) = state.unit_index(id) {
            state.units[index].disabled = false;
        }
    }
    state.refresh_ongoing_effects();
}

// --- Wind Sylph ---

// Offer in square order. The walk rechecks borders and protection at execution.
// A push into the void is a placement, ordered after a same-region step.
fn push_destinations(unit: &Unit, terrain: TerrainMasks, allow_void: bool) -> impl Iterator<Item = Loc> {
    let adjacent = adjacent_mask(unit.sq, terrain.wrap) & !bit(unit.sq);
    let steps = terrain.locations(unit.region);
    let void = if allow_void { terrain.void } else { 0 };
    let region = unit.region;
    geometry::squares(adjacent & (steps | void)).flat_map(move |sq| {
        [
            (steps & bit(sq) != 0).then_some(Loc { sq, region }),
            (void & bit(sq) != 0).then_some(Loc { sq, region: Region::Void }),
        ].into_iter().flatten()
    })
}

/// (unit, destination) pairs: a unit sharing Wind Sylph's location pushed one step in its region.
fn sylph_pushes(state: &GameState, source: u16, definition: CardId, mut offer: impl FnMut(Action)) {
    let Some(&Program::MayPushHereAfterMagic { include_caster, allow_void }) = definition.after_magic_program() else { return };
    let Some(sylph) = state.live_unit(source) else { return };
    let terrain = state.terrain_masks();
    for unit in state.units.iter().filter(|unit| unit.is_alive() && unit.footprint.is_none()) {
        if (!include_caster && source == unit.id) || !geometry::units_share_location(state, &sylph, unit) {
            continue;
        }
        for to in push_destinations(unit, terrain, allow_void) {
            offer(Action::ChooseUnitStep { unit_id: unit.id, dest: to });
        }
    }
}

/// A unit's caster finished resolving a Magic spell.
pub(crate) fn after_cast(state: &mut GameState, caster: u16) {
    let Some(unit) = state.live_unit(caster) else { return };
    if unit.card.after_magic_program().is_some() && !unit.silenced && !unit.is_disabled()
        && state.minion_drags.prompt.is_none()
    {
        open_if_target(state, Prompt::Sylph { player: unit.controller, source: caster, definition: unit.card });
    }
}

// --- Seraphim ---

fn ward_options(
    state: &GameState, source: u16, from: Option<WardAt>, reach: Reach, sites: bool,
) -> SmallVec<[WardAt; 16]> {
    let mut out = SmallVec::new();
    let Some(actor) = state.live_unit(source) else { return out };
    let wrap = state.terrain_masks().wrap;
    let near = match reach {
        Reach::Nearby => nearby_mask(actor.sq, wrap),
        Reach::Adjacent => adjacent_area(actor.sq, wrap),
    };
    let taking = from.is_none();
    for unit in &state.units {
        if unit.is_alive() && (if taking { unit.ward } else { !unit.is_avatar && state.can_gain_ward(unit) })
            && unit.region == actor.region && geometry::occupied_squares(unit) & near != 0
            && from != Some(WardAt::Unit(unit.id))
        {
            out.push(WardAt::Unit(unit.id));
        }
    }
    if sites {
        for site in state.sites.iter().flatten() {
            if site.ward == taking && near & bit(site.sq) != 0 && from != Some(WardAt::Site((*site).into())) {
                out.push(WardAt::Site((*site).into()));
            }
        }
    }
    out
}

fn move_ward(state: &mut GameState, from: WardAt, to: WardAt) {
    match from {
        WardAt::Unit(id) => {
            if let Some(index) = state.unit_index(id) {
                state.units[index].ward = false;
            }
        }
        WardAt::Site(entry) => {
            if let Some(Some(site)) = state.sites.get_mut(usize::from(entry.sq)) {
                site.ward = false;
            }
        }
    }
    match to {
        WardAt::Unit(id) => crate::effects::grant_ward(state, id),
        WardAt::Site(entry) => {
            if let Some(Some(site)) = state.sites.get_mut(usize::from(entry.sq)) {
                site.ward = true;
            }
        }
    }
}

// --- Nightmare ---

/// An oversized unit is pushed as a whole, so every portion must be able to take the step.
fn push_options(state: &GameState, player: PlayerId, unit: &Unit, allow_void: bool) -> SmallVec<[Loc; 8]> {
    let terrain = state.terrain_masks();
    if unit.footprint.is_none() {
        return push_destinations(unit, terrain, allow_void).collect();
    }
    crate::movement::site_displacement::push_destinations(state, player, unit, terrain)
        .map(|sq| Loc { sq, region: unit.region })
        .collect()
}

fn push_choices(state: &GameState, player: PlayerId, victim: u16, allow_void: bool, mut offer: impl FnMut(Action)) {
    let Some(unit) = state.live_unit(victim) else { return };
    for dest in push_options(state, player, &unit, allow_void) {
        offer(Action::ChooseUnitStep { unit_id: victim, dest });
    }
}

/// Queue the next enemy minion at Nightmare's location that still has somewhere to be pushed.
fn next_push(state: &mut GameState, player: PlayerId, source: u16, allow_void: bool) {
    while let Some(victim) = state.minion_drags.pushes.pop() {
        let (Some(nightmare), Some(target)) = (state.live_unit(source), state.live_unit(victim)) else { continue };
        if target.controller != player && geometry::units_share_location(state, &nightmare, &target)
            && open_if_target(state, Prompt::Push { player, source, victim, allow_void })
        {
            return;
        }
    }
}

// --- Sir Yvain ---

fn yvain_choices(state: &GameState, player: PlayerId, source: u16) -> SmallVec<[u16; 8]> {
    state
        .units
        .iter()
        .filter(|unit| {
            unit.controller == player
                && unit.id != source
                && !unit.is_avatar
                && unit.is_alive()
                && state.belongs_to(unit, BEAST_MINION_TYPE)
        })
        .map(|unit| unit.id)
        .collect()
}

/// +2 power for Sir Yvain and his companion while they are adjacent to each other.
pub(crate) fn power_bonus(state: &GameState, unit: &Unit) -> i16 {
    if state.minion_drags.companions.is_empty() {
        return 0;
    }
    let wrap = state.terrain_masks().wrap;
    for &(yvain, beast) in &state.minion_drags.companions {
        if unit.id != yvain && unit.id != beast {
            continue;
        }
        let (Some(knight), Some(companion)) = (state.live_unit(yvain), state.live_unit(beast)) else { continue };
        let Some(Rule::BeastCompanion{adjacent_power})=active(&knight) else {continue};
        if geometry::occupied_squares(&companion) & adjacent_area(knight.sq, wrap) != 0
            && knight.region == companion.region
        {
            return adjacent_power;
        }
    }
    0
}

// --- The Lady of the Lake ---

/// Cemetery indices of the Mortals and artifacts the Lady can bring back to her location.
fn lady_choices(state: &GameState, player: PlayerId, source: u16) -> SmallVec<[usize; 8]> {
    let Some(lady) = state.live_unit(source) else { return SmallVec::new() };
    let at = here(&lady);
    let cemetery = state.controlled_cemetery(player);
    cemetery
        .iter()
        .enumerate()
        .filter(|&(index, &card)| {
            !cemetery[..index].contains(&card)
                && match card.def().card_type {
                    // An Automaton is a minion, so it's summoned like one.
                    CardType::Artifact if card.def().cast_type() == CardType::Minion => {
                        state.remaining_unit_slots() > 0 && crate::casting::minion::can_attempt_fixed_summon(state, card, at)
                    }
                    CardType::Artifact => state.remaining_artifact_slots() != 0,
                    CardType::Minion => {
                        MINION_TYPES[usize::from(card.0)] & MORTAL_MINION_TYPE != 0
                            && state.remaining_unit_slots() > 0
                            && crate::casting::minion::can_attempt_fixed_summon(state, card, at)
                    }
                    _ => false,
                }
        })
        .map(|(index, _)| index)
        .collect()
}

/// Entry splits the resolving ability. Finish the chosen card's Genesis
/// before trying to return the original source to its owner's spellbook.
fn lady_returns<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    source: u16,
    index: usize,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if !lady_choices(state, player, source).contains(&index) {
        return;
    }
    let Some(slot) = state.unit_index(source) else { return };
    let lady = state.units[slot];
    let at = here(&lady);
    let owner = state.effective_cemetery_owner(player);
    let card = state.players[usize::from(owner)].cemetery[index];
    let finish = AfterEntry::ShuffleIntoSpellbook(source);
    if card.def().cast_type() == CardType::Artifact {
        if crate::catalog::site_triggers::conjure_broken_artifact(state, player, owner, index, at) {
            finish.apply::<TRACE>(state, trace);
        }
    } else {
        let entry = crate::cemetery::entry(state, owner, index, player, at);
        EffectEntries::new(EntrySource::Effect(EffectCtx::from_unit(&lady)), [entry])
            .on_placement(Placement::ContinueGenesis(finish))
            .resume::<TRACE, R>(state, registry, trace);
    }
}

// --- Megalurker ---

/// A unit died. Megalurker reads this for "an ally died last turn" and "the killer".
pub(crate) fn on_unit_died(state: &mut GameState, dead: &Unit, killers: &[u16]) {
    let turn = state.turn;
    state.minion_drags.deaths.retain(|death| death.turn + 1 >= turn);
    let death = |killer| Death { turn, controller: dead.controller, killer };
    if killers.is_empty() {
        state.minion_drags.deaths.push(death(None));
    }
    state.minion_drags.deaths.extend(killers.iter().map(|&killer| death(Some(killer))));
    scourge_trigger(state, dead);
    strongest_kill(state, dead, killers);
}

// --- Draws with a choice of deck ---

pub(crate) fn optional_draw(state: &mut GameState, player: PlayerId) {
    queue_draw(state, PendingDraw { player, rule: DrawRule::Optional });
}

fn queue_draw(state: &mut GameState, draw: PendingDraw) {
    state.minion_drags.draws.push(draw);
    if state.minion_drags.prompt.is_none() {
        next_draw(state);
    }
}

fn next_draw(state: &mut GameState) {
    while let Some(pending) = state.minion_drags.draws.first() {
        if matches!(pending.rule, DrawRule::StrongestKill { .. }) {
            open(state, Prompt::StrongestKill { player: state.active_player });
            return;
        }
        let draw = state.minion_drags.draws.remove(0);
        if let DrawRule::CatchUp(drawer) = draw.rule {
            let hand = |player: PlayerId| state.players[usize::from(player)].hand.len();
            if hand(drawer) <= hand(draw.player) {
                continue;
            }
        }
        let may = matches!(draw.rule, DrawRule::Optional | DrawRule::CatchUp(_));
        let repeat = match draw.rule {
            DrawRule::RepeatGenesis(id) => Some(id),
            _ => None,
        };
        open(state, Prompt::Draw { player: draw.player, repeat, may });
        return;
    }
}

fn draw_chosen<const TRACE: bool>(
    state: &mut GameState,
    player: PlayerId,
    deck: DeckChoice,
    repeat: Option<u16>,
    trace: &mut Vec<TraceHit>,
) {
    crate::resolution::draw::cards::<TRACE>(state, player, deck, 1, trace);
    if let Some(id)=repeat && let Some(unit)=state.live_unit(id) && let Some(Rule::QuestSite{opponent_chooses})=active(&unit) {
        open_if_target(state,Prompt::Perceval{player:if opponent_chooses {1-player}else{player},source:id});
    }
}

/// A card was drawn by `drawer`. Each opposing Queen of Midland may draw back while the drawer
/// holds more cards.
pub(crate) fn after_draw(state: &mut GameState, drawer: PlayerId) {
    let queens: SmallVec<[PlayerId; 2]> = state
        .units
        .iter()
        .filter(|unit| {
            matches!(active(unit), Some(Rule::MayDrawWhenBehind))
                && unit.controller != drawer
                && unit.is_alive()
        })
        .map(|unit| unit.controller)
        .collect();
    for owner in queens {
        if state.players[usize::from(drawer)].hand.len() > state.players[usize::from(owner)].hand.len() {
            queue_draw(state, PendingDraw { player: owner, rule: DrawRule::CatchUp(drawer) });
        }
    }
}

/// Count each trigger, but compare the victim to its peers only once.
fn strongest_kill(state: &mut GameState, dead: &Unit, killers: &[u16]) {
    if dead.is_avatar {
        return;
    }
    let player = 1 - dead.controller;
    let draws = killers.iter()
        .filter_map(|&id| state.live_unit(id))
        .filter(|unit| unit.controller == player)
        .flat_map(|unit| crate::abilities_layer::trigger_sources(state, &unit))
        .filter(|card| matches!(card.encounter_rule(), Some(Rule::DrawOnStrongestKill)))
        .count();
    if draws == 0 {
        return;
    }
    let peers = state.units.iter().filter(|other| {
        other.id != dead.id && other.controller == dead.controller && other.is_alive()
    });
    let candidates = state.ranked_minions(
        crate::ecs::layers::PowerRank::Strongest, std::iter::once(dead).chain(peers),
    );
    if !candidates.contains(&dead.id) {
        return;
    }
    if candidates.len() == 1 {
        for _ in 0..draws {
            queue_draw(state, PendingDraw { player, rule: DrawRule::Required });
        }
    } else {
        queue_draw(state, PendingDraw {
            player,
            rule: DrawRule::StrongestKill { victim: dead.id, candidates: candidates.into_vec(), draws },
        });
    }
}

/// A unit was moved: Sir Perceval entering the site the opponent chose draws a card, then his
/// Genesis is reactivated.
pub(crate) fn on_unit_moved(state: &mut GameState, id: u16, from: Loc) {
    if state.minion_drags.quests.is_empty() {
        return;
    }
    let Some(unit) = state.live_unit(id) else { return };
    if unit.sq != from.sq
        && state.minion_drags.quests.iter().any(|&(knight, sq, entered)| {
            knight == id && state.sites[usize::from(unit.sq)].is_some_and(|site|
                site.entered_at == entered && (entered != 0 || sq == unit.sq))
        })
        && matches!(active(&unit),Some(Rule::QuestSite{..}))
    {
        queue_draw(state, PendingDraw { player: unit.controller, rule: DrawRule::RepeatGenesis(id) });
    }
}

// --- Scourge Zombies ---

/// Check the cemetery controlled by the dying unit’s controller.
fn scourge_trigger(state: &mut GameState, dead: &Unit) {
    if dead.is_avatar { return; }
    // Each copy in the cemetery has the ability.
    let copies: SmallVec<[CardId; 2]> = state.controlled_cemetery(dead.controller).iter().copied().filter(|card| {
        let Some(&Program::RiseOnAllyDeath { mortal_only, land_only, .. }) = card.ally_death_program() else { return false };
        (!mortal_only || state.belongs_to(dead, MORTAL_MINION_TYPE))
            && (!land_only || (dead.region == Region::Surface
                && state.sites.get(usize::from(dead.sq)).is_some_and(Option::is_some)
                && state.terrain_masks().water & bit(dead.sq) == 0))
    }).collect();
    if copies.is_empty() { return; }
    for card in copies {
        state.minion_drags.zombies.push((dead.controller, here(dead), dead.id, card));
    }
    if state.minion_drags.prompt.is_none() {
        next_zombie(state);
    }
}

fn next_zombie(state: &mut GameState) {
    while !state.minion_drags.zombies.is_empty() {
        let (player, at, dead, zombies) = state.minion_drags.zombies.remove(0);
        if state.controlled_cemetery(player).contains(&zombies)
            && state.remaining_unit_slots() > 0
            && crate::casting::minion::can_attempt_fixed_summon(state, zombies, at)
        {
            open(state, Prompt::Zombies { player, at, dead, card: zombies });
            return;
        }
    }
}

fn zombies_return<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    at: Loc,
    zombies: CardId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(index) = state.controlled_cemetery(player).iter().position(|&c| c == zombies) else { return };
    if state.remaining_unit_slots() == 0 || !crate::casting::minion::can_attempt_fixed_summon(state, zombies, at) { return; }
    let entry = crate::cemetery::controlled_entry(state, player, index, at);
    let ctx = EffectCtx {
        source_card: zombies,
        source_unit: None,
        controller: player,
        sq: at.sq,
        region: at.region,
        target_unit: None,
        target_sq: None,
    };
    let mut batch = EffectEntries::new(EntrySource::Effect(ctx), [entry]);
    if matches!(zombies.ally_death_program(), Some(Program::RiseOnAllyDeath { tapped: true, .. })) {
        batch = batch.on_placement(Placement::Tapped);
    }
    batch.resume::<TRACE, R>(state, registry, trace);
}

// --- Mordric Druids ---

/// `victim` lost `lost` life when the attack at `sq` went undefended: each of its nearby Mordric
/// Druids makes the attacker's controller lose as much.
pub(crate) fn undefended_life_lost(state: &mut GameState, victim: PlayerId, sq: u8, attacker: PlayerId, lost: i16) {
    if lost <= 0 {
        return;
    }
    let near = nearby_mask(sq, state.terrain_masks().wrap);
    let druids = state
        .units
        .iter()
        .filter(|unit| {
            matches!(active(unit), Some(Rule::MirrorUndefendedLoss))
                && unit.controller == victim
                && unit.region == Region::Surface
                && unit.is_alive()
                && geometry::occupied_squares(unit) & near != 0
        })
        .count();
    for _ in 0..druids {
        crate::effects::lose_avatar_life(state, attacker, lost);
    }
}

// --- Nosferatu ---

fn card_has_deathrite(card: CardId) -> bool {
    card.death_program().is_some()
}

pub(crate) fn has_deathrite(state: &GameState, unit: &Unit) -> bool {
    card_has_deathrite(unit.card) || state.minion_drags.lingering.iter().any(|&(id, _)| id == unit.id)
}

/// Where a player's Avatar started the game.
fn starting_square(player: PlayerId) -> u8 {
    if player == 0 { crate::grid::sq_of(2, 0) } else { crate::grid::sq_of(2, 3) }
}

/// Resolve the printed death instruction or a trigger granted on entry.
pub(crate) fn deathrite<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let lingering = ctx.source_unit.and_then(|id| state.minion_drags.lingering.iter().position(|&(host, _)| host == id));
    if !card_has_deathrite(ctx.source_card) && lingering.is_none() {
        return false;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Deathrite);
    let Some(id) = ctx.source_unit else { return true };
    if let Some(index) = lingering {
        let (_, token) = state.minion_drags.lingering.swap_remove(index);
        crate::effects::summon_token(state, token, ctx.controller, ctx.sq, ctx.region);
        return true;
    }
    let program = ctx.source_card.death_program();
    if let Some(Program::DeployAdjacent { top, eligible, .. }) = program {
        deployment::begin::<TRACE, R>(state, ctx, *top, eligible, registry, trace);
        return true;
    } else if let Some(&Program::FromCollectionOnDeath { summon, death_token }) = program {
        summon_with_death_token::<TRACE, R>(state, ctx, summon, death_token, registry, trace);
        return true;
    }
    let Some(index) = state.unit_index(id) else { return true };
    let Some(&Program::ReturnAtStart { underground, banish_on_repeat }) = program else { return false };
    if banish_on_repeat && state.minion_drags.returned.contains(&id) {
        let _ = crate::ecs::lifecycle::extract_unit_at(state, index, crate::ecs::lifecycle::UnitDestination::Banished);
        return true;
    }
    let dest = Loc {
        sq: starting_square(ctx.controller),
        region: if underground { Region::Underground } else { Region::Surface },
    };
    crate::summon::resummon::<TRACE, R>(
        state, ctx, index, dest, banish_on_repeat.then_some(Placement::TrackReturn), registry, trace,
    );
    true
}

pub(crate) fn track_return(state: &mut GameState, id: u16) {
    state.minion_drags.returned.push(id);
}

pub(crate) fn on_turn_start(state: &mut GameState) {
    state.minion_drags.returned.clear();
}

/// Killers of the allies that died last turn that stand on a site adjacent to Megalurker's.
fn lurker_targets(state: &GameState, source: u16) -> SmallVec<[u16; 4]> {
    let Some(lurker) = state.live_unit(source) else { return SmallVec::new() };
    let last = state.turn.saturating_sub(1);
    let adjacent = adjacent_area(lurker.sq, state.terrain_masks().wrap);
    let mut found: SmallVec<[u16; 4]> = SmallVec::new();
    for death in &state.minion_drags.deaths {
        if death.turn != last || death.controller != lurker.controller {
            continue;
        }
        let Some(killer) = death.killer.and_then(|id| state.live_unit(id)) else { continue };
        if killer.id != lurker.id
            && geometry::locations(state, &killer).any(|at| adjacent & bit(at.sq) != 0 && at.region != Region::Void)
            && !found.contains(&killer.id)
            && !crate::movement::protected_from_forced_move(state, lurker.controller, &killer)
        {
            found.push(killer.id);
        }
    }
    found
}

// --- Hook abilities (Pudge Butcher, Nelly Longarms) ---

fn drag_ability(unit: &Unit) -> Option<crate::catalog::forced_travel::Drag> {
    use crate::catalog::forced_travel::Drag;
    if unit.silenced || unit.is_disabled() { return None }
    let crate::generated_rule_permissions::ShotTrigger::DragOnHit {arrival} = unit.card.shot_trigger()? else {return None};
    Some(Drag::HitUnit(arrival))
}

// --- Abilities ---

fn summon_card(state: &GameState, player: PlayerId, hand_idx: usize) -> Option<CardId> {
    let hand = &state.players[usize::from(player)].hand;
    let &card = hand.get(hand_idx)?;
    (card.encounter_rule() == Some(Rule::SacrificeMortalToSummonFromHand)
        && !hand[..hand_idx].contains(&card)
        && state.remaining_unit_slots() > 0)
        .then_some(card)
}

fn can_sacrifice(state: &GameState, player: PlayerId, unit: &Unit, card: CardId) -> bool {
    unit.controller == player
        && !unit.is_avatar
        && unit.is_alive()
        && unit.footprint.is_none()
        && state.belongs_to(unit, MORTAL_MINION_TYPE)
        && crate::casting::minion::can_summon_at(state, player, card, here(unit))
}

/// Artifacts carried by a visible unit sharing `thief`'s location that the thief may take.
fn thief_targets(state: &GameState, thief: &Unit) -> SmallVec<[u16; 4]> {
    if !state.can_pay_tap_cost(thief) || !crate::actions::can_pick_up(state, thief) {
        return SmallVec::new();
    }
    state
        .artifacts
        .iter()
        .filter(|artifact| {
            !artifact.card.def().is_monument
                && !artifact.card.def().keywords.has(Keywords::AUTOMATON)
                && artifact.carried_by.and_then(|id| state.live_unit(id)).is_some_and(|carrier| {
                    carrier.id != thief.id
                        && geometry::units_share_location(state, thief, &carrier)
                        && state.can_see_unit(thief, &carrier)
                })
        })
        .map(|artifact| artifact.id)
        .collect()
}

/// Minions above or below an adjacent water site that Ormund Harpooneers can hit.
/// Their own site is adjacent too (Codex, Adjacent).
fn harpoon_targets(state: &GameState, harpooner: &Unit) -> SmallVec<[u16; 8]> {
    if !state.can_pay_tap_cost(harpooner) {
        return SmallVec::new();
    }
    let terrain = state.terrain_masks();
    let adjacent = adjacent_area(harpooner.sq, terrain.wrap) & terrain.water;
    state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && unit.is_alive()
                && unit.id != harpooner.id
                && geometry::locations(state, unit).any(|at| {
                    adjacent & bit(at.sq) != 0 && matches!(at.region, Region::Surface | Region::Underwater)
                })
                && state.can_see_unit(harpooner, unit)
        })
        .map(|unit| unit.id)
        .collect()
}

fn visit_unit_abilities(
    state: &GameState,
    player: PlayerId,
    unit: &Unit,
    mut offer: impl FnMut(Activation),
) {
    if unit.controller != player {
        return;
    }
    if drag_ability(unit).is_some() && state.can_pay_tap_cost(unit) {
        offer(Activation::LaunchProjectile);
    }
    match active(unit) {
        Some(Rule::StealWithoutBreakingStealth) => {
            for artifact_id in thief_targets(state, unit) {
                offer(Activation::StealArtifact { artifact_id });
            }
        }
        Some(Rule::ThrowWeakerAllyOnce) => {
            visit_throws(state, player, unit, |unit_id, sq| offer(Activation::ThrowUnit { unit_id, sq }));
        }
        Some(Rule::PullAcrossWater { .. }) => {
            for unit_id in harpoon_targets(state, unit) {
                offer(Activation::PullUnit { unit_id });
            }
        }
        _ => {}
    }
}

pub(crate) fn offer_abilities(state: &GameState, player: PlayerId, out: &mut Vec<Action>) {
    if state.active_player != player || state.phase != Phase::Main {
        return;
    }
    for unit in &state.units {
        visit_unit_abilities(state, player, unit, |ability| out.push(Action::activate(unit.id, ability)));
    }
    for hand_idx in 0..state.players[usize::from(player)].hand.len() {
        let Some(card) = summon_card(state, player, hand_idx) else { continue };
        for unit in &state.units {
            if can_sacrifice(state, player, unit, card) {
                out.push(Action::activate(unit.id, Activation::SacrificeToSummon { from: SummonSource::Hand, index: hand_idx }));
            }
        }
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
    if state.active_player != player || state.phase != Phase::Main {
        return Err("not your main phase");
    }
    let index = state.unit_index(source_id).ok_or("no unit")?;
    let unit = state.units[index];
    let legal = if let Activation::SacrificeToSummon { from: SummonSource::Hand, index: hand_idx } = ability {
        summon_card(state, player, hand_idx).is_some_and(|card| can_sacrifice(state, player, &unit, card))
    } else {
        let mut found = false;
        visit_unit_abilities(state, player, &unit, |candidate| found |= candidate == ability);
        found
    };
    if !legal {
        return Err("illegal ability");
    }
    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(source_id), None);
    match ability {
        Activation::LaunchProjectile => {
            let drag = drag_ability(&unit).ok_or("no drag ability")?;
            state.units[index].tapped = true;
            TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
            crate::combat::projectile::start_drag_shot(state, EffectCtx::from_unit(&unit), None, drag);
            crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
        }
        Activation::SacrificeToSummon { from: SummonSource::Hand, index: hand_idx } => {
            let card = state.players[usize::from(player)].remove_hand_card(hand_idx);
            TraceHit::record::<TRACE>(trace, card, player, HookKind::Activate);
            let at = here(&unit);
            crate::effects::sacrifice_minion(state, source_id);
            let entry = EffectEntry::new(state, crate::summon::Origin::Hand, card, player, player, at);
            EffectEntries::new(EntrySource::Effect(EffectCtx::from_unit(&unit)), [entry]).resume::<TRACE, R>(state, registry, trace);
        }
        Activation::StealArtifact { artifact_id: artifact } => {
            // Tapping does not break Stealth: the theft is not an interaction.
            state.units[index].tapped = true;
            TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
            let slot = state.artifacts.iter().position(|a| a.id == artifact).ok_or("no artifact")?;
            let carrier = state.artifacts[slot].carried_by.and_then(|id| state.unit_index(id)).ok_or("not carried")?;
            // A warded enemy absorbs the targeting instead.
            if state.units[carrier].controller != player && consume_ward(&mut state.units[carrier]) {
                return Ok(());
            }
            // An oversized unit can hold it at another of its locations. The thief takes it to its own.
            let item = &mut state.realm.artifacts[slot];
            item.carried_by = Some(source_id);
            (item.sq, item.region) = (unit.sq, unit.region);
            state.refresh_ongoing_effects();
        }
        Activation::ThrowUnit { unit_id: ally, sq } => {
            TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
            let region = state.unit_index(ally).map(|slot| state.units[slot].region).ok_or("no ally")?;
            let turn = state.turn;
            state.minion_drags.throws.retain(|&(_, when)| when == turn);
            state.minion_drags.throws.push((source_id, turn));
            crate::catalog::cage::land::<TRACE, R>(state, ally, Loc { sq, region }, None, registry, trace);
        }
        Activation::PullUnit { unit_id: victim } => {
            state.units[index].tapped = true;
            TraceHit::record::<TRACE>(trace, unit.card, player, HookKind::Activate);
            let slot = state.unit_index(victim).ok_or("no minion")?;
            if state.units[slot].controller != player && consume_ward(&mut state.units[slot]) {
                return Ok(());
            }
            let Some(Rule::PullAcrossWater{damage})=unit.card.encounter_rule() else {unreachable!()};
            use crate::damage::scripted::{self, Return};
            let ctx = EffectCtx { target_unit: Some(victim), ..EffectCtx::from_unit(&unit) };
            scripted::start_effect::<TRACE, R>(
                state, ctx, [(victim, damage)], Return::Pull(ctx), registry, trace,
            );
        }
        _ => unreachable!("checked ability"),
    }
    Ok(())
}

pub(crate) fn may_submerge(state: &mut GameState, player: PlayerId, victim: &Unit) {
    if crate::movement::subsurface::can_sink(state, player, victim) {
        open(state, Prompt::Submerge { player, victim: victim.id });
    }
}

// --- Prompt response ---

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = state.minion_drags.prompt.as_ref().ok_or("no minion choice pending")?.payload();
    if matches!(payload,Prompt::Horror{..}|Prompt::Perceval{..}|Prompt::Lady{..}) {
        let mut legal=false;
        payload.actions(state,player,|candidate| legal |= candidate==action);
        if !legal {return Err("invalid minion choice")}
    }
    AccessPrompt::complete(&mut state.minion_drags.prompt, player, action, "invalid minion choice")?;
    match (payload, action) {
        (Prompt::Wizard { player, source,damage }, Action::ChooseEntity { entity_id: Some(_) }) => {
            if let Some(wizard) = state.live_unit(source) {
                crate::combat::projectile::shoot_from_unit::<TRACE, R>(
                    state, player, &wizard, crate::combat::projectile::UnitShot::new(damage), registry, trace,
                );
            }
        }
        (Prompt::Wizard { source, .. }, Action::ChooseEntity { entity_id: None }) => {
            if let Some(index) = state.unit_index(source) {
                state.units[index].temp_keywords.0 |= Keywords::SPELLCASTER;
            }
        }
        (Prompt::Submerge { player, victim, .. }, Action::ChooseEntity { entity_id: Some(_) }) => {
            crate::movement::subsurface::sink_unit::<TRACE>(state, player, victim, trace);
        }
        (Prompt::Submerge { .. }, Action::ChooseEntity { entity_id: None }) => {}
        (Prompt::SummonRevealed { source, revealed, .. }, Action::ChooseEntity { entity_id: Some(_) }) => {
            if let Some(unit) = state.live_unit(source) && revealed.can_enter(state, &unit) {
                revealed.summon::<TRACE, R>(state, &unit, registry, trace);
            }
        }
        (Prompt::SummonRevealed { .. }, Action::ChooseEntity { entity_id: None }) => {}
        (Prompt::Yvain { source, .. }, Action::ChooseEntity { entity_id: Some(beast) }) => {
            state.minion_drags.companions.retain(|&(yvain, _)| yvain != source);
            state.minion_drags.companions.push((source, beast));
            state.refresh_ongoing_effects();
        }
        (Prompt::Yvain { .. }, _) => {}
        (Prompt::FlightOrMonument { source, .. }, Action::ChooseEntity { entity_id: choice }) => {
            if let Some(index) = state.unit_index(source) {
                state.minion_drags.monuments.retain(|&id| id != source);
                if choice.is_some() {
                    state.units[index].extra_keywords.0 |= Keywords::AIRBORNE;
                } else {
                    state.units[index].extra_keywords.0 &= !Keywords::AIRBORNE;
                    state.minion_drags.monuments.push(source);
                }
                state.refresh_ongoing_effects();
            }
        }
        (Prompt::Deploy { .. }, action) => {
            let search = state.minion_drags.deployment.take().expect("held search window");
            search.respond::<TRACE, R>(state, action, registry, trace);
        }
        (Prompt::Horror { .. }, Action::ChooseDestination { dest }) => {
            horror_summon::<TRACE, R>(state, dest, registry, trace);
            if state.phase!=Phase::Over && state.death_flow.is_none() && crate::ecs::interrupt::Window::pending(state).is_none() {
                advance_horror::<TRACE,R>(state,registry,trace);
            }
        }
        (Prompt::Horror { .. }, _) => {}
        (Prompt::StrongestKill { .. }, Action::ChooseUnit { unit_id }) => {
            let PendingDraw { player, rule } = state.minion_drags.draws.remove(0);
            if let DrawRule::StrongestKill { victim, draws, .. } = rule && unit_id == victim {
                let draw = PendingDraw { player, rule: DrawRule::Required };
                state.minion_drags.draws.splice(..0, std::iter::repeat_n(draw, draws));
            }
        }
        (Prompt::Draw { .. }, Action::ChooseDeck { deck: None }) => {}
        (Prompt::Draw { player, repeat, .. }, Action::ChooseDeck { deck: Some(deck) }) => {
            draw_chosen::<TRACE>(state, player, deck, repeat, trace);
        }
        (Prompt::Perceval { source, .. }, Action::ChooseSquare { sq: Some(sq) }) => {
            state.minion_drags.quests.retain(|&(knight, ..)| knight != source);
            if let Some(site)=state.sites[usize::from(sq)] {
                state.minion_drags.quests.push((source,sq,site.entered_at));
            }
        }
        (Prompt::Zombies { player, at, dead, card }, Action::ChooseEntity { entity_id: Some(id) }) if id == dead => {
            zombies_return::<TRACE, R>(state, player, at, card, registry, trace);
        }
        (Prompt::Zombies { .. }, _) => {}
        (Prompt::Sylph { player, source, definition }, Action::ChooseUnitStep { unit_id: victim, dest }) => {
            let mut valid = false;
            sylph_pushes(state, source, definition, |choice| valid |= action == choice);
            if valid {
                push_one::<TRACE, R>(state, player, victim, dest, registry, trace);
            }
        }
        (Prompt::Sylph { .. }, _) => {}
        (Prompt::Transfer { player, source, from, reach, sites }, Action::ChooseWard { bearer: Some(bearer) }) => {
            let selected = ward_options(state, source, from, reach, sites)
                .into_iter().find(|at| at.bearer() == bearer);
            if let Some(selected) = selected {
                if let Some(from) = from {
                    // A donor may have moved, lost Ward or left play during the second choice.
                    let donor = ward_options(state, source, None, reach, sites).into_iter().find(|candidate| {
                        match (from, candidate) {
                            (WardAt::Site(entry), WardAt::Site(current)) =>
                                state.sites[usize::from(current.sq)].is_some_and(|site| entry.matches(&site)),
                            _ => from == *candidate,
                        }
                    });
                    if let Some(donor) = donor {
                        move_ward(state, donor, selected);
                    }
                } else {
                    open(state, Prompt::Transfer { player, source, from: Some(selected), reach, sites });
                }
            }
        }
        (Prompt::Transfer { .. }, _) => {}
        (Prompt::Push { player, source, victim, allow_void }, Action::ChooseUnitStep { dest, .. }) => {
            if let (Some(actor), Some(target)) = (state.live_unit(source), state.live_unit(victim))
                && target.controller != player
                && geometry::units_share_location(state, &actor, &target)
                && push_options(state, player, &target, allow_void).contains(&dest)
            {
                push_one::<TRACE, R>(state, player, victim, dest, registry, trace);
            }
            next_push(state, player, source, allow_void);
        }
        (Prompt::Push { player, source, allow_void, .. }, _) => next_push(state, player, source, allow_void),
        (Prompt::Lady { player, source }, Action::ChooseCemeteryCard { card: Some(CemeteryCard { index, .. }) }) => {
            lady_returns::<TRACE, R>(state, player, source, index, registry, trace);
        }
        (Prompt::Lady { .. }, Action::ChooseCemeteryCard { card: None }) => {}
        (Prompt::Lurker { source, .. }, Action::ChooseEntity { entity_id: Some(killer) }) => {
            drag_killer::<TRACE, R>(state, source, killer, registry, trace);
        }
        (Prompt::Lurker { .. }, Action::ChooseEntity { entity_id: None }) => {}
        _ => unreachable!("validated minion choice"),
    }
    if state.minion_drags.prompt.is_none() {
        next_zombie(state);
    }
    if state.minion_drags.prompt.is_none() {
        next_draw(state);
    }
    if state.minion_drags.prompt.is_none() {
        if !state.minion_drags.entry.is_empty() {
            resume_entries::<TRACE, R>(state, registry, trace);
        } else if state.death_flow.is_none() && state.phase != Phase::Over && state.projectile.is_none() {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
    Ok(())
}

/// A Genesis may open another choice, including aiming a projectile and
/// selecting what it hits. Keep the site's arrival pending until it finishes.
fn resume_entries<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    while state.phase != Phase::Over && state.death_flow.is_none()
        && state.projectile.is_none() && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        let Some((batch, arrival)) = state.minion_drags.entry.pop() else { break };
        batch.after_genesis::<TRACE, R>(arrival, state, registry, trace);
    }
}

fn here(unit: &Unit) -> Loc {
    Loc { sq: unit.sq, region: unit.region }
}

/// Megalurker drags the killer here. An Avatar cannot leave the surface, so it stops at the
/// surface of this square.
fn drag_killer<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, source: u16, killer: u16, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let (Some(lurker), Some(victim)) = (state.live_unit(source), state.live_unit(killer)) else { return };
    if !lurker_targets(state, source).contains(&killer) {
        return;
    }
    let mut dest = here(&lurker);
    if victim.is_avatar {
        dest.region = Region::Surface;
    }
    if state.terrain_masks().locations(dest.region) & bit(dest.sq) == 0
        && !state.unit_keywords(&victim).has(Keywords::VOIDWALK)
    {
        return;
    }
    crate::catalog::cage::land::<TRACE, R>(state, killer, dest, None, registry, trace);
}

pub(crate) fn offer_revealed(state: &mut GameState, source: &Unit, revealed: Revealed) {
    open(state, Prompt::SummonRevealed { player: source.controller, source: source.id, revealed });
}

// --- Maze Minotaur ---

/// Enemy minions inside a Maze Minotaur's nine nearby locations cannot step out of them.
pub(crate) fn apply_movement_rules(state: &GameState, unit: &Unit, terrain: TerrainMasks, masks: &mut [u32; 4]) {
    if unit.is_avatar {
        return;
    }
    let wrap = state.edges_connected();
    for minotaur in state.units.iter().filter(|other| {
        other.controller != unit.controller
            && other.is_alive()
            && crate::abilities_layer::has_active_rule(state, other, |card| {
                matches!(card.encounter_rule(), Some(Rule::ConfineNearbyEnemies))
            })
            && geometry::in_proximity(state, other, unit, true)
    }) {
        // Only portions that start inside the maze are confined. Check each
        // moving portion's own step, including a change of depth at one site.
        let inside = |at: Loc| geometry::overlaps_area(state, minotaur, at, nearby_mask(at.sq, wrap));
        for region in [Region::Surface, Region::Underground, Region::Underwater, Region::Void] {
            let mask = &mut masks[region as usize];
            for sq in geometry::squares(*mask) {
                if geometry::translated_parts(unit, Loc { sq, region }, terrain)
                    .any(|(from, to)| inside(from) && !inside(to))
                {
                    *mask &= !bit(sq);
                }
            }
        }
    }
}

// --- Start of turn ---

fn at_turn(card: CardId, point: Timing) -> Option<TurnAction> {
    let rule = match point {
        Timing::Start => card.start_program(),
        Timing::End => card.end_program(),
        Timing::StartAndEnd => None,
    };
    match rule? {
        Program::OnTurn(when, action) if *when == point || *when == Timing::StartAndEnd => Some(*action),
        _ => None,
    }
}

pub(crate) fn is_start_card(card: CardId) -> bool {
    card.start_reveal().is_some() || at_turn(card, Timing::Start).is_some()
}

pub(crate) fn has_start_trigger(state: &GameState, unit: &Unit) -> bool {
    if let Some(rule) = unit.card.start_reveal() {
        return rule.available(state, unit);
    }
    match at_turn(unit.card, Timing::Start) {
        Some(TurnAction::PullAdjacentEnemies { require_submerged }) =>
            !pull_targets(state, unit, require_submerged).is_empty(),
        Some(_) => !unit.silenced && !unit.is_disabled(),
        None => false,
    }
}

/// Enemy minions atop sites adjacent to a submerged Angler.
fn pull_targets(state: &GameState, angler: &Unit, require_submerged: bool) -> SmallVec<[u16; 8]> {
    if (require_submerged && angler.region != Region::Underwater) || angler.footprint.is_some() {
        return SmallVec::new();
    }
    let adjacent = adjacent_mask(angler.sq, state.terrain_masks().wrap);
    state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && unit.is_alive()
                && unit.controller != angler.controller
                && unit.region == Region::Surface
                && unit.footprint.is_none()
                && bit(unit.sq) & adjacent != 0
        })
        .map(|unit| unit.id)
        .collect()
}

pub(crate) fn start_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(rule) = ctx.source_card.start_reveal() {
        rule.resolve::<TRACE, R>(state, ctx, HookKind::StartOfTurn, registry, trace);
        return;
    }
    if let Some(action) = at_turn(ctx.source_card, Timing::Start) {
        resolve_turn::<TRACE, R>(state, ctx, action, HookKind::StartOfTurn, registry, trace);
    }
}

pub(crate) fn has_end_trigger(card: CardId) -> bool {
    at_turn(card, Timing::End).is_some()
}

pub(crate) fn end_of_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, registry: &R, trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(action) = at_turn(ctx.source_card, Timing::End) else { return false };
    resolve_turn::<TRACE, R>(state, ctx, action, HookKind::EndOfTurn, registry, trace);
    true
}

fn resolve_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, ctx: &EffectCtx, action: TurnAction, hook: HookKind,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(unit) = ctx.source_unit.and_then(|id| state.live_unit(id)).filter(|unit| unit.card == ctx.source_card) else {
        return;
    };
    let player = ctx.controller;
    let source = unit.id;
    match action {
        TurnAction::ChooseFlightOrMonument => {
            if !unit.silenced && !unit.is_disabled() {
                TraceHit::record::<TRACE>(trace, ctx.source_card, player, hook);
                open(state, Prompt::FlightOrMonument { player, source });
            }
        }
        TurnAction::PullAdjacentEnemies { require_submerged } => {
            let victims = pull_targets(state, &unit, require_submerged);
            if victims.is_empty() { return }
            TraceHit::record::<TRACE>(trace, ctx.source_card, player, hook);
            let step = Loc { sq: unit.sq, region: Region::Surface };
            let legs = victims.iter().filter_map(|&id| Leg::along(state, id, &[step])).map(Leg::lure);
            ForcedMovement::new(player, legs, Tail::None).run::<TRACE, R>(state, registry, trace);
        }
        TurnAction::MayTransferWard { reach, include_sites: sites } => {
            if open_if_target(state, Prompt::Transfer { player, source, from: None, reach, sites }) {
                TraceHit::record::<TRACE>(trace, ctx.source_card, player, hook);
            }
        }
        TurnAction::MayPushEachEnemyHere { allow_void } => {
            let mut victims: Vec<u16> = state.units.iter().filter(|other| {
                !other.is_avatar && other.controller != unit.controller && other.is_alive()
                    && geometry::units_share_location(state, &unit, other)
            }).map(|other| other.id).collect();
            // The last one is pushed first.
            victims.sort_unstable_by(|a, b| b.cmp(a));
            if !victims.is_empty() {
                TraceHit::record::<TRACE>(trace, ctx.source_card, player, hook);
                state.minion_drags.pushes = victims;
                next_push(state, player, source, allow_void);
            }
        }
    }
}

// --- Witherwing Hero ---

/// Witherwing Heroes that may return the attacked ally `unit` to hand: active, here, and stronger.
pub(crate) fn witherwing_heroes<'a>(state: &'a GameState, unit: &'a Unit) -> impl Iterator<Item = u16> + 'a {
    let power = state.unit_power(unit);
    state
        .units
        .iter()
        .filter(move |hero| {
            let Some(&Program::MayReturnAttackedAllyHere { weaker_only, other }) = hero.card.ally_attacked_program() else { return false };
            !unit.is_avatar
                && !hero.silenced && !hero.is_disabled()
                && (!other || hero.id != unit.id)
                && hero.controller == unit.controller
                && hero.is_alive()
                && geometry::occupies(state, hero, Loc { sq: unit.sq, region: unit.region })
                && (!weaker_only || state.unit_power(hero) > power)
        })
        .map(|hero| hero.id)
}

// --- Those Who Linger ---

/// Apply only to the successful entry, before its Genesis and arrival reactions.
pub(crate) fn grant_death_token(state: &mut GameState, id: u16, token: CardId) {
    state.minion_drags.lingering.push((id, token));
}

fn summon_with_death_token<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    minion_card: CardId,
    token: CardId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let at = Loc { sq: ctx.sq, region: ctx.region };
    let collection = &mut state.players[usize::from(player)].collection;
    let Some(slot) = collection.iter().position(|&card| card == minion_card) else { return };
    if state.remaining_unit_slots() == 0 || !crate::casting::minion::can_attempt_fixed_summon(state, minion_card, at) {
        return;
    }
    state.players[usize::from(player)].collection.remove(slot);
    let entry = EffectEntry::new(state, crate::summon::Origin::Collection, minion_card, player, player, at);
    EffectEntries::new(EntrySource::Effect(ctx), [entry]).on_placement(Placement::DeathToken(token))
        .resume::<TRACE, R>(state, registry, trace);
}

// --- Ultimate Horror ---

/// Nearby sites and voids where `card` may be summoned.
fn horror_destinations(state: &GameState, player: PlayerId, sq: u8, card: CardId) -> SmallVec<[Loc; 18]> {
    let mut found: SmallVec<[Loc; 18]> = SmallVec::new();
    let terrain = state.terrain_masks();
    let near = nearby_mask(sq, terrain.wrap);
    let available = crate::casting::minion::effect_locations(state, player, card, &terrain);
    for square in geometry::squares(near) {
        for region in [Region::Surface, Region::Void] {
            let at = Loc { sq: square, region };
            if available[region as usize] & bit(square) != 0 {
                found.push(at);
            }
        }
    }
    found
}

fn ultimate_horror_search<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let player = ctx.controller;
    let mut queue = Vec::new();
    for owner in [player, 1 - player] {
        if crate::catalog::site_triggers::cemetery_protected_from_opponent(state, owner, player) {
            continue;
        }
        for &card in &state.players[usize::from(owner)].cemetery {
            let def = card.def();
            if def.cast_type() == CardType::Minion && Keywords(def.keywords.0).has(Keywords::VOIDWALK) {
                queue.push((owner, card));
            }
        }
    }
    state.minion_drags.horror.push(HorrorSearch { definition:ctx.source_card, player, source: ctx.source_unit, sq: ctx.sq, queue });
    advance_horror::<TRACE, R>(state, registry, trace);
}

fn advance_horror<const TRACE: bool, R: ScriptRegistry>(state: &mut GameState, _registry: &R, _trace: &mut Vec<TraceHit>) {
    loop {
        let Some(search) = state.minion_drags.horror.last() else { return };
        let Some(&(owner, card)) = search.queue.first() else {
            state.minion_drags.horror.pop();
            continue;
        };
        let alive = state.players[usize::from(owner)].cemetery.contains(&card);
        if !alive || crate::catalog::site_triggers::cemetery_protected_from_opponent(state,owner,search.player) || state.remaining_unit_slots() == 0 || horror_destinations(state, search.player, search.sq, card).is_empty() {
            state.minion_drags.horror.last_mut().expect("search").queue.remove(0);
            continue;
        }
        let player = search.player;
        open(state, Prompt::Horror { player });
        return;
    }
}

fn horror_summon<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    at: Loc,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(search) = state.minion_drags.horror.last_mut() else { return };
    let (player, source, sq,horror) = (search.player, search.source, search.sq,search.definition);
    let (owner, card) = search.queue.remove(0);
    let Some(index) = state.players[usize::from(owner)].cemetery.iter().position(|&dead| dead == card) else { return };
    if !crate::casting::minion::can_summon_at(state, player, card, at) {
        return;
    }
    let entry = crate::cemetery::entry(state, owner, index, player, at);
    let ctx = EffectCtx {
        source_card: horror,
        source_unit: source,
        controller: player,
        sq,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    };
    EffectEntries::new(EntrySource::Effect(ctx), [entry]).resume::<TRACE, R>(state, registry, trace);
}

// --- Sir Balin ---

/// `source` struck `target`: Sir Balin striking an Avatar destroys its site and burrows what else is there.
pub(crate) fn on_strike(state: &mut GameState, source: u16, target: u16) {
    let (Some(knight), Some(victim)) = (state.live_unit(source), state.live_unit(target)) else { return };
    if !matches!(active(&knight),Some(Rule::DestroySiteAndBurrowOnAvatarStrike)) || !victim.is_avatar {
        return;
    }
    let at = victim.sq;
    crate::effects::destroy_site::<false>(state, at, knight.controller, &mut Vec::new());
    let others: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar && unit.id != knight.id && unit.region == Region::Surface && geometry::occupies(state, unit, Loc { sq: at, region: Region::Surface })
        })
        .map(|unit| unit.id)
        .collect();
    for id in others {
        crate::effects::burrow_minion(state, knight.controller, id);
    }
    // What a burrowed minion carried went with it. The rest leaves its bearer behind.
    let burrows = state.terrain_masks().locations(Region::Underground) & bit(at) != 0;
    for slot in 0..state.artifacts.len() {
        let artifact = state.artifacts[slot];
        if burrows && artifact.sq == at && artifact.region == Region::Surface {
            crate::ecs::relocate::place_artifact(state, slot, Loc { sq: at, region: Region::Underground }, None);
        }
    }
    state.refresh_ongoing_effects();
}

// --- Sir Agravaine ---

/// `attacker` attacked the unit `target`: each other allied Sir Agravaine next to it owes a strike.
pub(crate) fn on_attack_declared(state: &mut GameState, attacker: u16, target: u16) {
    let (Some(attacker), Some(enemy)) = (state.live_unit(attacker), state.live_unit(target)) else { return };
    if enemy.controller == attacker.controller {
        return;
    }
    let knights: SmallVec<[u16; 2]> = state
        .units
        .iter()
        .filter(|knight| knight.id != attacker.id && knight.controller == attacker.controller)
        .flat_map(|knight| {
            crate::abilities_layer::trigger_sources(state, knight).into_iter()
                .filter(|card| matches!(card.encounter_rule(), Some(Rule::StrikeAfterAdjacentAttack)))
                .filter(|_| geometry::in_proximity(state, knight, &enemy, false))
                .map(|_| knight.id)
        })
        .collect();
    for knight in knights {
        state.minion_drags.strikes.push((knight, enemy.id));
    }
}

/// Pay the strikes owed by Sir Agravaine once the attack and its deaths have settled.
pub(crate) fn after_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if !state.minion_drags.entry.is_empty() {
        resume_entries::<TRACE, R>(state, registry, trace);
    }
    if !state.minion_drags.horror.is_empty() && state.phase!=Phase::Over
        && state.death_flow.is_none() && crate::ecs::interrupt::Window::pending(state).is_none() {
        advance_horror::<TRACE,R>(state,registry,trace);
    }
    while !state.minion_drags.strikes.is_empty()
        && state.phase != Phase::Over
        && state.death_flow.is_none()
        && state.battle.is_none()
        && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        let (knight, target) = state.minion_drags.strikes.remove(0);
        let (Some(knight), Some(enemy)) = (state.live_unit(knight), state.live_unit(target)) else { continue };
        if knight.is_disabled() || enemy.marked_for_death || !geometry::in_proximity(state, &knight, &enemy, false) {
            continue;
        }
        crate::damage::scripted::start_strike_keeping_stealth::<TRACE, R>(state, knight.id, enemy.id, registry, trace);
    }
}

/// Resolve continuous hand disclosure for both seats in one pass.
/// Overlapping sources grant the same permission only once.
pub(crate) fn public_hands_in_range(state: &GameState) -> [bool; 2] {
    let mut public = [false; 2];
    for source in &state.units {
        if source.silenced || source.is_disabled() || !source.card.reveals_hand_in_movement_range() {
            continue;
        }
        let enemy = 1 - source.controller;
        let revealed = &mut public[usize::from(enemy)];
        if !*revealed && let Some(avatar) = state.avatar_of(enemy) {
            *revealed = crate::combat::in_range_of_motion(state, source, here(avatar));
        }
    }
    public
}

// --- Siege Giant ---

/// (ally, landing square) pairs: a weaker ally here, Avatar included, may land on any nearby square that
/// can hold it in the region it is in.
fn visit_throws(state: &GameState, player: PlayerId, giant: &Unit, mut offer: impl FnMut(u16, u8)) {
    if giant.silenced
        || giant.is_disabled()
        || !giant.is_alive()
        || state.minion_drags.throws.contains(&(giant.id, state.turn))
    {
        return;
    }
    let terrain = state.terrain_masks();
    let power = state.unit_power(giant);
    let near = nearby_mask(giant.sq, terrain.wrap);
    for ally in &state.units {
        if ally.id == giant.id
            || ally.controller != player
            || !ally.is_alive()
            || ally.carried_by.is_some()
            || ally.cage().is_some()
            || state.unit_power(ally) >= power
            || !geometry::units_share_location(state, giant, ally)
            || crate::movement::protected_from_forced_move(state, player, ally)
        {
            continue;
        }
        for sq in geometry::squares(near & terrain.locations(ally.region)) {
            let to = Loc { sq, region: ally.region };
            if to != here(ally) && (ally.footprint.is_none() || geometry::legal_placement(state, ally, to, terrain)) {
                offer(ally.id, sq);
            }
        }
    }
}

// --- Monastery Gargoyle ---

/// Whether `unit` is a Monastery Gargoyle in its Monument form. Monuments cannot be carried.
pub(crate) fn monument_form(state: &GameState, unit: &Unit) -> bool {
    !state.minion_drags.monuments.is_empty() && state.minion_drags.monuments.contains(&unit.id) && !unit.silenced
}
