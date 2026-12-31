//! Sites, artifacts and Yog-Sothoth: permanents that need a mechanic of their own.

use super::selection::squares;
use crate::cards::CardId;
use crate::ecs::access::{AccessPayload, AccessPrompt};
use crate::ecs::geometry::{self, Footprint};
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply};
use crate::generated_rule_permissions::PermanentRule as Rule;
use crate::grid::{Loc, Region, adjacent_mask, bit, nearby_mask};
use crate::movement::MovePath;
use crate::movement::forced::{ForcedMovement, Leg, Tail};
use crate::state::{Artifact, GameState, PlayerId, Unit};
use smallvec::SmallVec;


/// Resolution state for this module's cards.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Effects {
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    pub(crate) prompt: Option<AccessPrompt<Prompt>>,
    /// Altars of Malachai already used, by square and entry stamp.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    altars_used: Vec<(u8, u32)>,
    /// Death blows held while the Altar offers are answered.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    held_blows: Option<HeldBlows>,
    /// Set while the held blows are applied, so they are not offered again.
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "std::ops::Not::not")
    )]
    applying_blows: bool,
    /// Koschei's Eggs holding a soul.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    souls: Vec<Soul>,
    /// Minions, whether they were tapped, and the False Idols near them, at the last look.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    tapped: Vec<(u16, bool, SmallVec<[u16; 2]>)>,
    /// False Idol draws of minions that tapped and left before the next look.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "SmallVec::is_empty"))]
    owed: SmallVec<[(PlayerId, usize); 2]>,
    /// Entities the Undertaker Engine has already moved in this resolution.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    toggled: Vec<u16>,
    /// Players who have summoned Sindbad.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    summoned: Vec<(PlayerId, CardId)>,
    /// Dying Sindbads that escape to their owner's spellbook.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Vec::is_empty"))]
    escaping: Vec<u16>,
}

impl Effects {
    pub(crate) const EMPTY: Self = Self {
        prompt: None,
        altars_used: Vec::new(),
        held_blows: None,
        applying_blows: false,
        souls: Vec::new(),
        tapped: Vec::new(),
        owed: SmallVec::new_const(),
        toggled: Vec::new(),
        summoned: Vec::new(),
        escaping: Vec::new(),
    };
}

/// An Avatar's soul hidden in a Koschei's Egg, with the player's turns spent so far.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Soul {
    artifact: u16,
    player: PlayerId,
    turns: u8,
}

impl Effects {
    #[cfg_attr(not(feature = "ecs-replay"), allow(dead_code))]
    pub(crate) fn is_empty(&self) -> bool {
        self.prompt.is_none()
            && self.altars_used.is_empty()
            && self.held_blows.is_none()
            && !self.applying_blows
            && self.souls.is_empty()
            && self.tapped.is_empty()
            && self.owed.is_empty()
            && self.toggled.is_empty()
            && self.summoned.is_empty()
            && self.escaping.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct HeldBlows {
    /// Death blows still to apply, one bit per player.
    blows: u8,
    /// Players already asked, one bit per player.
    asked: u8,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
pub(crate) enum Prompt {
    /// Pendulum of Peril: the turn's player picks the adjacent location (`ChooseSquare`).
    Pendulum { player: PlayerId, artifact: u16 },
    /// Altar of Malachai: sacrifice a minion (`ChooseEntity { Some }`) or decline (`None`).
    Altar { player: PlayerId },
    /// Undertaker Engine: toggle an entity (`ChooseEntity { Some(id) }`) or finish (`None`).
    Engine { player: PlayerId, sq: u8 },
    /// Pirates: choose the enemy site that gets the Treasure (`ChooseSquare`).
    Pirates { player: PlayerId, source: CardId },
    /// The opponent declares the complete path before the first step.
    Goblin { player: PlayerId, id: u16, path: MovePath, steps: u8 },
    /// Buried and Sunken Treasure: the opponent picks the allied site it lies under (`ChooseSquare`).
    Treasure { player: PlayerId, artifact: u16 },
}

impl AccessPayload for Prompt {
    fn source(self, state: &GameState) -> Option<CardId> {
        match self {
            Self::Pendulum { artifact, .. } | Self::Treasure { artifact, .. } => state
                .artifacts
                .iter()
                .find(|a| a.id == artifact)
                .map(|a| a.card),
            Self::Goblin { id, .. } => Some(state.units[state.unit_index(id)?].card),
            Self::Pirates { source, .. } => Some(source),
            _ => None,
        }
    }

    fn player(self) -> PlayerId {
        match self {
            Self::Pendulum { player, .. }
            | Self::Altar { player }
            | Self::Engine { player, .. }
            | Self::Pirates { player, .. }
            | Self::Goblin { player, .. }
            | Self::Treasure { player, .. } => player,
        }
    }

    fn actions(self, state: &GameState, player: PlayerId, mut offer: impl FnMut(Action)) {
        if player != self.player() {
            return;
        }
        match self {
            Self::Pendulum { artifact, .. } => {
                for sq in squares(pendulum_choices(state, artifact)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            Self::Altar { player } => {
                for id in altar_minions(state, player) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Engine { player, sq } => {
                for id in engine_candidates(state, player, sq) {
                    offer(Action::ChooseEntity { entity_id: Some(id) });
                }
                offer(Action::ChooseEntity { entity_id: None });
            }
            Self::Pirates { player, .. } => {
                for sq in squares(state.site_owner_mask(1 - player)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
            Self::Goblin { id, path, .. } => {
                crate::movement::granted_steps(state, id, path, |loc| {
                    offer(if loc.region == Region::Surface {
                        Action::ChooseSquare { sq: Some(loc.sq) }
                    } else {
                        Action::ChooseStep { dest: Some(loc) }
                    });
                });
            }
            Self::Treasure { artifact, .. } => {
                for sq in squares(treasure_choices(state, artifact)) {
                    offer(Action::ChooseSquare { sq: Some(sq) });
                }
            }
        }
    }
}

pub(crate) fn cancel(state: &mut GameState) {
    state.permanent_actions.prompt = None;
    state.permanent_actions.held_blows = None;
    state.permanent_actions.toggled.clear();
}

fn open(state: &mut GameState, prompt: Prompt) {
    state.permanent_actions.prompt = Some(AccessPrompt::new(state, prompt));
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let payload = AccessPrompt::take_reply(
        &mut state.permanent_actions.prompt,
        player,
        action,
        "no choice pending",
        "invalid choice",
    )?;
    match (payload, action) {
        (Prompt::Pendulum { artifact, .. }, Action::ChooseSquare { sq: Some(sq) }) => {
            pendulum_kill(state, artifact, Some(sq));
        }
        (Prompt::Altar { player }, Action::ChooseEntity { entity_id: source }) => {
            answer_altar::<TRACE, R>(state, player, source, registry, trace);
        }
        (Prompt::Engine { player, sq }, Action::ChooseEntity { entity_id: source }) => {
            answer_engine::<TRACE, R>(state, player, sq, source, registry, trace);
        }
        (Prompt::Pirates { player, .. }, Action::ChooseSquare { sq: Some(sq) }) => {
            crate::effects::conjure_treasure_at(state, player, sq, Region::Surface);
        }
        (Prompt::Goblin { id, path, steps, .. }, choice) => {
            let step = match choice {
                Action::ChooseSquare { sq: Some(sq) } => Loc { sq, region: Region::Surface },
                Action::ChooseStep { dest: Some(loc) } => loc,
                _ => unreachable!("validated step"),
            };
            let path = path.append(step).expect("granted steps fit one path");
            goblin_step::<TRACE, R>(state, player, id, path, steps, registry, trace);
        }
        (Prompt::Treasure { artifact, .. }, Action::ChooseSquare { sq: Some(sq) }) => {
            bury_treasure(state, artifact, sq);
        }
        _ => unreachable!("validated choice"),
    }
    Ok(())
}

// --- Yog-Sothoth ---

/// Yog-Sothoth's printed "Ignores the abilities of sites".
pub(crate) fn card_ignores_sites(card: CardId) -> bool {
    matches!(
        card.permanent_rule(),
        Some(Rule::OccupyAll {
            ignore_sites: true,
            ..
        })
    )
}

/// The printed ability is lost when the card is silenced. A disabled unit has none either.
pub(crate) fn ignores_sites(unit: &Unit) -> bool {
    card_ignores_sites(unit.card) && !unit.silenced && !unit.is_disabled()
}

/// "Occupies all locations safely" is a printed ability. The size is a characteristic, so a
/// silenced or disabled Yog-Sothoth keeps its footprint and is banished from the void.
pub(crate) fn occupies_safely(unit: &Unit) -> bool {
    unit.footprint == Some(Footprint::EveryLocation) && !unit.silenced && !unit.is_disabled()
}

/// "Is banished without five voids." A void is a square with no site, or The Void site.
pub(crate) fn banish_yog_without_voids(state: &mut GameState) {
    let terrain = state.terrain_masks();
    let voids = (terrain.void | terrain.void_overlap).count_ones();
    let doomed: Vec<u16> = state
        .units
        .iter()
        .filter(|unit| matches!(unit.card.permanent_rule(),Some(Rule::OccupyAll{minimum_voids,..}) if voids<minimum_voids) && !unit.silenced && !unit.is_disabled())
        .map(|unit| unit.id)
        .collect();
    for id in doomed {
        crate::effects::banish_minion(state, id, false);
    }
}

// --- Pendulum of Peril ---

pub(crate) fn has_end_trigger(card: CardId) -> bool {
    matches!(
        card.permanent_rule(),
        Some(Rule::KillHereAndAdjacent | Rule::HideSoul { .. })
    )
}

/// Adjacent locations in the Pendulum's region, other than its own.
fn pendulum_choices(state: &GameState, id: u16) -> u32 {
    let Some(artifact) = state.artifacts.iter().find(|artifact| artifact.id == id) else {
        return 0;
    };
    let terrain = state.terrain_masks();
    adjacent_mask(artifact.sq, terrain.wrap)
        & terrain.locations(artifact.region)
        & !bit(artifact.sq)
}

/// Kill every minion at the Pendulum's location and, when given, at the chosen adjacent one.
fn pendulum_kill(state: &mut GameState, artifact: u16, chosen: Option<u8>) {
    let Some(artifact) = state.artifacts.iter().find(|a| a.id == artifact).copied() else {
        return;
    };
    let here = Loc {
        sq: artifact.sq,
        region: artifact.region,
    };
    let there = chosen.map(|sq| Loc {
        sq,
        region: artifact.region,
    });
    let doomed: SmallVec<[u16; 8]> = state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && (geometry::occupies(state, unit, here)
                    || there.is_some_and(|at| geometry::occupies(state, unit, at)))
        })
        .map(|unit| unit.id)
        .collect();
    for id in doomed {
        crate::effects::kill_minion(state, id);
    }
}

/// "At the end of each player's turn". The turn's player chooses the second location.
pub(crate) fn end_of_turn<const TRACE: bool>(
    state: &mut GameState,
    artifact_id: u16,
    card: CardId,
    controller: PlayerId,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_end_trigger(card) {
        return false;
    }
    if !state
        .artifacts
        .iter()
        .any(|artifact| artifact.id == artifact_id)
    {
        return true;
    }
    if let Some(Rule::HideSoul { turns }) = card.permanent_rule() {
        egg_turn_ends::<TRACE>(state, artifact_id, card, turns, trace);
        return true;
    }
    TraceHit::record::<TRACE>(trace, card, controller, HookKind::EndOfTurn);
    let choices: SmallVec<[u8; 4]> = squares(pendulum_choices(state, artifact_id)).collect();
    match choices.as_slice() {
        [] => pendulum_kill(state, artifact_id, None),
        [only] => pendulum_kill(state, artifact_id, Some(*only)),
        _ => open(
            state,
            Prompt::Pendulum {
                player: state.active_player,
                artifact: artifact_id,
            },
        ),
    }
    true
}

// --- Undertaker Engine ---

fn terrain_allows(state: &GameState, region: Region, squares: u32) -> bool {
    squares & !state.terrain_masks().locations(region) == 0
}

/// Minions and loose artifacts at the Engine's site that can change between the surface and underground.
fn engine_candidates(state: &GameState, player: PlayerId, sq: u8) -> SmallVec<[u16; 8]> {
    let site = bit(sq);
    let mut out = SmallVec::<[u16; 8]>::new();
    for unit in state.units.iter().filter(|unit| {
        !unit.is_avatar
            && !unit.marked_for_death
            && unit.cage().is_none()
            && !state.permanent_actions.toggled.contains(&unit.id)
    }) {
        let squares = geometry::occupied_squares(unit);
        let across = match unit.region {
            Region::Surface => terrain_allows(state, Region::Underground, squares),
            Region::Underground => terrain_allows(state, Region::Surface, squares),
            _ => false,
        };
        if across
            && squares & site != 0
            && !crate::movement::protected_from_forced_move(state, player, unit)
        {
            out.push(unit.id);
        }
    }
    for artifact in state.artifacts.iter().filter(|artifact| {
        artifact.carried_by.is_none()
            && artifact.sq == sq
            && !state.permanent_actions.toggled.contains(&artifact.id)
    }) {
        let across = match artifact.region {
            Region::Surface => terrain_allows(state, Region::Underground, site),
            Region::Underground => true,
            _ => false,
        };
        if across {
            out.push(artifact.id);
        }
    }
    out
}

/// Undertaker Engine is an Automaton, so a minion. At the end of its controller's turn it offers
/// to burrow or unburrow things at its site.
pub(crate) fn has_unit_end_trigger(card: CardId) -> bool {
    card.permanent_rule() == Some(Rule::ToggleBurialHere)
}

pub(crate) fn unit_end_of_turn<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_unit_end_trigger(ctx.source_card) {
        return false;
    }
    state.permanent_actions.toggled.clear();
    if ctx.controller != state.active_player
        || engine_candidates(state, ctx.controller, ctx.sq).is_empty()
    {
        return true;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::EndOfTurn);
    open(
        state,
        Prompt::Engine {
            player: ctx.controller,
            sq: ctx.sq,
        },
    );
    true
}

fn answer_engine<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, sq: u8, choice: Option<u16>,
    registry: &R, trace: &mut Vec<TraceHit>,
) {
    let Some(id) = choice else {
        state.permanent_actions.toggled.clear();
        return;
    };
    state.permanent_actions.toggled.push(id);
    if let Some(slot) = state.unit_index(id) {
        let region = state.units[slot].region;
        if region == Region::Surface {
            crate::effects::burrow_minion(state, player, id);
        } else {
            return crate::movement::subsurface::Raise::Engine { unit: id }
                .at::<TRACE, R>(state, player, Loc { sq, region }, registry, trace);
        }
    } else if let Some(slot) = state
        .artifacts
        .iter()
        .position(|artifact| artifact.id == id)
    {
        let artifact = state.artifacts[slot];
        let region = if artifact.region == Region::Surface { Region::Underground } else { Region::Surface };
        crate::ecs::relocate::place_artifact(state, slot, Loc { sq: artifact.sq, region }, None);
        state.refresh_ongoing_effects();
    }
    continue_engine(state, player, sq);
}

pub(crate) fn continue_engine(state: &mut GameState, player: PlayerId, sq: u8) {
    if engine_candidates(state, player, sq).is_empty() {
        state.permanent_actions.toggled.clear();
    } else {
        open(state, Prompt::Engine { player, sq });
    }
}

// --- False Idol ---

fn is_false_idol(card: CardId) -> bool {
    matches!(
        card.permanent_rule(),
        Some(Rule::OpponentDrawsOnNearbyTap { .. })
    )
}

/// A minion can tap to attack or defend and die before the next look, so see its tap as it leaves.
pub(crate) fn note_tap_before_leaving(state: &mut GameState, index: usize) {
    let unit = state.units[index];
    if !unit.tapped {
        return;
    }
    let looked = state.permanent_actions.tapped.iter_mut().find(|(id, was_tapped, _)| *id == unit.id && !was_tapped);
    let Some((_, was_tapped, idols)) = looked else {
        return;
    };
    *was_tapped = true;
    let idols = std::mem::take(idols);
    let rules: SmallVec<[_; 2]> = state.artifacts.iter()
        .filter(|artifact| idols.contains(&artifact.id))
        .filter_map(|idol| idol.card.permanent_rule())
        .collect();
    for rule in rules {
        if let Rule::OpponentDrawsOnNearbyTap { spells } = rule {
            state.permanent_actions.owed.push((1 - unit.controller, spells));
        }
    }
}

/// "Whenever a nearby minion taps, its opponent draws a spell." Taps are found by comparing each
/// minion's tapped state with the last look, so a minion that enters tapped (FAQ) is not a tap.
pub(crate) fn after_action<const TRACE: bool>(state: &mut GameState, trace: &mut Vec<TraceHit>) {
    // Its draws must not cut in while another choice is waiting.
    if !state.has_pending_response() {
        surfaced_treasures::<TRACE>(state, trace);
    }
    if state.permanent_actions.owed.is_empty()
        && !state
            .artifacts
            .iter()
            .any(|artifact| is_false_idol(artifact.card))
    {
        state.permanent_actions.tapped.clear();
        return;
    }
    // Chains of Prometheus can tap another nearby minion as a draw resolves.
    // Take a new snapshot after each batch so that tap resolves before another
    // action. A draw waiting on a choice queues its remaining jobs itself.
    while state.phase != crate::state::Phase::Over
        && state.death_flow.is_none()
        && crate::ecs::interrupt::Window::pending(state).is_none()
    {
        let draws = idol_draws::<TRACE>(state, trace);
        if draws.is_empty() { break; }
        for (player, count) in draws {
            crate::resolution::draw::cards::<TRACE>(
                state,
                player,
                crate::engine::DeckChoice::Spellbook,
                count,
                trace,
            );
        }
    }
}

fn idol_draws<const TRACE: bool>(
    state: &mut GameState,
    trace: &mut Vec<TraceHit>,
) -> SmallVec<[(PlayerId, usize); 4]> {
    let before = std::mem::take(&mut state.permanent_actions.tapped);
    let wrap = state.edges_connected();
    let mut now: Vec<(u16, bool, SmallVec<[u16; 2]>)> = state
        .units
        .iter()
        .filter(|unit| !unit.is_avatar)
        .map(|unit| {
            let squares = geometry::occupied_squares(unit);
            let idols = state
                .artifacts
                .iter()
                .filter(|idol| {
                    is_false_idol(idol.card)
                        && !state.artifact_silenced_by_acid_rain(idol)
                        && idol.region == unit.region
                        && nearby_mask(idol.sq, wrap) & squares != 0
                })
                .map(|idol| idol.id)
                .collect();
            (unit.id, unit.tapped, idols)
        })
        .collect();
    let mut draws: SmallVec<[(PlayerId, usize); 4]> = std::mem::take(&mut state.permanent_actions.owed).into_iter().collect();
    now.sort_unstable_by_key(|(id, ..)| *id);
    for (id, tapped, _) in &now {
        // A minion taps to pay for its move, so what counts is where it was before the action.
        let Some((.., idols)) = before.iter().find(|(old, was_tapped, _)| *tapped && old == id && !was_tapped) else {
            continue;
        };
        let Some(unit) = state.unit_index(*id).map(|slot| state.units[slot]) else {
            continue;
        };
        for idol in state.artifacts.iter().filter(|artifact| idols.contains(&artifact.id)) {
            TraceHit::record::<TRACE>(trace, idol.card, idol.controller, HookKind::Activate);
            if let Some(Rule::OpponentDrawsOnNearbyTap { spells }) = idol.card.permanent_rule() {
                draws.push((1 - unit.controller, spells));
            }
        }
    }
    state.permanent_actions.tapped = now;
    draws
}

// --- Koschei's Egg ---

/// Genesis: an Avatar bearer hides its soul in the Egg.
fn egg_genesis<const TRACE: bool>(
    state: &mut GameState,
    ctx: &EffectCtx,
    trace: &mut Vec<TraceHit>,
) {
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    let avatar = state.players[usize::from(ctx.controller)].avatar_unit_id;
    let Some(egg) = state.artifacts.iter().find(|artifact| {
        artifact.card == ctx.source_card
            && artifact.carried_by == Some(avatar)
            && !state
                .permanent_actions
                .souls
                .iter()
                .any(|soul| soul.artifact == artifact.id)
    }) else {
        return;
    };
    let soul = Soul {
        artifact: egg.id,
        player: ctx.controller,
        turns: 0,
    };
    state.permanent_actions.souls.push(soul);
}

/// One of the owner's turns has passed. After the third, the soul's owner loses.
fn egg_turn_ends<const TRACE: bool>(
    state: &mut GameState,
    artifact_id: u16,
    card: CardId,
    limit: u8,
    trace: &mut Vec<TraceHit>,
) {
    let active = state.active_player;
    let Some(soul) = state
        .permanent_actions
        .souls
        .iter_mut()
        .find(|soul| soul.artifact == artifact_id)
    else {
        return;
    };
    if soul.player != active {
        return;
    }
    soul.turns += 1;
    let (player, turns) = (soul.player, soul.turns);
    TraceHit::record::<TRACE>(trace, card, player, HookKind::EndOfTurn);
    if turns >= limit {
        lose(state, player);
    }
}

pub(crate) fn lose(state: &mut GameState, player: PlayerId) {
    if state.phase != crate::state::Phase::Over {
        state.phase = crate::state::Phase::Over;
        state.winner = Some(1 - player);
    }
}

/// "If the Egg leaves the realm, you lose."
pub(crate) fn artifact_left(state: &mut GameState, artifact: &Artifact) {
    if state.permanent_actions.souls.is_empty() {
        return;
    }
    let Some(slot) = state
        .permanent_actions
        .souls
        .iter()
        .position(|soul| soul.artifact == artifact.id)
    else {
        return;
    };
    let soul = state.permanent_actions.souls.remove(slot);
    lose(state, soul.player);
}

fn soul_bits(state: &GameState) -> u8 {
    state
        .permanent_actions
        .souls
        .iter()
        .fold(0, |bits, soul| bits | (1 << soul.player))
}

// --- The Geistwood ---

/// The victim has a printed Genesis, keeps its abilities, and was on an active Geistwood.
pub(crate) fn geistwood_site(state: &GameState, victim: &Unit) -> Option<crate::state::Site> {
    if victim.is_avatar || victim.silenced || victim.is_disabled() || !victim.card.has_standalone_genesis()
    {
        return None;
    }
    state.sites.iter().flatten().copied().find(|site| {
        let Some(crate::generated_rule_permissions::Mortality::GenesisAlsoDeathrite {include_depths})=site.card.mortality() else {return false};
        crate::catalog::sites_auras::site_active(state, site)
            && geometry::locations(state, victim)
                .any(|at| at.sq == site.sq && at.region != Region::Void && (include_depths || at.region==Region::Surface))
    })
}

/// Resolve the dying minion's Genesis as a Deathrite.
pub(crate) fn fire_genesis_as_deathrite<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    victim: Unit,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let ctx = EffectCtx {
        source_card: victim.card,
        source_unit: Some(victim.id),
        controller: victim.controller,
        sq: victim.sq,
        region: victim.region,
        target_unit: None,
        target_sq: None,
    };
    crate::engine::fire_genesis::<TRACE, R>(state, &ctx, registry, trace);
}

// --- Conjuring broken artifacts ---

/// Dwarven Forge: either player may conjure Weapons and Armor at an active Forge.
pub(crate) fn forge_sites(state: &GameState, card: CardId) -> u32 {
    if !card.is_weapon_or_armor() {
        return 0;
    }
    state
        .sites
        .iter()
        .flatten()
        .filter(|site| {
            matches!(
                site.card.permanent_rule(),
                Some(Rule::OpenArmsMarket { .. })
            ) && crate::catalog::sites_auras::site_active(state, site)
        })
        .fold(0, |mask, site| mask | bit(site.sq))
}

/// Dwarven Forge: a Weapon or Armor conjured at the Forge costs one less.
pub(crate) fn forge_discount(state: &GameState, card: CardId, sq: u8, region: Region) -> u16 {
    if region != Region::Surface || forge_sites(state, card) & bit(sq) == 0 {
        return 0;
    }
    match state.sites[sq as usize].and_then(|site| site.card.permanent_rule()) {
        Some(Rule::OpenArmsMarket { discount }) => discount,
        _ => 0,
    }
}

/// Genesis: an Avatar bearer hides its soul in the Egg.
pub(crate) fn genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    let Some(rule) = ctx.source_card.permanent_rule() else {
        return false;
    };
    if let Rule::HideSoul { .. } = rule {
        egg_genesis::<TRACE>(state, ctx, trace);
        return true;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Genesis);
    match rule {
        Rule::ConjureTreasureOnEnemySite => {
            let enemy = state.site_owner_mask(1 - ctx.controller);
            match enemy.count_ones() {
                0 => {}
                1 => crate::effects::conjure_treasure_at(
                    state,
                    ctx.controller,
                    enemy.trailing_zeros() as u8,
                    Region::Surface,
                ),
                _ => open(
                    state,
                    Prompt::Pirates {
                        player: ctx.controller,
                        source: ctx.source_card,
                    },
                ),
            }
        }
        Rule::OpponentStepsLeavingTreasure { steps } => {
            if let Some(id) = ctx.source_unit {
                goblin_step::<TRACE, R>(
                    state, 1 - ctx.controller, id, MovePath::default(), steps, registry, trace,
                );
            }
        }
        Rule::TreasureOnResummon { count, .. } => {
            let before = state
                .permanent_actions
                .summoned
                .contains(&(ctx.controller, ctx.source_card));
            if !before {
                state
                    .permanent_actions
                    .summoned
                    .push((ctx.controller, ctx.source_card));
            }
            if before {
                for _ in 0..count {
                    crate::effects::conjure_treasure_at(state, ctx.controller, ctx.sq, ctx.region);
                }
            }
        }
        Rule::ConjureBrokenArms => {
            crate::catalog::site_triggers::Recovery::Arms.begin(state, ctx);
        }
        _ => unreachable!("non-Genesis permanent"),
    }
    true
}

// --- Loot Goblin ---

/// Genesis grants one walk. A dead end commits the available prefix.
/// No step, treasure or arrival trigger resolves during declaration.
fn goblin_step<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    id: u16,
    path: MovePath,
    steps: u8,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if path.len() < usize::from(steps) {
        let prompt = Prompt::Goblin { player, id, path, steps };
        if let Some(choice) = AccessPrompt::new_if(state, prompt, |offers| !offers.is_empty()) {
            state.permanent_actions.prompt = Some(choice);
            return;
        }
    }
    if let Some(dest) = path.destination() {
        let leg = Leg { id, path: Some(path), dest, own_step: true };
        ForcedMovement::new(1 - player, [leg], Tail::None)
            .leaving(crate::generated_rule_permissions::TREASURE_TOKEN)
            .run::<TRACE, R>(state, registry, trace);
    }
}

// --- Buried Treasure and Sunken Treasure ---

pub(crate) fn is_treasure_card(card: CardId) -> bool {
    matches!(card.permanent_rule(), Some(Rule::OpponentBuries { .. }))
}

pub(crate) fn treasure_region(card: CardId) -> Region {
    if matches!(
        card.permanent_rule(),
        Some(Rule::OpponentBuries { water: true, .. })
    ) {
        Region::Underwater
    } else {
        Region::Underground
    }
}

/// Sites of the right terrain the caster controls: land for Buried Treasure, water for Sunken Treasure.
pub(crate) fn treasure_sites(state: &GameState, caster: PlayerId, card: CardId) -> u32 {
    let terrain = state.terrain_masks();
    let kind = if treasure_region(card) == Region::Underwater {
        terrain.water
    } else {
        terrain.land
    };
    state.site_owner_mask(caster) & kind
}

/// The one site cast offers stand for. The opponent picks the real one when the Treasure enters.
pub(crate) fn treasure_cast_site(state: &GameState, caster: PlayerId, card: CardId) -> Option<u8> {
    squares(treasure_sites(state, caster, card)).next()
}

fn treasure_choices(state: &GameState, artifact: u16) -> u32 {
    state
        .artifacts
        .iter()
        .find(|a| a.id == artifact)
        .map_or(0, |a| treasure_sites(state, a.controller, a.card))
}

/// An entering Treasure lies under a site of the opponent's choice.
pub(crate) fn treasure_entered(state: &mut GameState, id: u16) {
    let Some(artifact) = state.artifacts.iter().find(|a| a.id == id).copied() else {
        return;
    };
    if !is_treasure_card(artifact.card) || artifact.carried_by.is_some() {
        return;
    }
    let choices = treasure_choices(state, id);
    match choices.count_ones() {
        0 => {}
        1 => bury_treasure(state, id, choices.trailing_zeros() as u8),
        _ => open(
            state,
            Prompt::Treasure {
                player: 1 - artifact.controller,
                artifact: id,
            },
        ),
    }
}

fn bury_treasure(state: &mut GameState, id: u16, sq: u8) {
    let Some(slot) = state.artifacts.iter().position(|a| a.id == id) else {
        return;
    };
    state.artifacts[slot].sq = sq;
    state.artifacts[slot].region = treasure_region(state.artifacts[slot].card);
    state.refresh_ongoing_effects();
}

/// A Treasure carried to the surface is sacrificed at once and its controller draws two cards.
pub(crate) fn surfaced_treasures<const TRACE: bool>(
    state: &mut GameState,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == crate::state::Phase::Over || state.death_flow.is_some() {
        return;
    }
    let mut surfaced: SmallVec<[(bool, u16); 4]> = state
        .artifacts
        .iter()
        .filter(|a| {
            is_treasure_card(a.card) && a.carried_by.is_some() && a.region == Region::Surface
                && !state.artifact_silenced_by_acid_rain(a)
        })
        .map(|a| (state.artifact_controller(a) == Some(state.active_player), a.id))
        .collect();
    // The non-active player's triggers resolve first.
    surfaced.sort_unstable();
    for (_, id) in surfaced {
        let Some(slot) = state.artifacts.iter().position(|a| a.id == id) else {
            continue;
        };
        let artifact = state.artifacts[slot];
        let Some(controller) = state.artifact_controller(&artifact) else {
            continue;
        };
        TraceHit::record::<TRACE>(trace, artifact.card, controller, HookKind::Activate);
        let _ = crate::ecs::lifecycle::remove_artifact_at(
            state,
            slot,
            crate::ecs::lifecycle::ArtifactDestination::Cemetery,
            crate::ecs::lifecycle::ArtifactOrder::KeepOrder,
        );
        let Some(Rule::OpponentBuries { draw, .. }) = artifact.card.permanent_rule() else {
            unreachable!()
        };
        crate::resolution::declared_draw::start(
            state,
            controller,
            artifact.card,
            draw,
            crate::resolution::declared_draw::Completion::Resume,
        );
    }
}

// --- Sindbad ---

pub(crate) fn has_deathrite(card: CardId) -> bool {
    matches!(
        card.permanent_rule(),
        Some(Rule::TreasureOnResummon {
            escape_on_death: true,
            ..
        })
    )
}

/// Sindbad's Deathrite: he escapes to his owner's spellbook when the death settles.
pub(crate) fn deathrite<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if !has_deathrite(ctx.source_card) {
        return false;
    }
    TraceHit::record::<TRACE>(trace, ctx.source_card, ctx.controller, HookKind::Deathrite);
    if let Some(id) = ctx.source_unit {
        state.permanent_actions.escaping.push(id);
    }
    true
}

/// A settled death whose card escapes to the owner's spellbook, shuffled in.
pub(crate) fn escapes_to_spellbook(world: &mut GameState, unit: &Unit, card: CardId) -> bool {
    let Some(at) = world
        .permanent_actions
        .escaping
        .iter()
        .position(|&id| id == unit.id)
    else {
        return false;
    };
    world.permanent_actions.escaping.swap_remove(at);
    let seat = &mut world.players[usize::from(unit.owner)];
    seat.spellbook.insert(0, card);
    seat.forget_spellbook_order();
    let mut book = std::mem::take(&mut world.players[usize::from(unit.owner)].spellbook);
    world.shuffle(book.as_mut_slice());
    world.players[usize::from(unit.owner)].spellbook = book;
    true
}

// --- Altar of Malachai ---

fn altar_sites(state: &GameState, player: PlayerId) -> impl Iterator<Item = (u8, u32)> + '_ {
    state.sites.iter().flatten().filter_map(move |site| {
        (site.card.permanent_rule() == Some(Rule::SacrificeAtSiteInsteadOfDeathOnce)
            && site.controller == player
            && crate::catalog::sites_auras::site_active(state, site)
            && !state.permanent_actions.altars_used.iter()
                .any(|&(sq, entered)| entered == site.entered_at && (entered != 0 || sq == site.sq)))
        .then_some((site.sq, site.entered_at))
    })
}

/// Minions the player controls on the surface of an unused Altar.
fn altar_minions(state: &GameState, player: PlayerId) -> SmallVec<[u16; 8]> {
    let altars: SmallVec<[u8; 2]> = altar_sites(state, player).map(|(sq, _)| sq).collect();
    state
        .units
        .iter()
        .filter(|unit| {
            !unit.is_avatar
                && unit.controller == player
                && !unit.marked_for_death
                && altars.iter().any(|&sq| {
                    geometry::occupies(
                        state,
                        unit,
                        Loc {
                            sq,
                            region: Region::Surface,
                        },
                    )
                })
        })
        .map(|unit| unit.id)
        .collect()
}

/// A death blow is about to end the game. A player with an unused Altar and a minion on it
/// may sacrifice that minion instead. Returns the blows to apply now.
pub(crate) fn intercept_death_blows(state: &mut GameState, blows: u8) -> u8 {
    let effects = &mut state.permanent_actions;
    if blows == 0 || std::mem::take(&mut effects.applying_blows) {
        return blows;
    }
    let blows = blows & !soul_bits(state);
    if blows == 0 {
        return 0;
    }
    let effects = &mut state.permanent_actions;
    if effects.held_blows.is_some() {
        return 0;
    }
    state.permanent_actions.held_blows = Some(HeldBlows { blows, asked: 0 });
    if ask_next_altar(state) {
        0
    } else {
        state
            .permanent_actions
            .held_blows
            .take()
            .map_or(blows, |held| held.blows)
    }
}

/// Open the offer for the next player with a blow and an Altar option. Returns whether one opened.
fn ask_next_altar(state: &mut GameState) -> bool {
    let Some(held) = state.permanent_actions.held_blows else {
        return false;
    };
    for player in 0..2u8 {
        let bit = 1 << player;
        if held.blows & bit != 0
            && held.asked & bit == 0
            && !altar_minions(state, player).is_empty()
        {
            if let Some(held) = state.permanent_actions.held_blows.as_mut() {
                held.asked |= bit;
            }
            open(state, Prompt::Altar { player });
            return true;
        }
    }
    false
}

fn answer_altar<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    victim: Option<u16>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if let Some(victim) = victim.filter(|id| altar_minions(state, player).contains(id)) {
        let victim_unit = state.units[state.unit_index(victim).expect("offered minion")];
        let stamp = altar_sites(state, player).find(|&(sq, _)| {
            geometry::occupies(
                state,
                &victim_unit,
                Loc {
                    sq,
                    region: Region::Surface,
                },
            )
        });
        if let Some(stamp) = stamp {
            state.permanent_actions.altars_used.push(stamp);
        }
        crate::effects::sacrifice_minion(state, victim);
        if let Some(held) = state.permanent_actions.held_blows.as_mut() {
            held.blows &= !(1 << player);
        }
    }
    if ask_next_altar(state) {
        return;
    }
    if let Some(held) = state.permanent_actions.held_blows.take() {
        state.permanent_actions.applying_blows = true;
        crate::effects::finish_death_blows(state, held.blows);
        state.permanent_actions.applying_blows = false;
        // Pay the sacrifice before exposing the next decision, including Deathrites.
        if state.phase != crate::state::Phase::Over {
            crate::engine::check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::expand_actions_with;
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{DeckSpec, apply_action_with, create_game_in_format, fire_genesis};
    use crate::state::{GameFormat, Phase, Site};

    fn card(name: &str) -> CardId {
        card_by_name(name).unwrap()
    }

    fn realm() -> GameState {
        let decks = std::array::from_fn(|_| DeckSpec {
            avatar: card("Sorcerer"),
            atlas: vec![card("Valley"); 15],
            spellbook: vec![card("Foot Soldier"); 30],
            collection: vec![],
        });
        let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
        state.phase = Phase::Main;
        state.turn = 3;
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state
    }

    fn step(state: &mut GameState, sq: u8) {
        let offered = expand_actions_with(state, 1, &NoopRegistry);
        assert!(
            offered.contains(&Action::ChooseSquare { sq: Some(sq) }),
            "{sq} offered to the opponent"
        );
        assert!(
            expand_actions_with(state, 0, &NoopRegistry)
                .iter()
                .all(|a| !matches!(a, Action::ChooseSquare { .. }))
        );
        apply_action_with::<false, _>(
            state,
            1,
            Action::ChooseSquare { sq: Some(sq) },
            &NoopRegistry,
            &mut Vec::new(),
        )
        .unwrap();
    }

    fn enter_goblin(state: &mut GameState, sq: u8) -> u16 {
        let id = summon_token_at(state, "Loot Goblin", 0, sq, Region::Surface).unwrap();
        let ctx = EffectCtx {
            source_card: card("Loot Goblin"),
            source_unit: Some(id),
            controller: 0,
            sq,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        };
        fire_genesis::<false, _>(state, &ctx, &NoopRegistry, &mut Vec::new());
        after_action::<false>(state, &mut Vec::new());
        id
    }

    fn treasures_at(state: &GameState, sq: u8) -> usize {
        state
            .artifacts
            .iter()
            .filter(|a| a.card == card("Treasure") && a.sq == sq)
            .count()
    }

    #[test]
    fn loot_goblin_takes_five_steps_of_the_opponents_choice_leaving_treasures_behind() {
        let mut state = realm();
        let goblin = enter_goblin(&mut state, 12);
        assert_eq!(
            state.catalog_decision().unwrap().player,
            1,
            "the opponent chooses"
        );
        for sq in [13, 14, 19, 18, 17] {
            step(&mut state, sq);
        }
        let unit = state.units[state.unit_index(goblin).unwrap()];
        assert_eq!(unit.sq, 17, "five steps from square 12");
        assert!(!unit.tapped, "stepping does not tap it");
        for sq in [12, 13, 14, 19, 18] {
            assert_eq!(
                treasures_at(&state, sq),
                1,
                "a Treasure where it stood on {sq}"
            );
        }
        assert_eq!(treasures_at(&state, 17), 0, "none where it stopped");
        assert_eq!(state.artifacts.len(), 5);
        assert!(state.catalog_decision().is_none(), "no sixth step");
    }

    #[test]
    fn loot_goblin_with_nowhere_to_step_asks_for_nothing() {
        let mut state = realm();
        state.sites[1..].fill(None);
        enter_goblin(&mut state, 0);
        assert!(state.catalog_decision().is_none());
        assert!(state.artifacts.is_empty());
    }
}
