//! Core deterministic Sorcery rules kernel: setup, mulligan, turns, sites, casting,
//! region-aware movement, combat, Death's Door, state-based actions, and EffectOp/hook dispatch.

pub use crate::actions::types::*;
pub use crate::casting::permanent::offered_spell;
use crate::game::ActionError;
use crate::generated_rule_permissions::{OpeningRule, EntryCommand, AvatarActivation};
use crate::cards::{CardId, CardType, Keywords};
use crate::combat::{begin_attack, can_move_or_attack, respond, target_allowed};
use crate::ecs::lifecycle::spawn_opening_avatar;
use crate::effects::{
    EffectCtx, HookKind, NoopRegistry, ScriptRegistry, TraceHit,
};
use crate::generated_effects::CARD_IR;
use crate::grid::{Loc, Region, bit, sq_of};
use crate::movement::{MovePath, Walk, shortest_path, valid_path, walk};
use crate::sites::play::{self as site_play, SiteFollowUp};
use crate::stackvec::StackVec;
use crate::state::{GameFormat, GameState, Phase, PlayerId, Unit};

#[derive(Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DeckSpec {
    pub avatar: CardId,
    pub atlas: Vec<CardId>,
    pub spellbook: Vec<CardId>,
    pub collection: Vec<CardId>,
}

/// Prints the size of each pile, not its cards. Their order and the seed
/// determine the deal, so neither belongs in a log.
impl std::fmt::Debug for DeckSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeckSpec")
            .field("avatar", &self.avatar)
            .field("atlas", &self.atlas.len())
            .field("spellbook", &self.spellbook.len())
            .field("collection", &self.collection.len())
            .finish()
    }
}

pub fn create_game(decks: [DeckSpec; 2], seed: u32) -> GameState {
    create_game_with_first(decks, seed, (seed & 1) as PlayerId)
}

pub fn create_game_with_first(decks: [DeckSpec; 2], seed: u32, first_player: PlayerId) -> GameState {
    create_game_in_format(decks, seed, first_player, GameFormat::Constructed)
}

pub fn create_game_in_format(
    decks: [DeckSpec; 2],
    seed: u32,
    first_player: PlayerId,
    format: GameFormat,
) -> GameState {
    let mut state = GameState {
        format,
        seed,
        turn: 0,
        active_player: first_player,
        first_player,
        tournament: Default::default(),
        phase: Phase::Mulligan,
        winner: None,
        decked_out: false,
        drawn_this_turn: [0; 2],
        non_fire_casts: [false; 2],
        battle: None,
        summon_sites: None,
        settling_deaths: false,
        cremating: false,
        kill_credit: Default::default(),
        prohibited_spells: Vec::new(),
        death_flow: None,
        executing_death_wave: None,
        frame_ids: Default::default(),
        random_prompt: None,
        draw_flow: None,
        pending_search: None,
        program_damage: None,
        damage_redirect: None,
        scripted_damage: None,
        pact: None,
        blink: None,
        second_wind: None,
        spell_prompts: Default::default(),
        cage_genesis: None,
        depth_response: None,
        site_spellcasters: smallvec::SmallVec::new(),
        maelstrom: None,
        earthquake: None,
        rack: None,
        swap_facing: None,
        entry_copy: None,
        aura_expiry: None,
        transform_location: None,
        projectile: None,
        pursuit: None,
        path_shot: None,
        route_declaration: None,
        revelations: vec![],
        archive: None,
        stitching: Default::default(),
        declared_draw: None,
        vault_order: None,
        declared_draw_queue: Vec::new(),
        skipped_turns: [0; 2],
        pending_control: 0,
        turn_controlled: false,
        pith_spells: Vec::new(),
        end_triggers: None,
        start_triggers: None,
        court_disables: StackVec::new(),
        cemetery_prompt: None,
        collection_prompt: None,
        site_follow_up: None,
        site_affinity_choice: None,
        site_genesis: None,
        stealth_genesis: None,
        nearby_protection: Vec::new(),
        destination_cast_grants: Vec::new(),
        river_look: None,
        trap_reactivation: None,
        archimago: None,
        buried_magic: Vec::new(),
        chaoswish: None,
        terraform: None,
        overflow_choice: None,
        next_effect_timestamp: 1,
        realm_flooded_at: None,
        flood_choice: None,
        magellan_wrap: false,
        persecutor_used: false,
        witch_curses: Default::default(),
        site_modifiers: Default::default(),
        minion_conditions: Default::default(),
        immediate_magic: Default::default(),
        equipment_rules: Default::default(),
        site_triggers: Default::default(),
        collection_access: Default::default(),
        minion_entry: Default::default(),
        damage_allocation: Default::default(),
        zone_choices: Default::default(),
        cast_costs: Default::default(),
        forced_travel: Default::default(),
        special_actions: Default::default(),
        minion_turn_choices: Default::default(),
        genesis_zones: Default::default(),
        minion_triggers: Default::default(),
        identity_control: Default::default(),
        permanent_actions: Default::default(),
        minion_drags: Default::default(),
        abilities_layer: Default::default(),
        borrowed_abilities: Default::default(),
        area_effects: Default::default(),
        minion_flights: Default::default(),
        spell_sequences: Default::default(),
        persecutor_brand: None,
        harbinger_squares: [0; 2],
        harbinger_used_turn: [None; 2],
        cemetery_copy_used_turn: [None; 2],
        templar_discount_used_turn: [None; 2],
        air_thresholds_cast_this_turn: [0; 2],
        artifact_used_turn: Vec::new(),
        mix_buffs: Vec::new(),
        pending_entry_copy: None,
        private_spells: Vec::new(),
        warps: Vec::new(),
        form_choice: None,
        cast_reactions: None,
        orbs_copied: Vec::new(),
        cast_reaction_parents: Vec::new(),
        entry_order: None,
        summon_site_order: None,
        wall_crossing_order: None,
        active_units: Vec::new(),
        site_attack: None,
        warp_choice: None,
        realm: Default::default(),
        players: Default::default(),
    };

    for (pid, deck) in decks.iter().enumerate() {
        let pid = pid as PlayerId;
        // Place Avatar on middle square of home row: (2,0) for P0, (2,3) for P1
        let av_card = deck.avatar;
        let home = Loc { sq: sq_of(2, if pid == 0 { 0 } else { 3 }), region: Region::Surface };
        spawn_opening_avatar(&mut state, Unit {
            is_avatar: true,
            life: i16::from(av_card.def().life.unwrap_or(20)),
            ..Unit::new(av_card, pid, pid, home)
        }).expect("opening avatar must fit the realm");

    }
    debug_assert!(crate::ecs::query::validate_world(crate::ecs::query::View::new(&state)).is_ok());

    for (pid, deck) in decks.iter().enumerate() {
        if let Some(policy) = deck.avatar.marked_cast_policy() {
            let mut squares = 0u32;
            while squares.count_ones() < u32::from(policy.setup_squares) {
                let value = state.next_rand();
                let limit = u32::MAX - u32::MAX % 20;
                if value < limit {
                    squares |= bit((value % 20) as u8);
                }
            }
            state.harbinger_squares[pid] = squares;
        }
    }

    for (pid, deck) in decks.into_iter().enumerate() {
        let pid = pid as PlayerId;
        let mut sb = smallvec::SmallVec::from_slice(&deck.spellbook);
        let mut at = smallvec::SmallVec::from_slice(&deck.atlas);
        state.shuffle(&mut sb);
        state.shuffle(&mut at);
        // Piles store the top card last for constant-time draws.
        sb.reverse();
        at.reverse();
        state.players[pid as usize].spellbook = sb;
        state.players[pid as usize].atlas = at;
        state.players[pid as usize].collection = deck.collection;

        let (atlas, spells) = match deck.avatar.opening_hand() {
            Some(OpeningRule::Hand { sites, spells, .. }) => (usize::from(sites), usize::from(spells)),
            None => (3, 3),
        };
        // Short imported piles and fixtures only contribute the cards they have.
        let seat = &state.players[usize::from(pid)];
        let atlas = seat.atlas.len().min(atlas);
        let spells = seat.spellbook.len().min(spells);
        draw_atlas(&mut state, pid, atlas);
        draw_spellbook(&mut state, pid, spells);
    }

    state
}

#[inline]
pub fn draw_spellbook(state: &mut GameState, player: PlayerId, n: usize) {
    draw_cards(state, player, DeckChoice::Spellbook, n);
}

#[inline]
pub fn draw_atlas(state: &mut GameState, player: PlayerId, n: usize) {
    draw_cards(state, player, DeckChoice::Atlas, n);
}

#[inline]
fn draw_cards(state: &mut GameState, player: PlayerId, deck: DeckChoice, n: usize) {
    crate::resolution::draw::cards::<false>(state, player, deck, n, &mut Vec::new());
}

pub(crate) fn draw_one(state: &mut GameState, player: PlayerId, deck: DeckChoice) -> Option<CardId> {
    let p = &mut state.players[player as usize];
    let (card, revealed) = match deck {
        DeckChoice::Spellbook => {
            let public = p.revealed_spellbook_top();
            let top = p.take_spellbook_top()?;
            (top, public == Some(top))
        }
        DeckChoice::Atlas => p.take_atlas_top()?,
    };
    receive_draw(state, player, deck, card, revealed);
    Some(card)
}

/// Receive a card already taken from its pile, including a face-up deal.
pub(crate) fn receive_draw(
    state: &mut GameState,
    player: PlayerId,
    deck: DeckChoice,
    card: CardId,
    revealed: bool,
) {
    let p = &mut state.players[player as usize];
    let count = &mut state.drawn_this_turn[player as usize];
    *count = count.saturating_add(1);
    if deck == DeckChoice::Spellbook {
        let sc = &mut state.site_modifiers.spells_drawn_this_turn[usize::from(player)];
        *sc = sc.saturating_add(1);
    }
    if revealed {
        p.reveal_into_hand(card);
    } else {
        p.hand.push(card);
    }
    crate::catalog::minion_drags::after_draw(state, player);
}

/// Apply a decision without registered card hooks.
/// For ordinary play use [`GameState::apply`]. For a custom registry use [`apply_action_with`].
pub fn apply_action_without_hooks(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
) -> Result<(), &'static str> {
    let mut trace = Vec::new();
    apply_action_with::<false, NoopRegistry>(state, player, action, &NoopRegistry, &mut trace)
}

pub fn apply_action_with<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    if player >= 2 {
        return Err("invalid player");
    }
    resolve_action::<TRACE, R>(state, player, action, registry, trace)
        .map_err(crate::game::ActionError::reason)
}

pub(crate) fn resolve_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), crate::game::ActionError> {

    state.validate_chooser(player)?;
    if state.phase == Phase::Main && !state.has_pending_response()
        && !crate::catalog::minion_triggers::permits_main_action(state, player, action, registry)
    {
        return Err(ActionError::RuleViolation("resolve a mandatory action first"));
    }
    if crate::resolution::target_priority::applies(state,action)
        && !state.policy_offers(player,registry).contains(&action) {
        return Err(ActionError::InvalidTarget("target precedence or illegal declaration"));
    }
    let player = if state.turn_controlled { state.action_seat() } else { player };
    if !state.prohibited_spells.is_empty()
        && offered_spell(state, player, action).is_some_and(|id| state.spell_prohibited(id)) {
        return Err(ActionError::RuleViolation("spell name prohibited"));
    }
    if let Some(result) = crate::abilities_layer::apply_borrowed::<TRACE, R>(state, player, action, registry, trace) {
        if result.is_ok() {
            finish_action::<TRACE, R>(state, registry, trace);
        }
        return result;
    }
    let flames = crate::catalog::collection_access::flame_squares(state);
    dispatch_reply::<TRACE, R>(state, player, action, registry, trace)?;
    // A route under construction is still only a declaration. Nothing
    // has moved or tapped, so there are no arrival or stop effects yet.
    if state.route_declaration.is_some() { return Ok(()); }
    resume_effects::<TRACE, R>(state, action, registry, trace, &flames);
    // A token summoned while a movement was still open enters once that movement is done.
    crate::catalog::forced_travel::enter_queued::<TRACE, R>(state, registry, trace);
    if state.phase == Phase::Over {
        finish_terminal::<TRACE, R>(state, registry, trace);
    }
    // Land can appear under a minion that Rest in Peace affects. Minions that entered were asked first.
    if !state.has_pending_response() && state.phase != Phase::Over && crate::catalog::site_modifiers::rest_in_peace_burrow(state) {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
    crate::combat::close_missing_mover(state);
    finish_action::<TRACE, R>(state, registry, trace);
    Ok(())
}

/// Finish a standalone effect once all its instructions have run. Resolve
/// state-based effects, delayed Stealth loss and any forced end of turn.
/// A pending decision pauses completion. Answer it through [apply_action_with],
/// which already calls this function after each action.
pub fn finish_action<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    crate::resting::settle(state);
    if state.phase == Phase::Over || state.has_pending_response() {
        return;
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
    // Include any Deathrites and their choices before a cast or activation
    // breaks Stealth. Losing the mark can itself end Infiltrate.
    if !state.has_pending_response() && state.phase != Phase::Over {
        for unit in &mut state.units {
            if unit.pending_stealth_loss {
                unit.interact();
            }
        }
        if state.immediate_magic.infiltrator_seen(&state.units) {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
    }
    // All children of the activation have resolved, including any spell
    // cast from a collection. Its cost is due before another event starts.
    if !state.equipment_rules.activation_sacrifices.is_empty() && !state.has_pending_response() {
        crate::artifact_activation::finish_sacrifices(state);
    }
    // Nothing else may still be resolving when an effect begins the end phase.
    if state.minion_conditions.proceed_to_end_phase && !state.has_pending_response() && state.phase == Phase::Main {
        crate::turn::end::start::<TRACE, R>(state, registry, trace);
    }
    if state.phase == Phase::Over {
        finish_terminal::<TRACE, R>(state, registry, trace);
    }
}

// A suspended death wave owns the reply before its enclosing turn.
fn dispatch_reply<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    if state.death_flow.as_ref().is_some_and(|flow| flow.response_window().is_some()) {
        // The wave is suspended. A child must not install its continuation
        // on the outer caller or consume its cursor on a refused input.
        state.death_flow.as_ref().unwrap().validate_reply(state, player, action)?;
        let mut parent = state.death_flow.take().unwrap();
        parent.begin_local_callback(state);
        if let Err(error) = apply_action_inner::<TRACE, R>(state, player, action, registry, trace) {
            parent.end_local_callback(state);
            state.death_flow = Some(parent);
            return Err(error);
        }
        crate::catalog::rack::resume::<TRACE, R>(state, registry, trace);
        crate::catalog::chaoswish::resume(state);
        parent.end_local_callback(state);
        parent.returned::<TRACE, R>(state, player, action, registry, trace);
        crate::casting::reactions::resume::<TRACE, R>(state, registry, trace);
    } else {
        let turn_window = if state.death_flow.is_none()
            && (state.start_triggers.is_some() || state.end_triggers.is_some())
        {
            crate::ecs::interrupt::Window::pending(state)
        } else {
            None
        };
        let turn_child = turn_window.is_some();
        if let Some(window) = turn_window
            && (state
                .start_triggers
                .as_ref()
                .is_some_and(|t| !t.validate_reply(window, player, action))
                || state
                    .end_triggers
                    .as_ref()
                    .is_some_and(|t| !t.validate_reply(window, player, action)))
        {
            return Err(ActionError::InvalidChoice("invalid turn interrupt response"));
        }
        apply_action_inner::<TRACE, R>(state, player, action, registry, trace)?;
        crate::catalog::rack::resume::<TRACE, R>(state, registry, trace);
        crate::casting::reactions::resume::<TRACE, R>(state, registry, trace);
        if turn_child {
            crate::traps::reactivation::resume::<TRACE, R>(state, registry, trace);
            crate::catalog::terraform::resume::<TRACE, R>(state, registry, trace);
        }
        crate::catalog::chaoswish::resume(state);
        if turn_child && state.phase != Phase::Over {
            if state.start_triggers.is_some() {
                crate::turn::start::resume::<TRACE, R>(state, player, action, registry, trace);
            } else if state.end_triggers.is_some() {
                crate::turn::end::resume::<TRACE, R>(state, player, action, registry, trace);
            }
        }
    }
    Ok(())
}

// Arrival effects compare the board with positions captured before dispatch.
fn resume_effects<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    flames: &crate::catalog::collection_access::FlameSquares,
) {
    // For a transformation from hand, source_id identifies the recipient.
    // The card in hand activates, so the unit stays at rest and doesn't interact.
    if let Action::ActivateAbility { source_id, ability } = action
        && !matches!(ability, Activation::TransformFromHand { .. })
    {
        // StealArtifact explicitly lets the thief stay Stealthed.
        if !matches!(ability, Activation::StealArtifact { .. })
            && let Some(slot) = state.unit_index(source_id)
        {
            state.units[slot].begin_interaction();
        }
        crate::resting::mark(state, source_id);
    }
    if crate::movement::pursuit::holds_entries(state) {
        // A unit that tapped for this action may die in the hunt, so see its tap first.
        crate::catalog::permanent_actions::after_action::<TRACE>(state, trace);
        crate::movement::pursuit::resume_entries::<TRACE, R>(state, registry, trace);
    }
    if state.second_wind.is_some() {
        crate::unit_magic::SecondWind::resume::<TRACE, R>(state, registry, trace);
    }
    crate::traps::reactivation::resume::<TRACE, R>(state, registry, trace);
    crate::catalog::terraform::resume::<TRACE, R>(state, registry, trace);
    crate::catalog::rack::resume::<TRACE, R>(state, registry, trace);
    crate::catalog::chaoswish::resume(state);
    crate::catalog::identity_control::after_action::<TRACE, R>(state, registry, trace);
    crate::catalog::borrowed_abilities::after_action::<TRACE, R>(state, registry, trace);
    crate::catalog::area_effects::after_action::<TRACE, R>(state, registry, trace);
    crate::catalog::collection_access::after_action::<TRACE>(state, flames, trace);
    crate::catalog::spell_sequences::after_action::<TRACE, R>(state, registry, trace);
    crate::catalog::permanent_actions::after_action::<TRACE>(state, trace);
    crate::catalog::minion_drags::after_action::<TRACE, R>(state, registry, trace);
    crate::casting::permanent::buried_magic::resume::<TRACE, R>(state, registry, trace);
    crate::movement::shot::resume::<TRACE, R>(state, registry, trace);
    crate::movement::pursuit::resume::<TRACE, R>(state, registry, trace);
    // A spell can have waited for the triggers of its own move.
    while crate::catalog::spell_sequences::ready(state) {
        crate::catalog::spell_sequences::after_action::<TRACE, R>(state, registry, trace);
        crate::movement::pursuit::resume::<TRACE, R>(state, registry, trace);
    }
    crate::catalog::zone_choices::resume_pull::<TRACE, R>(state, registry, trace);
    crate::summon::resolve_cast_effects::<TRACE,R>(state,registry,trace);
    crate::revelation::observe(state);
}

fn finish_terminal<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    // A child can end the game without returning to its suspended caller.
    // Let settlement finalize marked units and physical cards before cancellation.
    crate::resolution::death::resume::<TRACE, R>(state, registry, trace);
    crate::resolution::draw::clear_pending_draws(state);
    state.start_triggers = None;
    state.end_triggers = None;
    crate::aura_expiry::cancel(state);
    crate::combat::cancel(state);
    state.route_declaration = None;
    crate::catalog::displace::cancel(state);
    state.cage_genesis = None;
    crate::movement::subsurface::cancel(state);
    crate::movement::pursuit::cancel(state);
    state.maelstrom = None;
    crate::catalog::earthquake::cancel(state);
    crate::catalog::rack::cancel(state);
    crate::catalog::swap::cancel(state);
    crate::combat::projectile::cancel(state);
    crate::catalog::terraform::cancel(state);
    crate::casting::reactions::cancel::<TRACE, R>(state, registry, trace);
    if let Some(id) = state.pending_entry_copy {
        crate::summon::banish_pending_entry_copy(state, id);
    }
    crate::catalog::vaults::cancel(state);
    crate::random::cancel(state);
    state.transform_location = None;
    crate::search::cancel(state);
    if let Some(strike) = state.scripted_damage.take() {
        strike.cancel(state);
    }
    if let Some(redirect) = state.damage_redirect.take() {
        redirect.cancel(state);
    }
    if let Some(damage) = state.program_damage.take() {
        damage.cancel(state);
    }
    state.summon_sites = None;
    state.cemetery_prompt = None;
    if let Some(triggers) = state.site_triggers.as_mut() {
        triggers.prompt = None;
        triggers.deferred.clear();
    }
    crate::catalog::collection_access::cancel_prompt(state);
    crate::catalog::damage_allocation::cancel(state);
    crate::catalog::zone_choices::cancel(state);
    crate::catalog::forced_travel::cancel(state);
    crate::catalog::special_actions::cancel(state);
    crate::casting::costs::cancel(state);
    crate::catalog::minion_turn_choices::cancel(state);
    crate::catalog::genesis_zones::cancel(state);
    crate::catalog::minion_triggers::cancel(state);
    crate::catalog::identity_control::cancel(state);
    crate::catalog::permanent_actions::cancel(state);
    crate::catalog::minion_drags::cancel(state);
    crate::catalog::borrowed_abilities::cancel(state);
    crate::catalog::area_effects::cancel(state);
    crate::catalog::minion_flights::cancel(state);
    crate::catalog::spell_sequences::cancel(state);
    state.collection_prompt = None;
    state.flood_choice = None;
    state.site_affinity_choice = None;
    state.river_look = None;
    state.site_genesis = None;
    crate::summon::stealth_genesis::cancel(state);
    crate::catalog::minion_entry::cancel(state);
    state.trap_reactivation = None;
    state.archimago = None;
    crate::casting::permanent::buried_magic::cancel(state);
    crate::catalog::chaoswish::cancel(state);
    crate::revelation::cancel(state);
    state.site_follow_up = None;
    state.overflow_choice = None;
    state.spell_prompts.artifact_allocation = None;
    if let Some(prompt) = state.spell_prompts.recipient.take() {
        prompt.payload().cancel(state);
    }
    crate::catalog::enduring_faith::EnduringFaith::cancel(state);
    crate::replication::cancel(state);
    crate::catalog::detonate::cancel(state);
    if let Some(prompt) = state.form_choice.take() {
        prompt.payload().finish_canceled(state);
    }
    crate::resolution::entry_order::cancel(state);
    state.summon_site_order = None;
    state.wall_crossing_order = None;
    state.site_attack = None;
    state.warp_choice = None;
    state.second_wind = None;
    crate::catalog::pact::cancel(state);
    state.kill_credit = Default::default();
    if let Some(copy) = state.entry_copy.take() {
        copy.payload().cancel(state);
    }
    crate::artifact_activation::finish_sacrifices(state);
}

/// The acting player and action travel together with the registry and trace
/// used to resolve this reply. Each dispatch consumes exactly one reply.
pub(crate) struct PromptReply<'a, const TRACE: bool, R> {
    pub player: PlayerId,
    pub action: Action,
    pub registry: &'a R,
    pub trace: &'a mut Vec<TraceHit>,
}

pub(crate) fn apply_action_inner<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    action: Action,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), ActionError> {
    if state.phase == Phase::Over {
        return Err(ActionError::InvalidPhase("game over"));
    }
    if let Some((interrupt, _)) = state.interrupt() {
        use crate::ecs::interrupt::Interrupt::*;
        let reply = PromptReply::<TRACE, R> { player, action, registry, trace };
        return match interrupt {
            Revelation => return crate::revelation::respond(state, reply),
            Stitch => crate::catalog::stitch::respond(state, reply),
            Pursuit => crate::movement::pursuit::respond(state, reply),
            CastDeclaration => return crate::casting::costs::respond(state, reply),
            Shot => crate::movement::shot::respond(state, reply),
            RouteDeclaration => crate::movement::route::respond(state, reply),
        }.map_err(ActionError::InvalidChoice);
    }
    if let Some(declared) = crate::casting::costs::begin::<TRACE, R>(state, player, action, registry, trace) {
        return declared;
    }
    let reply = PromptReply::<TRACE, R> { player, action, registry, trace };
    // A suspended catalog prompt can own the same action variant as its child.
    // Resolve the child first, as in action_seat and expand_without_priority.
    if let Some(choice) = state.effect_choice() {
        use crate::ecs::interrupt::EffectChoice::*;
        let finish_site = matches!(choice, Random(_));
        match choice {
            Draw(_) => crate::resolution::draw::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            Search(_) => crate::search::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            Script(_) => crate::damage::scripted::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            Redirect(_) => crate::damage::redirect::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            Damage(_) => return crate::ecs::program::respond_damage(state, reply).map_err(ActionError::InvalidChoice),
            Random(_) => crate::random::respond(state, reply).map_err(ActionError::InvalidChoice)?,
        }
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        if finish_site {
            site_play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
        return Ok(());
    }
    if let Some((choice, _)) = state.realm_choice() {
        use crate::ecs::interrupt::RealmChoice::*;
        let finish_site = matches!(choice, Flood(_) | Affinity(_) | Site(_));
        match choice {
            Flood(choice) => {
                choice.respond::<TRACE>(state, player, action, trace)?;
                if state.flood_choice.is_none() {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
                crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
            }
            Affinity(choice) => {
                choice.respond(state, player, action)?;
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
            Site(_) => crate::ecs::site_genesis::SiteGenesis::respond(state, player, action)?,
            River(_) => return crate::sites::river_genesis::respond(state, reply).map_err(ActionError::InvalidChoice),
            Trap(_) => return crate::traps::reactivation::respond(state, reply).map_err(ActionError::InvalidChoice),
            Terraform(_) => return crate::catalog::terraform::respond(state, reply).map_err(ActionError::InvalidChoice),
            BuriedMagic(_) => return crate::casting::permanent::buried_magic::respond(state, reply),
            Archimago(_) => return crate::catalog::archimago::respond(state, reply),
            Overflow(_) => return site_play::OverflowChoice::respond(state, reply).map_err(ActionError::InvalidChoice),
            Minion(_) => crate::catalog::minion_entry::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            Stealth(_) => crate::summon::stealth_genesis::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            SummonSites(_) => crate::summon::SummonSitesChoice::respond(state, reply).map_err(ActionError::InvalidChoice)?,
        }
        if finish_site {
            site_play::finish_site_play::<TRACE, R>(state, registry, trace);
        } else {
            crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        }
        return Ok(());
    }
    if let Some(decision) = state.catalog_decision() {
        use crate::ecs::interrupt::CatalogRoute::*;
        let route = decision.route;
        match route {
            Cemetery => crate::cemetery::respond(state, reply)?,
            CollectionAccess => {
                let asked = state.collection_access.prompt.clone();
                if let Some(cast) = crate::catalog::collection_access::respond::<TRACE>(state, player, action, trace)? {
                    let result = apply_action_inner::<TRACE, R>(state, player, cast, registry, trace);
                    if result.is_ok() {
                        crate::catalog::collection_access::finish_forwarded_cast(state, player);
                    } else {
                        // A refused cast leaves the choice open.
                        state.collection_access.prompt = asked;
                    }
                    return result;
                }
            }
            DamageAllocation => crate::catalog::damage_allocation::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            ZoneChoices => crate::catalog::zone_choices::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            ForcedTravel => crate::catalog::forced_travel::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            SpecialAction => crate::catalog::special_actions::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            SiteTrigger => crate::catalog::site_triggers::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            MinionTurnChoices => crate::catalog::minion_turn_choices::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            GenesisZones => crate::catalog::genesis_zones::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            MinionTriggers => crate::catalog::minion_triggers::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            PermanentActions => crate::catalog::permanent_actions::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            IdentityControl => crate::catalog::identity_control::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            MinionDrags => crate::catalog::minion_drags::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            BorrowedAbilities => crate::catalog::borrowed_abilities::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            AreaEffects => crate::catalog::area_effects::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            MinionFlights => crate::catalog::minion_flights::respond(state, reply).map_err(ActionError::InvalidChoice)?,
            SpellSequences => crate::catalog::spell_sequences::respond(state, reply).map_err(ActionError::InvalidChoice)?,
        }
        if matches!(route, CollectionAccess | SiteTrigger) {
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        if matches!(route, Cemetery | SiteTrigger | MinionTurnChoices | MinionTriggers | PermanentActions) {
            site_play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
        return Ok(());
    }
    if matches!(action, Action::OrderDrawTrigger { .. }) {
        return Err(ActionError::InvalidChoice("no draw trigger pending"));
    }
    if matches!(action, Action::ChooseRandomOutcome { .. } | Action::ChooseRandomDiscardKind { .. }) {
        return Err(ActionError::InvalidChoice("no random outcome pending"));
    }
    if matches!(action, Action::ChooseSiteAffinity { .. }) {
        return Err(ActionError::InvalidChoice("no site affinity choice pending"));
    }
    if matches!(action, Action::ChooseDeckOrder { .. } | Action::ChooseLookedDeckCard { .. }) {
        return Err(ActionError::InvalidChoice("no deck look pending"));
    }
    if action == Action::DeclineTrapReactivation {
        return Err(ActionError::InvalidChoice("no Trap reactivation pending"));
    }
    if matches!(action, Action::OrderSiteGenesis { .. } | Action::ChooseSiteGenesisTarget { .. }
        | Action::ChooseSiteGenesisToken { .. })
    {
        return Err(ActionError::InvalidChoice("no site Genesis choice pending"));
    }
    if let Some(decision) = state.entry_decision() {
        use crate::ecs::access::EntryRoute;
        match decision.route {
            EntryRoute::AuraExpiry => return crate::aura_expiry::respond(state, reply).map_err(ActionError::InvalidChoice),
            EntryRoute::Copy => crate::ecs::identity::respond_entry_copy::<TRACE, R>(state, player, action, registry, trace)?,
            EntryRoute::Collection => {
                crate::collection::respond(state, reply)?;
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        site_play::finish_site_play::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    if matches!(action, Action::ChooseCard { .. }) && state.stealth_genesis.is_none() {
        return Err(ActionError::InvalidChoice("no card choice pending"));
    }
    if state.vault_order.is_some() {
        crate::catalog::vaults::respond(state, player, action)?;
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    if state.declared_draw.is_some() {
        crate::resolution::declared_draw::respond(state, reply).map_err(ActionError::InvalidChoice)?;
        crate::resolution::death::resume_after_interrupt::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    if state.pact.is_some() {
        return crate::catalog::pact::respond(state, reply).map_err(ActionError::InvalidChoice);
    }
    if state.death_flow.is_some() {
        return crate::resolution::death::respond(state, reply).map_err(ActionError::InvalidChoice);
    }
    if let Some(decision) = state.board_decision() {
        use crate::ecs::access::BoardRoute;
        return match decision.route {
            BoardRoute::Projectile => crate::combat::projectile::respond(state, reply),
            BoardRoute::Blink => crate::catalog::blink::respond(state, reply),
            BoardRoute::Form => crate::ecs::forms::respond(state, reply),
            BoardRoute::Wall => crate::movement::CrossingOrder::respond(state, player, action),
            BoardRoute::Attack => crate::combat::site_attack::Resolution::respond(state, reply),
            BoardRoute::SummonOrder => crate::summon::EntryBatch::respond_site_order::<TRACE, R>(state, player, action, registry, trace),
            BoardRoute::EntryOrder => crate::resolution::entry_order::Order::respond(state, reply),
            BoardRoute::Warp => crate::catalog::warp::respond(state, reply),
        }.map_err(ActionError::InvalidChoice);
    }
    if matches!(action, Action::ChooseGenesisTarget { .. }) && state.depth_response.is_none() {
        return Err(ActionError::InvalidChoice("no Genesis target choice pending"));
    }
    if matches!(action, Action::ChooseTrapProjectile { .. }) {
        return Err(ActionError::InvalidChoice("no Trap projectile pending"));
    }
    if matches!(action, Action::PlaceAuraCopy { .. } | Action::PlaceOversized { .. } | Action::ShrinkAvatar { .. } | Action::ChooseStepOrigin { .. } | Action::ChooseProjectileOrigin { .. }) { return Err(ActionError::InvalidChoice("no form or origin choice pending")); }
    if matches!(action, Action::OrderWallCrossing { .. }) {
        return Err(ActionError::InvalidChoice("no wall crossing order pending"));
    }
    if matches!(action, Action::OrderAttackedSite { .. } | Action::OrderAttackedSiteAura { .. })
    {
        return Err(ActionError::InvalidChoice("no successful site attack choice pending"));
    }
    if matches!(action, Action::OrderPassiveEntry { .. } | Action::OrderGenesis { .. } | Action::OrderGrantedGenesis { .. }
        | Action::OrderSummonSite { .. } | Action::OrderSummonAura { .. }) {
        return Err(ActionError::InvalidChoice("no simultaneous entry pending"));
    }
    use crate::ecs::interrupt::Window;
    let route = state.resolution_decision().map(|choice| choice.route);
    match (route, action) {
        (Some(Window::ArtifactAllocation), _) =>
            return crate::catalog::artifact_allocation::Allocation::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::Recipient), _) =>
            return crate::unit_magic::Recipient::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::EnduringFaith), _) =>
            return crate::catalog::enduring_faith::EnduringFaith::respond::<TRACE>(state, player, action, trace).map_err(ActionError::InvalidChoice),
        (Some(Window::Replication), _) =>
            return crate::replication::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::Detonation), _) =>
            return crate::catalog::detonate::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::Displace), _) =>
            return crate::catalog::displace::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::CagePlacement), _) =>
            return crate::catalog::cage::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::DepthResponse), _) =>
            return crate::movement::subsurface::respond(state, reply).map_err(ActionError::InvalidChoice),
        (_, Action::ChooseDrag { .. }) =>
            return Err(ActionError::InvalidChoice("no depth response pending")),
        (Some(Window::Maelstrom), _) =>
            return crate::catalog::maelstrom::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::Earthquake), _) =>
            return crate::catalog::earthquake::respond(state, reply).map_err(ActionError::InvalidChoice),
        (_, Action::ChooseSites { .. }) =>
            return Err(ActionError::InvalidChoice("no site selection pending")),
        (Some(Window::Rack), _) =>
            return crate::catalog::rack::respond(state, reply).map_err(ActionError::InvalidChoice),
        (_, Action::ChooseEntityAt { .. }) =>
            return Err(ActionError::InvalidChoice("no entity location choice pending")),
        (Some(Window::SwapFacing), _) =>
            return crate::catalog::swap::respond(state, reply).map_err(ActionError::InvalidChoice),
        (Some(Window::Transform), _) =>
            return crate::ecs::identity::respond_transform::<TRACE, R>(state, player, action, registry, trace).map_err(ActionError::InvalidChoice),
        _ => {}
    }
    if state.battle.is_none() && matches!(action, Action::ChooseEntity { .. } | Action::ChooseArtifact { .. }) {
        return Err(ActionError::InvalidChoice("no entity choice pending"));
    }
    let reaction = state.reaction().map(|(choice, _)| choice.window());
    if reaction == Some(Window::SecondWind) {
        return crate::unit_magic::SecondWind::respond::<TRACE>(state, player, action, trace).map_err(ActionError::InvalidChoice);
    }
    if reaction == Some(Window::CastReaction) {
        return crate::casting::reactions::respond(state, reply).map_err(ActionError::InvalidChoice);
    }
    if matches!(action, Action::AnimateAura { .. }) {
        return Err(ActionError::InvalidChoice("no form or origin choice pending"));
    }
    if matches!(action, Action::OrderCastReaction { .. } | Action::OrderCastSiteReaction { .. } | Action::ChooseTarget { .. }) {
        return Err(ActionError::InvalidChoice("no cast reaction decision pending"));
    }
    if matches!(action, Action::ChooseUnitStep { .. }) {
        return Err(ActionError::InvalidChoice("no unit step pending"));
    }
    if matches!(action, Action::OrderDeathrite { .. } | Action::ChooseKillDraw { .. } | Action::OrderKillTrigger { .. } | Action::OrderArtifactDeathTrigger { .. } | Action::OrderSiteDeathTrigger { .. }) {
        return Err(ActionError::InvalidChoice("no Deathrite order pending"));
    }
    if matches!(action, Action::ChooseSacrifice { .. } | Action::DeclareDrawSplit { .. }) {
        return Err(ActionError::InvalidChoice("no sacrifice or draw split pending"));
    }
    if reaction == Some(Window::Chaoswish) {
        return crate::catalog::chaoswish::respond(state, reply);
    }
    if matches!(action, Action::ChooseCaster { .. } | Action::ChooseCast { .. } | Action::ChooseOptional { .. }) {
        return Err(ActionError::InvalidChoice("no caster, cast or optional effect pending"));
    }
    if reaction == Some(Window::Combat) {
        return respond(state, reply);
    }
    if matches!(action, Action::ChooseDamageRedirect { .. } | Action::ChooseDamageModifier { .. }) {
        return Err(ActionError::InvalidChoice("no damage modification pending"));
    }
    if matches!(action, Action::ChooseDamagePrevention { .. }) {
        return Err(ActionError::InvalidChoice("no damage prevention pending"));
    }
    if matches!(action, Action::CastResponse { .. } | Action::Evade { .. } | Action::PassDefenseResponses) {
        return Err(ActionError::InvalidChoice("no attack response pending"));
    }
    if state.end_triggers.is_some() {
        return crate::turn::end::respond(state, reply).map_err(ActionError::InvalidChoice);
    }
    if matches!(action, Action::OrderEndTrigger { .. } | Action::ChooseBearer { .. } | Action::ChooseStep { .. }
        | Action::ChoosePlacement { .. })
    {
        return Err(ActionError::InvalidChoice("no matching choice pending"));
    }
    if state.start_triggers.is_some() {
        return crate::turn::start::respond(state, reply).map_err(ActionError::InvalidChoice);
    }
    if matches!(action, Action::OrderStartTrigger { .. } | Action::OrderStartSiteTrigger { .. }
        | Action::ChooseArtifactPayment { .. }
        | Action::OrderStartArtifactTrigger { .. } | Action::OrderStartAuraTrigger { .. }
        | Action::OrderStartTargetedTrigger { .. }
        | Action::ChooseHandCard { .. }
        | Action::ChooseDeck { .. } | Action::ChooseBottom { .. }) {
        return Err(ActionError::InvalidChoice("no start-of-turn choice pending"));
    }
    if matches!(state.site_follow_up, Some(SiteFollowUp::ChooseRubble { .. })) {
        site_play::choose_rubble(state, player, action)?;
        check_state_based_with::<TRACE, R>(state, registry, trace);
        return Ok(());
    }
    if matches!(action, Action::ChooseSquare { .. }) {
        return Err(ActionError::InvalidChoice("no square choice pending"));
    }
    if matches!(action, Action::CastBuriedMagic { .. } | Action::DeclineBuriedMagic) {
        return Err(ActionError::InvalidChoice("no cemetery cast pending"));
    }
    if matches!(action, Action::ChooseCemeteryCard { .. } | Action::CastCopiedMagic { .. }) {
        return Err(ActionError::InvalidChoice("no cemetery selection or copied cast pending"));
    }
    let action = match action {
        Action::ActivateAbility {
            source_id,
            ability: Activation::Printed { slot: 0, target_sq, target_unit: None },
        }
            if state.avatar_of(player).is_some_and(|avatar| avatar.id == source_id
                && (avatar.card.plays_only_from_atlas() || avatar.card.replaces_rubble_from_atlas())) =>
        {
            Action::AvatarPlayAtlasSite { sq: target_sq.ok_or("choose an atlas site square")? }
        }
        action => action,
    };
    if matches!(action, Action::RespondToRip { .. } | Action::DrawFromCollection { .. } | Action::CastSpell { source: CastSource::Collection(_), .. } | Action::DeclineCollectionCast) {
        return Err(ActionError::InvalidChoice("no collection choice pending"));
    }

    if state.phase == Phase::Mulligan {
        if state.players[player as usize].kept_hand {
            return Err(ActionError::InvalidChoice("already kept"));
        }
        match action {
            Action::KeepHand => {
                state.players[player as usize].kept_hand = true;
            }
            Action::Mulligan { count, indices } => {
                if count > 3 {
                    return Err(ActionError::InvalidChoice("max 3 mulligan cards"));
                }
                let (selected, padding) = indices.split_at(usize::from(count));
                if selected.is_empty() || padding.iter().any(|&index| index != 0) {
                    return Err(ActionError::InvalidChoice("choose KeepHand or one to three cards with zero padding"));
                }
                let no_atlas = state.has_no_atlas(player);
                let p = &mut state.players[player as usize];
                let mut ordered = StackVec::<CardId, 3>::new();
                for (position, &index) in selected.iter().enumerate() {
                    let c = *p.hand.get(index as usize).ok_or(ActionError::InvalidChoice("invalid hand idx"))?;
                    if selected[..position].contains(&index) {
                        return Err(ActionError::InvalidChoice("cannot mulligan a card twice"));
                    }
                    ordered.push(c);
                }
                // Remove from the end without changing the declared return order.
                let mut removal = indices;
                let removal = &mut removal[..selected.len()];
                removal.sort_unstable();
                for &index in removal.iter().rev() {
                    p.remove_hidden_hand_card(index as usize, |_| true, |_| true);
                }
                let mut atlas_back = 0usize;
                let mut spell_back = 0usize;
                for &c in &ordered {
                    if !no_atlas && c.def().card_type == CardType::Site {
                        p.atlas.insert(0, c);
                        atlas_back += 1;
                    } else {
                        p.spellbook.insert(0, c);
                        spell_back += 1;
                    }
                }
                if atlas_back > 0 {
                    draw_atlas(state, player, atlas_back);
                }
                if spell_back > 0 {
                    draw_spellbook(state, player, spell_back);
                }
                state.players[player as usize].kept_hand = true;
            }
            _ => return Err(ActionError::InvalidPhase("must mulligan or keep")),
        }
        if state.phase != Phase::Over && state.players[0].kept_hand && state.players[1].kept_hand {
            state.active_player = state.first_player;
            if !crate::turn::start::offer_opening_look(state) {
                begin_first_turn::<TRACE, R>(state, registry, trace);
            }
        }
        return Ok(());
    }

    if player != state.active_player {
        return Err(ActionError::WrongPlayer("not active player"));
    }

    if matches!(action, Action::AvatarDrawSite | Action::AvatarPlaySite { .. } | Action::PlayCollectionSite { .. }
        | Action::AvatarPlayAtlasSite { .. } | Action::PullApart { source: PullApartSource::Site { .. }, .. }
        | Action::PlaySiteCopy { .. })
        && state.avatar_of(player).is_some_and(|avatar| avatar.card.replaces_avatar_on_cast())
    {
        return Err(ActionError::RuleViolation("this Avatar has no site ability"));
    }
    if state.phase == Phase::Start {
        if state.turn == 1 {
            let mut opening = Vec::new();
            crate::actions::offer_home_sites(state, player, &mut opening);
            if !opening.contains(&action) {
                return Err(ActionError::InvalidPhase("resolve the opening site first"));
            }
            state.phase = Phase::Main;
        } else {
            let Action::DrawChoice { deck } = action else {
                return Err(ActionError::InvalidPhase("resolve the start-of-turn draw first"));
            };
            if deck == DeckChoice::Atlas && state.has_no_atlas(player) {
                return Err(ActionError::RuleViolation("Magician has no atlas"));
            }
            crate::resolution::draw::cards::<TRACE>(state, player, deck, 1, trace);
            if state.phase != Phase::Over {
                state.phase = Phase::Main;
            }
            return Ok(());
        }
    }

    if let Action::ActivateAbility { source_id, ability } = action
        && crate::actions::registered::activate::<TRACE, R>(state, player, source_id, ability, registry, trace)?
    {
        return Ok(());
    }

    match action {
        Action::RaiseMinion { .. } => {
            return Err(ActionError::InvalidChoice("no cemetery choice pending"));
        }
        Action::DrawChoice { .. } => return Err(ActionError::InvalidPhase("already in main phase")),
        Action::AvatarDrawSite => {
            let av_id = state.players[player as usize].avatar_unit_id;
            let idx = state.unit_index(av_id).ok_or("no avatar")?;
            if !site_play::can_draw_site(state, player, &state.units[idx]) {
                return Err(ActionError::RuleViolation("avatar cannot use the standard site action"));
            }
            let avatar = state.units[idx];
            state.units[idx].tapped = true;
            site_play::druid_follow_up(state, &avatar, player);
            crate::resolution::draw::cards::<TRACE>(state, player, DeckChoice::Atlas, 1, trace);
            site_play::finish_site_play::<TRACE, R>(state, registry, trace);
        }
        Action::PlayCollectionSite { card, sq } => {
            site_play::play_collection_site::<TRACE, R>(state, player, card, sq, registry, trace)?;
        }
        Action::AvatarPlaySite { hand_idx, sq } => {
            let av_id = state.players[player as usize].avatar_unit_id;
            let av_idx = state.unit_index(av_id).ok_or("no avatar")?;
            let avatar = state.units[av_idx];
            let card = site_play::validate_hand_site(state, player, &avatar, hand_idx, sq)?;
            site_play::commit_site_play::<TRACE, R>(
                state, &avatar, Some(hand_idx), crate::state::Site::played(card, player, sq),
                None, registry, trace,
            );
        }
        Action::PlaySiteCopy { hand_idx, sq, source_sq } => {
            let placement = site_play::MirrorPlacement { sq, source_sq, direction: None };
            site_play::play_mirror::<TRACE, R>(state, player, hand_idx, placement, registry, trace)?;
        }
        Action::AvatarPlayAtlasSite { sq } => {
            site_play::play_from_atlas::<TRACE, R>(state, player, sq, registry, trace)?;
        }
        Action::PullApart { source, sq, direction } => {
            crate::catalog::rift::pull_apart::<TRACE, R>(state, player, source, sq, direction, registry, trace)?;
        }
        Action::ActivateSite { sq, target } => {
            crate::sites::activation::apply::<TRACE, R>(state, player, sq, target, registry, trace)?;
        }
        Action::SpringTrap { sq, .. } | Action::SpringTrapAt { sq, .. } | Action::SpringTrapAlong { sq, .. } | Action::SpringDirectionalTrap { sq, .. } => {
            site_play::spring_trap::<TRACE, R>(state, player, sq, action, registry, trace)?;
        }
        Action::CastSpell { .. }
        | Action::CastSpellFrom { .. }
        | Action::CastMinion { .. }
        | Action::CastMinionWithCaster { .. }
        | Action::CastCemeteryMinion { .. }
        | Action::CastArtifact { .. }
        | Action::CastFacingArtifact { .. }
        | Action::CastCarriedArtifact { .. }
        | Action::CastAura { .. }
        | Action::CastBorderAura { .. } => {
            crate::casting::permanent::cast::<TRACE, R>(state, player, action, registry, trace)?;
        }
        Action::ClaimTreasure { artifact_id } => {
            crate::catalog::marked_document::claim(state, player, artifact_id)?;
            check_state_based_with::<TRACE,R>(state, registry, trace);
        }
        Action::SiteAttack { at, target_id } => {
            crate::combat::site::attack::<TRACE,R>(state, player, at, target_id, registry, trace)?;
        }
        Action::Constrict { .. } => {
            crate::movement::constrict::activate::<TRACE,R>(state, player, action, registry, trace)?;
        }
        Action::CastByBanishment { .. } => {
            crate::casting::permanent::inheritance::cast::<TRACE, R>(state, player, action, registry, trace)?;
        }
        Action::CastCemeteryMagic { cemetery_idx, caster_id } => {
            let cast = crate::unit_magic::PreparedMagic::from_cemetery(state, player, cemetery_idx, caster_id)?;
            let owner = state.effective_cemetery_owner(player);
            cast.reserve_cemetery(state, owner, registry)?;
            let card = state.players[usize::from(owner)].remove_cemetery_card(cemetery_idx);
            cast.cast::<TRACE, R>(state, owner, registry, trace);
            crate::catalog::equipment_rules::record_bearer_magic_cast(state, caster_id);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, card);
        }
        Action::CastMagic { hand_idx, caster_id, .. }
        | Action::CastMagicWithX { hand_idx, caster_id, .. } => {
            let idx = usize::from(hand_idx);
            let physical = *state.players[player as usize].hand.get(idx).ok_or(ActionError::InvalidChoice("invalid hand idx"))?;
            let card = crate::catalog::equipment_rules::hand_spell(state, player, physical);
            let request = crate::unit_magic::MagicRequest::from_action(caster_id, action);
            let cast = crate::unit_magic::PreparedMagic::new(state, player, card, request)?.paid_with(physical);
            cast.reserve_cemetery(state, player, registry)?;
            let played_card = state.players[player as usize].remove_hand_card(idx);
            cast.cast::<TRACE, R>(state, player, registry, trace);
            crate::catalog::equipment_rules::record_bearer_magic_cast(state, caster_id);
            crate::catalog::equipment_rules::level_artifacts_matching_cost(state, player, played_card);
        }
        Action::CastSiteMagic { hand_idx, sq, region, target_sq } => {
            crate::casting::site_spellcaster::cast::<TRACE, R>(
                state, player, CastSource::Hand(hand_idx), Loc { sq, region }, target_sq, registry, trace,
            )?;
        }
        Action::CastPlunderedSiteMagic { cemetery_idx, at, target_sq } => {
            crate::casting::site_spellcaster::cast::<TRACE, R>(
                state, player, CastSource::Plundered(cemetery_idx), at, target_sq, registry, trace,
            )?;
        }
        Action::FloodAndTeleport { sq } => {
            let avatar = *state.avatar_of(player).ok_or("no avatar")?;
            crate::catalog::water_avatar::activate::<TRACE, R>(state, avatar, sq, true, registry, trace)?;
        }
        Action::ActivateAbility { source_id, ability: Activation::RevealAtlas } => {
            site_play::reveal_unplayable_top::<TRACE>(state, player, source_id, trace)?;
        }
        Action::ActivateAbility { source_id, ability: Activation::Push { pusher_id, direction } } => {
            crate::catalog::rolling_boulder::push::<TRACE, R>(state, player, source_id, pusher_id, direction, registry, trace)?;
        }
        Action::ActivateAbility { source_id, ability: Activation::ApplyPenalty { target_id, penalty } } => {
            crate::catalog::witch::activate::<TRACE>(state, player, source_id, target_id, penalty, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility { source_id, ability: Activation::TransformFromHand { hand_idx } } => {
            crate::catalog::hand_transform::activate::<TRACE>(state, player, source_id, hand_idx, trace)?;
            if crate::resolution::draw::pending(state).is_none() {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        Action::ActivateAbility {
            source_id, ability: Activation::Aim(_) | Activation::BanishFromCemetery { .. }
                | Activation::UnitAt { .. } | Activation::WithUnit { .. }
                | Activation::LaunchAt { .. } | Activation::StorePower { .. } | Activation::SpendPower(_),
        } if state.unit_index(source_id).is_none() => {
            let slot = state.artifacts.iter().position(|a| a.id == source_id).ok_or("missing source")?;
            let ability = state.artifacts[slot].card.artifact_activation().ok_or("no artifact ability")?;
            ability.activate::<TRACE, R>(state, player, slot, action, registry, trace)?;
        }
        Action::ActivateAbility { ability: Activation::UnitAt { .. } | Activation::WithUnit { .. } | Activation::LaunchAt { .. }
            | Activation::StorePower { .. } | Activation::SpendPower(_), .. } => {
            return Err(ActionError::RuleViolation("ability requires an artifact"));
        }
        Action::ActivateAbility { source_id, ability: Activation::BanishFromCemetery { owner, index } } => {
            if state.effective_cemetery_owner(player) != owner {
                return Err(ActionError::RuleViolation("choose a card in the cemetery you control"));
            }
            crate::catalog::special_actions::activate_ability::<TRACE, R>(state, player, source_id, index, registry, trace)?;
            if state.special_actions.prompt.is_none() {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        Action::ActivateAbility { ability: Activation::BanishAt { .. } | Activation::Discard { .. }, .. } => {
            return Err(ActionError::RuleViolation("invalid registered payment"));
        }
        Action::ActivateAbility { source_id, ability: Activation::TapForMana } => {
            crate::catalog::site_modifiers::tap_for_income(state, player, source_id)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility { source_id, ability: Activation::SwapSites { first, second } } => {
            crate::catalog::minion_turn_choices::activate_ability::<TRACE>(state, player, source_id, first, second, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility { source_id, ability: Activation::DiscardAt { hand_idx, sq } } => {
            crate::catalog::site_triggers::activate_ability::<TRACE, R>(
                state, player, source_id, hand_idx, sq, registry, trace,
            )?;
        }
        Action::ActivateAbility { source_id, ability: Activation::Aim(direction) } => {
            crate::catalog::unit_projectiles::activate_ability::<TRACE, R>(state, player, source_id, direction, registry, trace)?;
        }
        Action::ActivateAbility { source_id, ability: ability @ (Activation::Search | Activation::PlayAtlas { .. } | Activation::PlayAtlasInRift { .. }) } => {
            crate::catalog::genesis_zones::activate_ability::<TRACE, R>(state, player, source_id, ability, registry, trace)?;
            if crate::resolution::draw::pending(state).is_none() {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        Action::ActivateAbility { source_id, ability: Activation::FreeCaptive { unit_id, restraint } } => {
            crate::catalog::release::activate::<TRACE>(state, player, source_id, unit_id, restraint, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility {
            source_id,
            ability: ability @ (Activation::BreakStealth | Activation::ThrowArtifact { .. }),
        } => {
            crate::catalog::minion_flights::activate_ability::<TRACE, R>(state, player, source_id, ability, registry, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility { source_id, ability: Activation::SummonCompanion } => {
            crate::catalog::druid::activate::<TRACE, R>(state, player, source_id, registry, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility {
            source_id, ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index },
        } => {
            crate::catalog::minion_conditions::resolve_skeleton_sacrifice_summon(
                state, player, source_id, index,
            )?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility { source_id, ability: Activation::TapForRoll { grantor_id } } => {
            crate::random::fish::<TRACE, R>(state, player, source_id, grantor_id, registry, trace)?;
        }
        Action::ActivateAbility {
            source_id,
            ability: ability @ (Activation::LaunchProjectile | Activation::SacrificeToSummon { from: SummonSource::Hand, .. }
                | Activation::StealArtifact { .. } | Activation::ThrowUnit { .. } | Activation::PullUnit { .. }),
        } => {
            crate::catalog::minion_drags::activate_ability::<TRACE, R>(state, player, source_id, ability, registry, trace)?;
            if state.projectile.is_none() {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        Action::ActivateAbility {
            source_id,
            ability: ability @ (Activation::CopyDeadMinion { .. } | Activation::DiscardForControl { .. }),
        } => {
            crate::catalog::identity_control::activate_ability::<TRACE>(state, player, source_id, ability, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility {
            source_id,
            ability: ability @ (Activation::BorrowSetAside | Activation::BanishForAbilities { .. }
                | Activation::DigestSite | Activation::StartFight),
        } => {
            crate::catalog::borrowed_abilities::activate_ability::<TRACE>(state, player, source_id, ability, trace)?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::ActivateAbility {
            source_id,
            ability: Activation::Printed { slot: ability_idx, target_sq, target_unit },
        } => {
            if ability_idx == 0 && let Some(slot) = state.unit_index(source_id)
                && matches!(state.units[slot].card.animation_rule(),Some(crate::generated_rule_permissions::AnimationRule::TapToControlAndAnimateAtCost{..}))
            {
                let card = state.units[slot].card;
                crate::ecs::animation::activate(state, player, action)?;
                if TRACE { trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Activate }); }
                check_state_based_with::<TRACE, R>(state, registry, trace);
            } else if let Some(ui) = state.unit_index(source_id) {
                let u = state.units[ui];
                if u.controller != player || u.is_disabled() || u.silenced {
                    return Err(ActionError::RuleViolation("unit cannot activate"));
                }
                let ctx = EffectCtx {
                    source_card: u.card,
                    source_unit: Some(source_id),
                    controller: player,
                    sq: u.sq,
                    region: u.region,
                    target_unit,
                    target_sq,
                };
                if crate::catalog::water_avatar::is_water_avatar(&u) {
                    if ability_idx != 0 || target_unit.is_some() {
                        return Err(ActionError::RuleViolation("illegal flood ability"));
                    }
                    let sq = target_sq.ok_or("choose a site to flood")?;
                    crate::catalog::water_avatar::activate::<TRACE, R>(state, u, sq, false, registry, trace)?;
                    return Ok(());
                } else if u.is_avatar && let Some(AvatarActivation::StepTowardClosestEvil { .. }) = u.card.avatar_activation() {
                    let mut valid = false;
                    if ability_idx == 0 {
                        crate::actions::persecutor_choices(state, &u, |sq, unit| {
                            valid |= (target_sq, target_unit) == (sq, unit);
                        });
                    }
                    if !valid {
                        return Err(ActionError::RuleViolation("illegal Persecutor ability"));
                    }
                    state.persecutor_used = true;
                    if let Some(sq) = target_sq {
                        let path = MovePath::from_steps(&[Loc { sq, region: u.region }]).expect("validated step");
                        walk::<TRACE, R>(state, u.id, path, registry, trace);
                    } else {
                        state.persecutor_brand = target_unit;
                    }
                    if TRACE {
                        trace.push(TraceHit { card: u.card, controller: player, hook_kind: HookKind::Activate });
                    }
                } else if matches!(u.card.interaction(),Some(crate::generated_rule_permissions::Interaction::TapNextFreeCastHere{..})) {
                    crate::casting::destination_grant::activate_caelestis(state, ui, ability_idx, target_sq, target_unit)?;
                    if TRACE {
                        trace.push(TraceHit { card: u.card, controller: player, hook_kind: HookKind::Activate });
                    }
                } else if let Some(hook) = registry.on_activate(u.card, ability_idx) {
                    state.kill_credit.record(crate::ecs::credit::Cause::Ability, Some(u.id), None);
                    if TRACE {
                        trace.push(TraceHit {
                            card: u.card,
                            controller: player,
                            hook_kind: HookKind::Activate,
                        });
                    }
                    hook(state, &ctx);
                } else {
                    return Err(ActionError::RuleViolation("unit has no such ability"));
                }
                if crate::resolution::draw::pending(state).is_none() {
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                }
            } else if let Some(ai) = state.artifacts.iter().position(|a| a.id == source_id) {
                let a = state.artifacts[ai];
                if matches!(a.card.collection_access(),Some(crate::generated_rule_permissions::CollectionAccessRule::RipToDraw {..})) {
                    if ability_idx != 0 || target_sq.is_some() || target_unit.is_some() {
                        return Err(ActionError::RuleViolation("illegal artifact ability choice"));
                    }
                    crate::collection::activate_rip::<TRACE>(state, player, ai, trace)?;
                    check_state_based_with::<TRACE, R>(state, registry, trace);
                    return Ok(());
                }
                if let Some(ability) = a.card.artifact_activation() {
                    ability.activate::<TRACE, R>(state, player, ai, action, registry, trace)?;
                    return Ok(());
                }
                if state.artifact_controller(&a) != Some(player) {
                    return Err(ActionError::RuleViolation("artifact not controlled"));
                }
                if state.artifact_silenced_by_acid_rain(&a) {
                    return Err(ActionError::RuleViolation("artifact is silenced"));
                }
                let ctx = EffectCtx {
                    source_card: a.card,
                    source_unit: None,
                    controller: player,
                    sq: a.sq,
                    region: a.region,
                    target_unit,
                    target_sq,
                };
                if let Some(hook) = registry.on_activate(a.card, ability_idx) {
                    state.kill_credit.record(crate::ecs::credit::Cause::Ability, a.carried_by, None);
                    if TRACE {
                        trace.push(TraceHit {
                            card: a.card,
                            controller: player,
                            hook_kind: HookKind::Activate,
                        });
                    }
                    hook(state, &ctx);
                }
                check_state_based_with::<TRACE, R>(state, registry, trace);
            } else {
                return Err(ActionError::RuleViolation("unknown source"));
            }
        }
        Action::PickUp { unit_id, artifact_id } | Action::Drop { unit_id, artifact_id } => {
            let slot = state.artifacts.iter().position(|artifact| artifact.id == artifact_id)
                .ok_or("no artifact")?;
            change_cargo(state, player, unit_id, 1 << slot, 0, matches!(action, Action::PickUp { .. }))?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::PickUpArtifacts { unit_id, slots } | Action::DropArtifacts { unit_id, slots } => {
            if slots.count_ones() < 2 {
                return Err(ActionError::RuleViolation("choose at least two artifacts"));
            }
            change_cargo(state, player, unit_id, slots, 0, matches!(action, Action::PickUpArtifacts { .. }))?;
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::PickUpCargo { unit_id, artifacts, units } | Action::DropCargo { unit_id, artifacts, units } => {
            if units == 0 {
                return Err(ActionError::RuleViolation("choose at least one passenger"));
            }
            let pulled = matches!(action, Action::PickUpCargo { .. })
                && crate::catalog::special_actions::pick_up_enemies::<TRACE, R>(
                    state, player, unit_id, artifacts, units, registry, trace,
                )?;
            if !pulled {
                change_cargo(state, player, unit_id, artifacts, units, matches!(action, Action::PickUpCargo { .. }))?;
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
        }
        Action::MoveUnit { unit_id, dest } | Action::MoveAndAttack { attacker_id: unit_id, dest, .. } => {
            let mover = state.units[state.unit_index(unit_id).ok_or("no unit")?];
            if !can_move_or_attack(state, player, &mover) {
                return Err(ActionError::RuleViolation("unit cannot move"));
            }
            let path = shortest_path(state, &mover, dest).ok_or("destination not reachable")?;
            let attack = match action {
                Action::MoveAndAttack { target, .. } => Some(target),
                _ => None,
            };
            move_and_attack::<TRACE, R>(state, mover, path, &[], attack, registry, trace)?;
        }
        Action::MoveByPath { unit_id, path, attack } => {
            let index = state.unit_index(unit_id).ok_or("no unit")?;
            let mover = state.units[index];
            if !can_move_or_attack(state, player, &mover) {
                return Err(ActionError::RuleViolation("illegal movement path"));
            }
            if path.is_empty() && attack.is_none() {
                // Codex, Move & Attack. Both parts are optional. No step means no movement
                // effects, but declining the attack can still lead to an interception.
                state.site_triggers.one_step_origin = None;
                state.units[index].tapped = true;
                crate::combat::offer_move_attack(state, state.units[index]);
            } else {
                if !valid_path(state, &mover, path) {
                    return Err(ActionError::RuleViolation("illegal movement path"));
                }
                if attack.is_some() || !crate::movement::route::begin(state, mover, path, None, registry) {
                    move_and_attack::<TRACE, R>(state, mover, path, &[], attack, registry, trace)?;
                }
            }
        }
        Action::AttackUnit { .. } | Action::AttackUnitAt { .. } | Action::AttackSite { .. } => {
            let (attacker_id, target) = match action {
                Action::AttackUnit { attacker_id, target_id } => (attacker_id, AttackTarget::Unit(target_id)),
                Action::AttackUnitAt { attacker_id, target_id, at } => (attacker_id, AttackTarget::UnitAt { unit_id: target_id, at }),
                Action::AttackSite { attacker_id, sq } => (attacker_id, AttackTarget::SiteAt(sq)),
                _ => unreachable!(),
            };
            let index = state.unit_index(attacker_id).ok_or("no attacker")?;
            let attacker = state.units[index];
            let here = Loc { sq: attacker.sq, region: attacker.region };
            let target = if target == AttackTarget::SiteAt(here.sq) { AttackTarget::Site } else { target };
            if !can_move_or_attack(state, player, &attacker)
                || !target_allowed(state, &attacker, here, target)
            {
                return Err(ActionError::InvalidTarget("illegal attack"));
            }
            state.units[index].tapped = true;
            begin_attack::<TRACE, R>(state, index, target, registry, trace);
        }
        Action::Pursue { .. } | Action::OrderPursuit { .. } => return Err(ActionError::InvalidChoice("no pursuit pending")),
        Action::PathShot { .. } => return Err(ActionError::InvalidChoice("no movement shot pending")),
        Action::ShootRanged { unit_id, direction } => {
            crate::combat::projectile::shoot_ranged::<TRACE, R>(state, player, unit_id, direction, registry, trace)?;
        }
        Action::SummonEvil { source_id, hand_idx, dest } => {
            crate::catalog::mephistopheles::summon::<TRACE, R>(state, player, source_id, hand_idx, dest, registry, trace)?;
        }
        Action::TransformSite { sq } => {
            let card = crate::ecs::identity::transform_site(state, player, sq)?;
            if TRACE {
                trace.push(TraceHit { card, controller: player, hook_kind: HookKind::Activate });
            }
            check_state_based_with::<TRACE, R>(state, registry, trace);
        }
        Action::CopyFromCemetery { source_id } => crate::catalog::archimago::start(state, player, source_id)?,
        Action::CastBuriedMagic { .. } | Action::DeclineBuriedMagic => unreachable!("handled cemetery choice"),
        Action::ChooseCemeteryCard { .. } | Action::CastCopiedMagic { .. } => unreachable!("handled cemetery and copy replies"),
        Action::EndTurn => crate::turn::end::start::<TRACE, R>(state, registry, trace),
        _ => return Err(ActionError::InvalidPhase("invalid action in main phase")),
    }

    Ok(())
}

pub(crate) fn finish_end_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, owner: Option<crate::ecs::frame::FrameId>, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    state.expire_end_effects();
    if state.minion_conditions.is_allocated() {
        crate::catalog::minion_conditions::on_turn_end(state, state.active_player);
    }
    if state.minion_entry.is_allocated() {
        crate::catalog::minion_entry::on_turn_end(state, state.active_player);
    }
    if state.minion_turn_choices.is_allocated() {
        crate::catalog::minion_turn_choices::on_turn_end(state);
    }
    if state.cast_costs.is_allocated() {
        crate::casting::costs::on_turn_end(state);
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if state.death_flow.is_some() {
        crate::resolution::death::attach_caller(state, owner, crate::resolution::death::Continuation::AfterTurn);
        return;
    }
    finish_after_turn::<TRACE, R>(state, owner, registry, trace);
}

pub(crate) fn finish_after_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, owner: Option<crate::ecs::frame::FrameId>, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    if crate::turn::end::return_trinkets::<TRACE>(state, trace) {
        check_state_based_with::<TRACE, R>(state, registry, trace);
        if state.death_flow.is_some() {
            crate::resolution::death::attach_caller(state, owner, crate::resolution::death::Continuation::AdvanceTurn);
            return;
        }
    }
    advance_turn::<TRACE, R>(state, registry, trace);
}

pub(crate) fn advance_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.phase != Phase::Over {
        for seat in &mut state.players {
            seat.plundered_cemetery.clear();
            seat.died_this_turn.clear();
        }
        state.persecutor_used = false;
        state.persecutor_brand = None;
        state.active_player = 1 - state.active_player;
        while state.skipped_turns[state.active_player as usize] > 0 {
            state.skipped_turns[state.active_player as usize] -= 1;
            state.active_player = 1 - state.active_player;
        }
        state.turn += 1;
        let seat = 1 << state.active_player;
        state.turn_controlled = state.pending_control & seat != 0;
        state.pending_control &= !seat;
        state.prohibited_spells.retain(|&(until, _)| until != state.active_player);
        for unit in &mut state.units {
            unit.killed_for_last_turn = std::mem::take(&mut unit.killed_for_this_turn);
        }
        state.drawn_this_turn = [0; 2];
        state.non_fire_casts = [false; 2];
        state.air_thresholds_cast_this_turn = [0; 2];
        state.mix_buffs.clear();
        begin_turn::<TRACE, R>(state, state.active_player, registry, trace);
    }
}

pub(crate) fn move_and_attack<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    mover: Unit,
    path: MovePath,
    extra: &[Loc],
    attack: Option<AttackTarget>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let dest = extra.last().copied().or_else(|| path.destination()).ok_or("empty movement path")?;
    if attack.is_some_and(|target| !target_allowed(state, &mover, dest, target)) {
        return Err("illegal attack");
    }
    let index = state.unit_index(mover.id).expect("validated mover");
    state.site_triggers.one_step_origin = if path.steps().count() == 1 {
        Some((mover.id, mover.sq))
    } else {
        None
    };
    state.units[index].tapped = true;
    MoveAttack {
        walk: Walk::extended(mover.id, path, extra),
        dest,
        finish: attack.map_or(MoveFinish::ChooseAttack, MoveFinish::Declared),
    }
    .resume::<TRACE, R>(state, registry, trace);
    Ok(())
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct MoveAttack {
    pub(crate) walk: Walk,
    dest: Loc,
    finish: MoveFinish,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(tag = "variant", content = "fields"))]
enum MoveFinish {
    ChooseAttack,
    Declared(AttackTarget),
    Hunt(u16),
    Intercept,
}

impl MoveAttack {
    pub(crate) fn hunt(walk: Walk, dest: Loc, target: u16) -> Self {
        Self { walk, dest, finish: MoveFinish::Hunt(target) }
    }

    pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
        mut self,
        state: &mut GameState,
        registry: &R,
        trace: &mut Vec<TraceHit>,
    ) {
        let completed = self.walk.run_move_and_attack::<TRACE, R>(state, registry, trace);
        if completed.is_none() {
            if crate::movement::pursuit::waiting(state) && state.death_flow.is_none() {
                crate::movement::pursuit::interrupt(state, crate::movement::shot::Path::Attack(self));
                return;
            }
            if self.walk.awaiting_shot {
                crate::movement::shot::suspend(state, self.walk.id, crate::movement::shot::Path::Attack(self));
                return;
            }
            if state.death_flow.is_some()
                || (crate::resolution::death::executing_wave(state) && state.depth_response.is_none())
            {
                crate::resolution::death::suspend_step(state, crate::resolution::death::Continuation::MoveAttack(self));
            } else if let Some(response) = state.depth_response.as_mut() {
                response.hold_move_attack(self);
            }
            return;
        }
        if completed != Some(true) && matches!(self.finish, MoveFinish::Declared(_) | MoveFinish::Hunt(_)) {
            self.finish = MoveFinish::Intercept;
        }
        crate::catalog::permanent_actions::surfaced_treasures::<TRACE>(state, trace);
        if let Some(draw) = state.declared_draw.as_mut() {
            draw.suspend(crate::resolution::declared_draw::Continuation::MoveAttack(Box::new(self)));
            return;
        }
        if state.phase == Phase::Over {
            return;
        }
        let Some(index) = state.unit_index(self.walk.id) else {
            return;
        };
        let arrived = state.units[index];
        let here = Loc {
            sq: arrived.sq,
            region: arrived.region,
        };
        if let MoveFinish::Hunt(target) = self.finish {
            if !arrived.is_disabled() && here==self.dest {
                crate::combat::hunt_attack::<TRACE,R>(state,arrived.id,target,registry,trace);
            }
        } else if matches!(self.finish, MoveFinish::ChooseAttack)
            || matches!(self.finish, MoveFinish::Declared(target)
                if !crate::catalog::minion_triggers::permits_attack_choice(state, &arrived, Some(target)))
        {
            // An arrival can create a compulsory target after the shortcut was declared.
            crate::combat::offer_move_attack(state, arrived);
        } else if let MoveFinish::Declared(target) = self.finish
            && !arrived.is_disabled()
            && here == self.dest
            && target_allowed(state, &arrived, here, target)
        {
            if TRACE {
                trace.push(TraceHit {
                    card: arrived.card,
                    controller: arrived.controller,
                    hook_kind: HookKind::MoveAttackResolved,
                });
            }
            begin_attack::<TRACE, R>(state, index, target, registry, trace);
        } else {
            crate::combat::offer_intercept(state, self.walk.id);
        }
    }
}

/// The strike's declared damage and the state needed to finish it after prevention.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub(crate) struct PreparedStrike {
    source_id: u16,
    target_id: u16,
    source: CardId,
    damage: i16,
    lethal: bool,
    previous_damage: i16,
    spends_lance: bool,
    modifiers: crate::damage::modify::Strike,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    keeps_stealth: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    ranged: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    healing_player: Option<PlayerId>,
    /// How many effects on this strike heal each player.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "no_healing"))]
    next_strike_healing: [u8; 2],
}

#[cfg(feature = "serde")]
pub(crate) fn no_healing(healing: &[u8; 2]) -> bool {
    *healing == [0; 2]
}

impl PreparedStrike {
    pub(crate) fn begin(state: &mut GameState, source_id: u16, target_id: u16) -> Option<Self> {
        Self::begin_for(state, source_id, target_id, None)
    }

    /// `amount` replaces the unit's power, as in "strike for D6 damage".
    pub(crate) fn begin_for(state: &mut GameState, source_id: u16, target_id: u16, amount: Option<i16>) -> Option<Self> {
        let mut strike = Self::prepare_for(state, source_id, target_id, amount)?;
        crate::catalog::identity_control::note_strike(state, source_id, target_id);
        crate::catalog::area_effects::note_strike(state, source_id, target_id);
        state.immediate_magic.spend_strike_doublings(strike.modifiers.player);
        strike.take_healing(state);
        Some(strike)
    }

    /// Spend the effects waiting for this unit's next strike, even if no damage gets through.
    pub(crate) fn take_healing(&mut self, state: &mut GameState) {
        self.next_strike_healing = state
            .immediate_magic
            .as_mut()
            .map_or([0; 2], |m| m.take_strike_healing(self.source_id));
    }

    pub(crate) fn prepare(state: &GameState, source_id: u16, target_id: u16) -> Option<Self> {
        Self::prepare_for(state, source_id, target_id, None)
    }

    pub(crate) fn origin(&self) -> crate::damage::modify::Origin {
        crate::damage::modify::Origin { unit: Some(self.source_id), strike: Some(self.modifiers) }
    }

    pub(crate) fn has_modifiers(&self) -> bool {
        self.modifiers.has_modifiers()
    }

    fn prepare_for(state: &GameState, source_id: u16, target_id: u16, amount: Option<i16>) -> Option<Self> {
        let source = state.unit_index(source_id)?;
        let target = state.unit_index(target_id)?;
        let unit = state.units[source];
        if state.phase == Phase::Over || unit.is_disabled() {
            return None;
        }
        let lance_bonus = crate::catalog::lance::bonus(state, source_id);
        // A set amount replaces only the unit's power. A Lance still adds to it.
        let damage = amount.unwrap_or_else(|| state.unit_attack(&unit))
            + crate::combat::strike_modifiers::bonus_against_unit(state, &unit, &state.units[target]);
        let lethal = state.unit_keywords(&unit).has(Keywords::LETHAL);
        Some(Self {
            source_id,
            target_id,
            source: unit.card,
            damage,
            lethal,
            previous_damage: state.units[target].damage,
            spends_lance: lance_bonus > 0,
            modifiers: crate::damage::modify::Strike::unit(state, unit.controller, lance_bonus > 0),
            keeps_stealth: false,
            ranged: false,
            healing_player: crate::combat::strike_modifiers::healing_player(state, &unit),
            next_strike_healing: [0; 2],
        })
    }

    pub(crate) fn source(self) -> CardId {
        self.source
    }

    pub(crate) fn ranged(mut self) -> Self {
        self.ranged = true;
        self
    }

    pub(crate) fn keeping_stealth(mut self) -> Self {
        self.keeps_stealth = true;
        self
    }

    pub(crate) fn unit_source(self) -> crate::damage::prevention::UnitSource {
        crate::damage::prevention::UnitSource::new(self.source_id, self.ranged)
    }

    pub(crate) fn damage(self) -> (u16, i16) {
        (self.target_id, self.damage)
    }

    pub(crate) fn lethal(self) -> bool {
        self.lethal
    }

    pub(crate) fn heal(self, state: &mut GameState, amount: i16) {
        if amount <= 0 {
            return;
        }
        for player in crate::combat::strike_modifiers::healed_players(self.healing_player, self.next_strike_healing) {
            crate::effects::gain_avatar_life(state, player, amount);
        }
    }

    pub(crate) fn rack_triggers(self, state: &GameState) -> Vec<crate::catalog::rack::Stretch> {
        let mut stretches = Vec::new();
        crate::catalog::rack::capture(state, self.source_id, self.target_id, &mut stretches);
        stretches
    }

    pub(crate) fn credit_recipient(self, state: &mut GameState, recipient: u16) {
        state.kill_credit.record(crate::ecs::credit::Cause::Damage, Some(self.source_id), Some(recipient));
    }

    /// The same strike on another unit struck at the same moment.
    pub(crate) fn striking(self, target_id: u16) -> Self {
        Self { target_id, ..self }
    }

    /// Remember what this strike splashes. `amount` includes every modifier but no prevention.
    pub(crate) fn plan_splash(self, state: &mut GameState, amount: i16) {
        if amount <= 0 {
            return;
        }
        let hits = crate::catalog::artifacts_avatars::splashes(state, self.source_id, self.target_id, amount);
        state.minion_conditions.splash_after_strike.extend(hits);
    }

    pub(crate) fn finish(self, state: &mut GameState, death_blows: u8) {
        if state.unit_index(self.target_id)
            .is_some_and(|index| state.units[index].damage > self.previous_damage)
        {
            state.kill_credit.record(crate::ecs::credit::Cause::Damage, Some(self.source_id), Some(self.target_id));
        }
        if self.spends_lance {
            crate::catalog::lance::break_after_strike(state, self.source_id);
        }
        crate::combat::strike_modifiers::finish(state, self.source_id, self.target_id);
        // A strike interacts after prevention and healing, even for zero
        // damage. A printed exception follows the strike through suspension.
        if self.keeps_stealth {
            if let Some(slot) = state.unit_index(self.source_id) {
                state.units[slot].turn_actions |= Unit::INTERACTED;
            }
        } else {
            self.unit_source().finish_damage(state);
        }
        crate::effects::finish_death_blows(state, death_blows);
    }
}

/// Start a strike outside a fight. Does nothing during a pending decision
/// or after game over. Answer [pending decisions](GameState::response_player)
/// through [apply_action_with]. For immediate resolution, call [finish_action]
/// after the last instruction of the effect.
pub fn strike_unit(state: &mut GameState, source_id: u16, target_id: u16) {
    use crate::damage::scripted::{self, Return};

    if state.phase == Phase::Over || state.has_pending_response() {
        return;
    }
    scripted::start_strike::<false, _>(
        state, source_id, target_id, Return::Caller, &*crate::RULES, &mut Vec::new(),
    );
}

/// Resolve several strikes by one unit as a single event: each counts as its "next strike".
pub(crate) fn strike_units_together(state: &mut GameState, source_id: u16, targets: &[u16]) -> Vec<PreparedStrike> {
    let mut targets: smallvec::SmallVec<[u16; 8]> = targets.into();
    targets.sort_unstable();
    let mut strikes: Vec<PreparedStrike> =
        targets.iter().filter_map(|&target| PreparedStrike::prepare(state, source_id, target)).collect();
    let Some(source) = state.unit_index(source_id).filter(|_| !strikes.is_empty()) else { return strikes };
    for strike in &strikes {
        crate::catalog::identity_control::note_strike(state, source_id, strike.target_id);
        crate::catalog::area_effects::note_strike(state, source_id, strike.target_id);
    }
    let controller = state.units[source].controller;
    if let Some(magic) = state.immediate_magic.as_mut() {
        magic.spend_strike_doublings(controller);
    }
    // The whole group is one event, and the first strike heals for all of its damage.
    strikes[0].take_healing(state);
    // The bonus was sampled for every target, but only one strike breaks the Lance.
    for strike in strikes.iter_mut().skip(1) {
        strike.spends_lance = false;
    }
    strikes
}

fn change_cargo(
    state: &mut GameState,
    player: PlayerId,
    unit_id: u16,
    artifacts: u16,
    units: u64,
    picking_up: bool,
) -> Result<(), &'static str> {
    let index = state.unit_index(unit_id).ok_or("no unit")?;
    let unit = state.units[index];
    if unit.controller != player {
        return Err("unit not controlled by this player");
    }
    if artifacts != 0 {
        let (pickup, drop) = crate::actions::artifact_choices(state, &unit);
        let legal = if picking_up { pickup } else { drop };
        if artifacts & !legal != 0 {
            return Err("cannot move the selected artifacts");
        }
    }
    if units != 0 {
        let (pickup, drop) = crate::actions::unit_cargo_choices(state, &unit);
        let legal = if picking_up { pickup } else { drop };
        if units & !legal != 0 {
            return Err("cannot move the selected passengers");
        }
    }
    crate::ecs::attachment::plan_cargo(state, index, artifacts, units, picking_up)
        .map_err(|_| "invalid cargo attachment")?
        .commit();
    if picking_up && artifacts != 0 {
        crate::catalog::equipment_rules::on_artifacts_picked_up(state, player, artifacts);
    }
    Ok(())
}

pub(crate) fn begin_first_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    state.turn = 1;
    begin_turn::<TRACE, R>(state, state.first_player, registry, trace);
}

fn begin_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    state.expire_start_effects(player);
    if state.minion_conditions.is_allocated() {
        crate::catalog::minion_conditions::on_turn_start(state, player);
    }
    if state.minion_entry.is_allocated() {
        crate::catalog::minion_entry::on_turn_start(state, player);
    }
    if state.identity_control.is_allocated() {
        crate::catalog::identity_control::on_turn_start(state, player);
    }
    if state.minion_drags.is_allocated() {
        crate::catalog::minion_drags::on_turn_start(state);
    }
    crate::catalog::equipment_rules::sync_opponent_turn_artifacts(state, player);
    for index in 0..state.units.len() {
        let unit = &mut state.units[index];
        unit.cast_elements = 0;
        unit.spells_cast_this_turn = 0;
        if unit.controller == player {
            state.untap_at(index);
        }
    }
    for site in state.sites.iter_mut().flatten() {
        if site.controller == player {
            site.tapped = false;
        }
    }
    // A deanimated artifact can still be tapped. Its current bearer or
    // Monument controller determines whose Start phase untaps it.
    for index in 0..state.artifacts.len() {
        let artifact = &state.artifacts[index];
        if artifact.tapped && state.artifact_controller(artifact) == Some(player) {
            state.artifacts[index].tapped = false;
        }
    }
    state.untap_auras(player);
    let p = &mut state.players[player as usize];
    p.mana_spent = 0;
    p.mana_gained = 0;
    if state.minion_flights.is_allocated() {
        crate::catalog::minion_flights::on_mana_reset(state, player);
    }

    state.phase = Phase::Start;
    // What has just expired can leave a unit where it can't be. It dies before
    // any trigger offers a choice.
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if state.death_flow.is_some() {
        crate::resolution::death::attach_caller(state, None, crate::resolution::death::Continuation::StartTurn);
        return;
    }
    start_turn::<TRACE, R>(state, registry, trace);
}

pub(crate) fn start_turn<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        return;
    }
    crate::turn::start::start::<TRACE, R>(state, registry, trace);
    if state.phase != Phase::Over && state.start_triggers.is_none() && crate::resolution::draw::pending(state).is_none() {
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn resolve_magic<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    magic: crate::unit_magic::PreparedMagic,
    owner: PlayerId,
    x: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let ctx = magic.context();
    let card = ctx.source_card;
    let zone = magic.final_zone(owner);
    let copied = zone.copied;
    let physical = zone.physical();
    if crate::movement::subsurface::cast_depth::<TRACE, R>(state, &ctx, zone, registry, trace) {
        return;
    }
    if let Some(handler) = crate::generated_effects::spell_handler::<TRACE, R>(card)
        && handler(state, ctx, owner, copied, registry, trace)
    {
        return;
    }
    if crate::catalog::spell_sequences::execute::<TRACE, R>(state, ctx, owner, copied, registry, trace) {
        return;
    }
    if crate::ecs::program::execute_damage_cast::<TRACE, R>(state, ctx, physical, registry, trace) {
        return;
    }
    if let Some(spell) = card.shot_rule() {
        #[cfg(feature = "serde")]
        if matches!(spell, crate::generated_rule_permissions::ShotRule::Explode { .. }) {
            crate::ecs::snapshot::cast_route(card, "Native", "projectile::Fireball");
        }
        crate::combat::projectile::start_cast(state, spell, ctx, zone, x);
        crate::combat::projectile::resume::<TRACE, R>(state, registry, trace);
        if TRACE {
            trace.push(TraceHit { card, controller: ctx.controller, hook_kind: HookKind::Cast });
        }
        return;
    }
    use crate::generated_effects::{CastRule, cast_rule};
    match cast_rule(card) {
        _ if crate::catalog::blink::handles(card) => crate::catalog::blink::start(state, ctx, zone, magic.blessings),
        _ if card.atlas_replacement().is_some() => {
            #[cfg(feature = "serde")]
            crate::ecs::snapshot::cast_route(card, "Native", "terraform::resume");
            crate::catalog::terraform::start::<TRACE, R>(state, ctx, physical, registry, trace);
            return;
        }
        _ if card.atlas_spell().is_some() && registry.on_cast(card).is_none() => {
            #[cfg(feature = "serde")]
            crate::ecs::snapshot::cast_route(card, "Native", "OverflowSpell::cast");
            site_play::OverflowSpell::cast::<TRACE, R>(state, ctx, owner, copied, registry, trace);
            return;
        }
        Some(CastRule::Pact) => crate::catalog::pact::start(state, ctx, owner, magic.site_caster(), copied),
        Some(CastRule::Travel) => crate::catalog::forced_travel::cast(state, ctx, zone, magic.blessings),
        _ if card.entry_spell().is_some() => {
            use crate::generated_rule_permissions::EntrySpell::*;
            if TRACE {
                trace.push(TraceHit { card, controller: ctx.controller, hook_kind: HookKind::Cast });
            }
            match card.entry_spell().unwrap() {
                DealMinionsToRow { back, charge_at_deaths_door } => {
                    #[cfg(feature = "serde")]
                    crate::ecs::snapshot::cast_route(card, "Native", "golden_dawn");
                    crate::resolution::entry_order::golden_dawn::<TRACE, R>(back, charge_at_deaths_door, state, ctx.controller, physical, registry, trace);
                }
                TokensAtBorders { token, diagonal } => {
                    let sites = crate::summon::sites_bordering_enemy(state, ctx.controller, diagonal);
                    crate::summon::summon_tokens_at_sites::<TRACE, R>(
                        state, ctx, sites, token, physical, registry, trace,
                    );
                }
            }
            return;
        }
        _ => {
            if let Some((card, owner)) = physical {
                state.put_in_cemetery(owner, card);
            }
            state.kill_credit.record(crate::ecs::credit::Cause::Magic, ctx.source_unit, None);
            let owns_settlement = fire_on_cast::<TRACE, R>(state, &ctx, registry, trace);
            if !owns_settlement
                && state.flood_choice.is_none()
                && crate::random::pending(state).is_none()
                && crate::resolution::draw::pending(state).is_none()
                && state.pending_search.is_none()
            {
                check_state_based_with::<TRACE, R>(state, registry, trace);
            }
            return;
        }
    }
    if TRACE {
        trace.push(TraceHit { card, controller: ctx.controller, hook_kind: HookKind::Cast });
    }
}

/// Returns true when the cast route owns its settlement.
fn fire_on_cast<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if crate::cemetery::start::<TRACE>(state, ctx, trace) {
        return false;
    }
    let hook = registry.on_cast(ctx.source_card);
    if let Some(owns_settlement) =
        crate::ecs::program::execute_cast::<TRACE, R>(state, *ctx, hook.is_some(), registry, trace)
    {
        return owns_settlement;
    }
    crate::ecs::program::dispatch_hook::<TRACE>(
        state, ctx, HookKind::Cast, hook, CARD_IR[ctx.source_card.0 as usize].on_cast, trace,
    );
    false
}

pub(crate) fn finish_minion_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if crate::resolution::draw::pending(state).is_some() {
        crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::Entry { id });
        return;
    }
    let mut batch = crate::summon::EntryBatch::default();
    batch.push(id);
    batch.resume::<TRACE, R>(state, registry, trace);
}

pub(crate) fn begin_minion_entry<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Option<crate::summon::Arrival> {
    let index = state.unit_index(id)?;
    let unit = state.units[index];
    minion_genesis::<TRACE, R>(state, unit, registry, trace);
    let to = Loc { sq: unit.sq, region: unit.region };
    if let Some(prompt) = state.random_prompt.as_mut() {
        prompt.defer_arrival(crate::summon::Arrival { id, loc: to });
        return None;
    }
    if crate::random::pending(state).is_some() {
        return None;
    }
    if crate::resolution::draw::pending(state).is_some() {
        crate::resolution::draw::defer(state, crate::resolution::draw::FollowUp::Arrival { id, loc: to });
        return None;
    }
    Some(crate::summon::Arrival { id, loc: to })
}

pub(crate) fn minion_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, unit: Unit, registry: &R, trace: &mut Vec<TraceHit>,
) {
    if !unit.is_animist_spirit() && !unit.silenced && !unit.is_disabled() {
        let ctx = EffectCtx {
            source_card: unit.card,
            source_unit: Some(unit.id),
            controller: unit.controller,
            sq: unit.sq,
            region: unit.region,
            target_unit: None,
            target_sq: None,
        };
        fire_genesis::<TRACE, R>(state, &ctx, registry, trace);
    }
}

pub(crate) fn fire_genesis<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: &EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    crate::revelation::genesis(state,ctx);
    if ctx.source_card.archive_cycle().is_some() {
        crate::archive::capture(state);
    }
    if let Some(crate::generated_rule_permissions::EntryChoice::StitchFromOneCemetery{limit})=ctx.source_card.entry_choice() && limit>0 && let Some(id) = ctx.source_unit {
        crate::catalog::stitch::start(state, id, ctx.controller);
    }
    if let Some(crate::generated_rule_permissions::EntryChoice::CastOrdinaryMagicAndBanish{either_cemetery})=ctx.source_card.entry_choice() {
        if let Some(caster) = ctx.source_unit {
            crate::casting::permanent::buried_magic::start(state, ctx.controller, caster, either_cemetery,registry);
        }
        if TRACE {
            trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: HookKind::Genesis });
        }
        return;
    }
    if let Some(EntryCommand::PreviousPlayerControlsNextTurn { include_self }) = ctx.source_card.entry_hand_or_control() {
        state.pending_control |= if include_self { 0b11 } else { 1 << (1 - ctx.controller) };
        if TRACE {
            trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: HookKind::Genesis });
        }
        return;
    }
    if crate::summon::stealth_genesis::start::<TRACE>(state, *ctx, trace) {
        return;
    }
    if let Some(handler) = crate::generated_effects::genesis_handler::<TRACE, R>(ctx.source_card)
        && handler(state, ctx, registry, trace)
    {
        return;
    }
    if crate::catalog::borrowed_abilities::genesis::<TRACE>(state, ctx, trace) {
        return;
    }
    if crate::catalog::area_effects::genesis::<TRACE, R>(state, ctx, registry, trace) {
        return;
    }
    if crate::catalog::spell_sequences::site_genesis::<TRACE, R>(state, ctx, registry, trace) {
        return;
    }
    if crate::search::has_genesis(ctx.source_card) {
        crate::search::start::<TRACE, R>(
            state, *ctx, crate::search::Filter::CheapArtifact, None, registry, trace,
        );
        return;
    }
    if ctx.source_card.site_exchange().is_some()
        && crate::ecs::site_genesis::start::<TRACE>(state, ctx, trace)
    {
        return;
    }
    if let Some(EntryCommand::PrivateHand { spells }) = ctx.source_card.entry_hand_or_control() && let Some(caster) = ctx.source_unit {
        if TRACE {
            trace.push(TraceHit { card: ctx.source_card, controller: ctx.controller, hook_kind: HookKind::Genesis });
        }
        crate::resolution::draw::private::<TRACE>(state, ctx.controller, caster, spells.into(), trace);
        return;
    }
    if matches!(ctx.source_card.entry_choice(),Some(crate::generated_rule_permissions::EntryChoice::StealRandomSpellUntilDeparture{..})) {
        crate::catalog::pith_imp::genesis::<TRACE>(state, *ctx, trace);
        return;
    }
    if ctx.source_card.def().card_type == CardType::Site
        && (crate::ecs::site_genesis::start::<TRACE>(state, ctx, trace)
            || crate::sites::river_genesis::start::<TRACE>(state, ctx, true, trace)
            || crate::traps::reactivation::start::<TRACE>(state, ctx, registry, trace)
            || site_play::bloom_genesis::<TRACE>(state, ctx, trace)
            || site_play::resolve_site_arrival::<TRACE>(state, ctx, trace)
            || crate::collection::offer_genesis_cast::<TRACE>(state, ctx, trace)
            || crate::cemetery::start::<TRACE>(state, ctx, trace)
            || crate::courts::overflow::<TRACE>(state, ctx, trace)
            || state.sites[usize::from(ctx.sq)].is_some_and(|site| {
                crate::catalog::sites_auras::site_active(state, &site)
                    && (crate::catalog::sites_auras::resolve_site_genesis::<TRACE, R>(
                        state, site, ctx.controller, registry, trace,
                    ) || {
                        let modifiers_applied = crate::catalog::site_modifiers::resolve_site_genesis::<TRACE, R>(
                            state, site, ctx.controller, registry, trace,
                        );
                        let triggers_applied = crate::catalog::site_triggers::resolve_site_genesis::<TRACE, R>(
                            state, site, ctx.controller, registry, trace,
                        );
                        modifiers_applied || triggers_applied
                    })
            }))
    {
        return;
    }
    crate::ecs::program::dispatch_hook::<TRACE>(
        state, ctx, HookKind::Genesis, registry.genesis(ctx.source_card),
        CARD_IR[ctx.source_card.0 as usize].genesis, trace,
    );
}

pub fn check_state_based(state: &mut GameState) {
    let mut trace = Vec::new();
    check_state_based_with::<false, NoopRegistry>(state, &NoopRegistry, &mut trace);
}

pub fn check_state_based_with<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    settle_with_credit::<TRACE, R>(state, registry, trace, None);
}

pub(crate) fn settle_with_credit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
    credit: Option<&crate::catalog::warp::StrikeCredit>,
) {
    #[cfg(feature = "serde")]
    crate::ecs::snapshot::settlement("before_death_scan", state, trace.len());
    crate::resolution::death::settle::<TRACE, R>(state, registry, trace, credit);
    crate::catalog::genesis_zones::reap_angels(state);
    if state.phase != Phase::Over && state.winner.is_none()
        && let Some(winner) = crate::catalog::equipment_rules::artifact_level_winner(state)
    {
        state.phase = Phase::Over;
        state.winner = Some(winner);
    }
    #[cfg(feature = "serde")]
    crate::ecs::snapshot::settlement("after_death_scan", state, trace.len());
    crate::catalog::site_triggers::resume_fleeing::<TRACE, R>(state, registry, trace);
    crate::catalog::forced_travel::enter_queued::<TRACE, R>(state, registry, trace);
}

pub(crate) fn fire_deathrite<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    u: Unit,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> bool {
    if u.silenced || u.is_disabled() {
        return false;
    }
    let ctx = EffectCtx {
        source_card: u.card,
        source_unit: Some(u.id),
        controller: u.controller,
        sq: u.sq,
        region: u.region,
        target_unit: None,
        target_sq: None,
    };
    if let Some(crate::generated_rule_permissions::ArchiveCycle::CaptureOnEntryRestoreOnDeath {banish_source})=u.card.archive_cycle() {
        if TRACE {
            trace.push(TraceHit { card: u.card, controller: u.controller, hook_kind: HookKind::Deathrite });
        }
        crate::archive::restore(state, u.id,banish_source);
        return true;
    }
    if let Some(rule) = registry.native_deathrite(u.card) {
        if TRACE {
            trace.push(TraceHit { card: u.card, controller: u.controller, hook_kind: HookKind::Deathrite });
        }
        crate::hooks::minions::deathrite::run_with::<TRACE, R>(state, &ctx, rule.0, registry, trace);
        true
    } else if let Some(hook) = registry.deathrite(u.card) {
        crate::ecs::program::dispatch_hook::<TRACE>(
            state, &ctx, HookKind::Deathrite, Some(hook), &[], trace,
        );
        true
    } else if crate::random::deathrite::<TRACE>(state, ctx, trace)
        || crate::catalog::minion_triggers::deathrite::<TRACE, R>(state, ctx, registry, trace)
        || crate::catalog::permanent_actions::deathrite::<TRACE>(state, ctx, trace)
        || crate::catalog::minion_drags::deathrite::<TRACE, R>(state, ctx, registry, trace)
    {
        true
    } else if let Some(crate::generated_rule_permissions::Mortality::LifeLossPerNearbySite {amount})=u.card.mortality() {
        crate::resolution::death::loss_per_site::<TRACE>(state, u,amount,trace);
        true
    } else {
        let ops = CARD_IR[u.card.0 as usize].deathrite;
        if ops.is_empty() {
            return false;
        }
        crate::ecs::execute_hook::<TRACE>(state, &ctx, ops, HookKind::Deathrite, trace);
        true
    }
}

#[cfg(test)]
mod deck_out_tests {
    use super::*;
    use crate::cards::card_by_name;

    #[test]
    fn last_card_is_drawn_and_the_next_draw_loses_for_either_pile() {
        let deck = DeckSpec {
            collection: Vec::new(),
            avatar: card_by_name("Ironclad").unwrap(),
            atlas: vec![card_by_name("Steppe").unwrap(); 4],
            spellbook: vec![card_by_name("Saracen Scout").unwrap(); 4],
        };
        for pile in [DeckChoice::Atlas, DeckChoice::Spellbook] {
            let mut state = create_game([deck.clone(), deck.clone()], 1);
            state.phase = Phase::Start;
            state.active_player = 1;
            apply_action_without_hooks(&mut state, 1, Action::DrawChoice { deck: pile }).unwrap();
            assert_eq!(state.phase, Phase::Main);
            assert_eq!(state.winner, None);

            state.phase = Phase::Start;
            apply_action_without_hooks(&mut state, 1, Action::DrawChoice { deck: pile }).unwrap();
            assert_eq!(state.phase, Phase::Over);
            assert_eq!(state.winner, Some(0));
        }
    }

    #[test]
    fn forced_draw_stops_the_effect_when_it_runs_out_of_cards() {
        use crate::effects::{EffectOp, Who};

        let deck = DeckSpec {
            collection: Vec::new(),
            avatar: card_by_name("Ironclad").unwrap(),
            atlas: vec![card_by_name("Steppe").unwrap(); 4],
            spellbook: vec![card_by_name("Saracen Scout").unwrap(); 4],
        };
        let mut state = create_game([deck.clone(), deck], 1);
        state.phase = Phase::Main;
        let ctx = EffectCtx {
            source_card: card_by_name("Saracen Scout").unwrap(),
            source_unit: None,
            controller: 1,
            sq: 0,
            region: Region::Surface,
            target_unit: None,
            target_sq: None,
        };
        state.avatar_of_mut(1).unwrap().life -= 10;
        let before_life = state.avatar_of(1).unwrap().life;
        let before_hand = state.players[1].hand.len();
        crate::ecs::execute_hook::<false>(
            &mut state,
            &ctx,
            &[
                EffectOp::DrawSpellbook { count: 2, who: Who::Controller },
                EffectOp::GainLife { amount: 10, who: Who::Controller },
            ],
            HookKind::Cast,
            &mut Vec::new(),
        );
        assert_eq!(state.players[1].hand.len(), before_hand + 1);
        assert_eq!(state.avatar_of(1).unwrap().life, before_life);
        assert!(state.decked_out);
        assert_eq!(state.winner, Some(0));
    }
}
