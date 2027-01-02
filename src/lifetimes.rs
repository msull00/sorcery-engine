//! What the realm still remembers after a round in which nothing happens.
//!
//! An event can matter on a later turn only through something that the state keeps. So these lists
//! are all that interactions between distant turns can go through. Whatever isn't listed must be
//! gone in time, and a new field that lasts has to be added here on purpose.
use crate::state::GameState;
use serde_json::Value;
use std::collections::BTreeSet;

/// Ends at the start of a player's next turn, or during it.
const A_ROUND: &[&str] = &[
    "auras.animation", "court_disables", "equipment_rules.frost_mage_encased", "identity_control.becomings",
    "identity_control.truces", "immediate_magic.prevention_per_ally", "minion_conditions.ally_died_last_turn",
    "minion_conditions.silencing_snow", "minion_entry.tax_active", "minion_entry.tax_pending", "nearby_protection",
    "pending_control", "players.mana_gained", "players.mana_spent", "prohibited_spells", "site_modifiers.areas",
    "site_modifiers.temporary_deaths_door", "tapped_auras", "turn_controlled", "units.airborne_until_start",
    "units.cast_elements", "units.disable_until_start", "units.faith_grants", "units.killed_for_last_turn",
    "units.shrink_until", "units.skip_untap", "units.spells_cast_this_turn", "witch_curses.active_tax",
    "witch_curses.pending_tax", "witch_curses.power",
];

/// Names the turn on which it was used or happened, and counts only on that turn.
const NAMES_ITS_TURN: &[&str] = &[
    "artifact_used_turn", "borrowed_abilities.blades", "borrowed_abilities.dragonlord_used",
    "borrowed_abilities.lies_used", "cemetery_copy_used_turn", "equipment_rules.avatar_of_fire_turn",
    "forced_travel.blazing", "harbinger_used_turn", "identity_control.dungeons", "identity_control.snail_used",
    "minion_drags.deaths", "minion_drags.throws", "orbs_copied", "site_spellcasters", "sites.cloud_city_flew_turn",
    "sites.combat_turn", "templar_discount_used_turn", "units.door_turn", "units.plate_prevented_turn",
    "units.turtle_prevented_turn",
];

/// No duration ends it: a cost, an event, or its card's departure does.
const LASTS: &[&str] = &[
    // The game, and the cards outside the realm.
    "active_player", "archive", "death_frame_ids", "format", "harbinger_squares", "next_effect_timestamp", "next_id",
    "owner_control", "phase", "players.atlas", "players.avatar_unit_id", "players.banished", "players.cemetery",
    "players.hand", "players.kept_hand", "players.spellbook", "pith_spells", "private_spells", "seed", "skipped_turns",
    "turn",
    // What a player has done in this game.
    "permanent_actions.altars_used", "permanent_actions.summoned",
    // What waits for the next check of the realm, or for the start of a turn.
    "active_units", "kill_credit", "units.death_request", "zone_choices.starts",
    // Which cards are in the realm, where, and as what.
    "animated_artifacts", "artifact_copies", "artifact_entry_turns", "artifacts", "auras.border", "auras.card",
    "auras.controller", "auras.entered_at", "auras.entered_turn", "auras.id", "auras.owner", "auras.sq_mask",
    "copied_tokens", "sites.bower_after", "sites.card", "sites.controller", "sites.copy_card", "sites.entered_at", "sites.entered_turn",
    "sites.face_down", "sites.is_rubble", "sites.owner", "sites.sq", "sites.trap_revealed", "units.burrowed_safely",
    "units.card", "units.carried_by", "units.controller", "units.copied_from", "units.entered_turn", "units.flipped",
    "units.footprint", "units.id", "units.is_avatar", "units.owner", "units.parts", "units.passive_timestamp",
    "units.region", "units.sq", "units.twin_of",
    // Who controls them, and who did before.
    "equipment_rules.love_potion_controls", "identity_control.puppets", "immediate_magic.control_while_stealthed",
    "sites.pre_deed", "sites.pre_deed_neutral", "units.mesmerism", "units.pre_king", "units.pre_piper",
    // Marks, damage to Avatars, and water.
    "realm_flooded_at", "sites.flooded_at", "sites.standing_wave_at", "sites.ward", "units.deaths_door", "units.life",
    "units.max_life", "units.power_mod", "units.stealth", "units.tapped", "units.ward",
    // What silences or disables a minion until something else happens.
    "minion_drags.ice", "minion_flights.cocooned", "minion_turn_choices.bellies", "minion_turn_choices.frozen",
    "special_actions.dreamed", "units.asleep", "units.cage_disabled", "units.cage_prison", "units.constricted_by",
    "units.disabled", "units.held_disabled", "units.location_disabled", "units.ongoing_silence", "units.silenced",
    "units.sleep_id", "zone_choices.bound",
    // What a card has done, chosen or gained since it entered.
    "artifact_counters", "aura_turn_counters", "borrowed_abilities.busts", "borrowed_abilities.eaten",
    "collection_access.flame_stops", "equipment_rules.hemogoblet_contents", "equipment_rules.immortal_throne_levels",
    "genesis_zones.angels", "genesis_zones.settlers_spent", "minion_conditions.blunderbore_banish",
    "minion_conditions.castle_haunt_sites", "minion_conditions.hollow_one_enabled", "minion_drags.companions",
    "minion_drags.lingering", "minion_drags.monuments", "minion_drags.quests", "minion_entry.damion_ghouls",
    "minion_entry.sinterfee", "minion_entry.spent_aims", "minion_triggers.demons", "permanent_actions.escaping",
    "permanent_actions.souls", "permanent_actions.tapped", "site_modifiers.aura_visited", "sites.chosen_affinity",
    "sites.first_entry_spent", "sites.successfully_attacked", "sites.vault_claimed", "units.animist_spirit_power",
    "units.cast_effect", "units.extra_keywords", "units.inherited", "units.killed_minion", "units.lives_spent",
    "units.pilgrim_corners",
];

fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(set) => !set,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.iter().all(empty),
        Value::Object(fields) => fields.values().all(empty),
    }
}

/// The fields and tables that hold something. Cards in the realm are listed by their fields.
fn held(path: &str, value: &Value, out: &mut BTreeSet<String>) {
    match value {
        _ if empty(value) => {}
        Value::Object(fields) if !path.contains('.') || !fields.contains_key("variant") => for (name, field) in fields {
            held(format!("{path}.{name}").trim_start_matches('.'), field, out);
        },
        Value::Array(items) if ["units", "sites", "artifacts", "auras", "players"].contains(&path) =>
            for item in items { held(path, item, out); },
        _ => { out.insert(path.to_owned()); }
    }
}

fn memories(state: &GameState) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    held("", &serde_json::to_value(state).unwrap(), &mut out);
    out
}

#[test]
fn nothing_outlasts_its_time() {
    let (mut once, mut lasting) = (BTreeSet::new(), BTreeSet::new());
    crate::random_games::play(40, |_, game, _, dice| {
        if game.has_pending_response() || dice.roll(4) != 0 {
            return;
        }
        let mut state = GameState::clone(game);
        // A player who skips a turn waits longer for the next one.
        state.skipped_turns = [0; 2];
        for turn in 0..3 {
            state.expire_end_effects();
            crate::engine::pass_turn(&mut state);
            if turn == 0 {
                once.extend(memories(&state));
            }
            let player = state.active_player;
            crate::engine::start_phase(&mut state, player);
        }
        lasting.extend(memories(&state));
    });
    let unlisted = |found: &BTreeSet<String>, lists: &[&[&str]]| -> Vec<String> {
        let listed = |name: &str| lists.iter().copied().flatten().any(|&known| {
            name.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        });
        found.iter().filter(|name| !listed(name)).cloned().collect()
    };
    let after_turn = unlisted(&once, &[LASTS, NAMES_ITS_TURN, A_ROUND]);
    let after_round = unlisted(&lasting, &[LASTS, NAMES_ITS_TURN]);
    assert!(after_turn.is_empty() && after_round.is_empty(), "after a turn: {after_turn:#?}\nafter a round: {after_round:#?}");
}
