//! Privileged replay data. Keep these values separate from player observations.

use crate::actions::expand_actions_with;
use crate::ecs::random_tape::{RandomDraw, RandomTape, TapeError};
use crate::effects::ScriptRegistry;
use crate::engine::{Action, apply_action_with};
use crate::state::{GameState, Phase, PlayerId};
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct Recording {
    random: Vec<RandomDraw>,
    tape: Option<RandomTape>,
    tape_error: Option<TapeError>,
    settlements: Vec<Settlement>,
    clause_routes: Vec<ClauseRoute>,
    normalized: bool,
}

#[derive(serde::Serialize)]
struct ClauseRoute {
    card: crate::cards::CardId,
    card_name: &'static str,
    hook: &'static str,
    ordinal: u8,
    route: &'static str,
    handler: &'static str,
}

pub(crate) fn cast_route(card: crate::cards::CardId, route: &'static str, handler: &'static str) {
    clause_route(card, "Cast", route, handler);
}

pub(crate) fn clause_route(
    card: crate::cards::CardId,
    hook: &'static str,
    route: &'static str,
    handler: &'static str,
) {
    RECORDING.with_borrow_mut(|recording| {
        if let Some(recording) = recording
            && !recording.normalized
        {
            recording.clause_routes.push(ClauseRoute {
                card,
                card_name: card.def().name,
                hook,
                ordinal: 0,
                route,
                handler,
            });
        }
    });
}

#[derive(serde::Serialize)]
struct Settlement {
    boundary: &'static str,
    event_count: String,
    random_count: String,
    snapshot: Value,
}

pub(crate) fn settlement(boundary: &'static str, state: &GameState, event_count: usize) {
    RECORDING.with_borrow_mut(|recording| {
        if let Some(recording) = recording {
            recording.settlements.push(Settlement {
                boundary,
                event_count: event_count.to_string(),
                random_count: recording.random.len().to_string(),
                snapshot: project(state, recording.normalized),
            });
        }
    });
}

pub(crate) fn random(seed_before: u32, seed_after: u32, sample: u32) -> u32 {
    RECORDING.with_borrow_mut(|recording| {
        let Some(recording) = recording else {
            return sample;
        };
        let mut draw = RandomDraw {
            seed_before,
            seed_after,
            sample,
        };
        if let Some(tape) = &recording.tape
            && recording.tape_error.is_none()
        {
            match tape.consume(recording.random.len(), draw) {
                Ok(expected) => draw = expected,
                Err(error) => recording.tape_error = Some(error),
            }
        }
        recording.random.push(draw);
        draw.sample
    })
}

pub fn capture(state: &GameState) -> Value {
    serde_json::to_value(state).expect("game state must serialize")
}

fn project_declared_chains(state: &GameState, snapshot: &mut Value) {
    let Some(draw) = crate::resolution::declared_draw::chains_draw(state) else { return };
    let player = crate::resolution::declared_draw::chains_player(state).expect("declared Chains chooser");
    let choices = crate::resolution::declared_draw::chains_choices(state, player)
        .expect("declared Chains decision")
        .iter()
        .map(|choice| match choice {
            crate::ecs::draw_frames::Choice::Tap(id) => id,
            _ => unreachable!("Chains choice"),
        })
        .collect::<Vec<_>>();
    let mut draw = serde_json::to_value(draw).expect("draw flow serializes");
    draw["choices"] = json!(choices);
    snapshot["draw_flow"] = draw;
}

fn project(state: &GameState, normalized: bool) -> Value {
    if normalized {
        capture_death_parity(state)
    } else {
        capture(state)
    }
}

/// Normalize the death stacks and draw and random frame metadata for parity checks. Wave payloads,
/// continuation bindings and scan flags remain visible. Compare the live
/// prompt owner and ordered choices separately through the facade.
pub fn capture_death_parity(state: &GameState) -> Value {
    let mut snapshot = capture(state);
    let fields = snapshot.as_object_mut().expect("state object");
    fields.remove("death_frame_ids");
    fields.remove("death_driver");
    if let Some(river) = snapshot.get_mut("river_look").and_then(Value::as_object_mut) {
        river.remove("prompt");
    }
    if let Some(reactivation) = snapshot.get_mut("trap_reactivation").and_then(Value::as_object_mut) {
        reactivation.remove("choice");
    }
    if let Some(terraform) = snapshot.get_mut("terraform").and_then(Value::as_object_mut) {
        terraform.remove("copy_choice");
    }
    if let Some(choice) = snapshot.get_mut("rack").and_then(|rack| rack.get_mut("choice")).and_then(Value::as_object_mut) {
        choice.remove("frame");
    }
    if let Some(wish) = snapshot.get_mut("chaoswish").and_then(Value::as_object_mut) {
        wish.remove("prompt");
    }
    if let Some(archimago) = snapshot.get_mut("archimago").and_then(Value::as_object_mut) {
        archimago.remove("prompt");
    }
    if let Some(after) = snapshot.get_mut("damage_redirect").and_then(|redirect| redirect.get_mut("after")) {
        if let Some(frame) = after.get_mut("Program").and_then(Value::as_object_mut) {
            frame.remove("id");
        }
        if let Some(battle) = after.get_mut("Combat").and_then(|combat| combat.get_mut("battle")).and_then(Value::as_object_mut) {
            battle.remove("combat_frame");
        }
    }
    if let Some(damage) = snapshot.get_mut("program_damage").and_then(Value::as_object_mut) {
        damage.remove("decision");
        if let Some(frame) = damage.get_mut("frame").and_then(Value::as_object_mut) {
            frame.remove("id");
        }
    }
    if let Some(flow) = snapshot["death_flow"].as_object_mut() {
        if let Some(frames) = flow.remove("frames") {
            let stack = frames["driver"]["stack"]
                .as_array()
                .expect("serialized death frame stack");
            let waves: Vec<_> = stack
                .iter()
                .filter(|frame| frame["payload"]["variant"] == "Wave")
                .map(|frame| frame["payload"]["fields"].clone())
                .collect();
            flow.insert("waves".into(), Value::Array(waves));
        }
        // A tail return has no writes, events or choices after settlement.
        // Keep a program with any remaining work visible to comparison.
        if let Some(crate::resolution::death::Continuation::Program(frame)) =
            state.death_flow.as_ref().and_then(|flow| flow.logical_continuation())
            && frame.is_returning()
        {
            flow.insert("continuation".into(), Value::Null);
        }
        if let Some(continuation) = flow.get_mut("continuation")
            && continuation["variant"] == "Program"
            && let Some(frame) = continuation.get_mut("fields").and_then(Value::as_object_mut)
        {
            frame.remove("id");
        }
        if let Some(continuation) = flow.get_mut("continuation")
            && continuation["variant"] == "SiteGenesis"
            && let Some(genesis) = continuation["fields"].as_object_mut()
        {
            genesis.remove("driver");
            genesis.remove("root");
        }
    }
    for path in [
        "/site_genesis",
        "/damage_redirect/after/Scripted/after/SiteGenesis",
        "/scripted_damage/after/SiteGenesis",
    ] {
        if let Some(genesis) = snapshot.pointer_mut(path).and_then(Value::as_object_mut) {
            genesis.remove("driver");
            genesis.remove("root");
        }
    }
    if let Some(projectile) = state.death_flow.as_ref().and_then(|flow| flow.projectile()) {
        snapshot["projectile"] = serde_json::to_value(projectile).expect("projectile flow serializes");
    }
    if let Some(deaths) = &state.death_flow
        && let Some(draw) = deaths.draw()
        && let Some(player) = deaths.draw_player()
    {
        let mut draw = serde_json::to_value(draw).expect("draw flow serializes");
        draw["choices"] = json!(deaths.draw_choices(player).expect("draw decision").collect::<Vec<_>>());
        snapshot["draw_flow"] = draw;
    }
    if let Some(prompt @ crate::random::Pending::Death(..)) = crate::random::pending(state) {
        let chooser = prompt.chooser();
        let mut choices = Vec::new();
        prompt.actions(chooser, &mut choices);
        snapshot["random_prompt"] = json!({
            "chooser": chooser,
            "continuation": prompt.continuation(),
            "choices": choices,
        });
    }
    project_declared_chains(state, &mut snapshot);
    if let Some(outer) = snapshot.get_mut("death_flow")
        .and_then(|flow| flow.get_mut("outer_turn"))
        .and_then(Value::as_object_mut)
    {
        for turn in outer.values_mut().filter_map(Value::as_object_mut) {
            turn.remove("frames");
        }
    }
    for field in ["start_triggers", "end_triggers"] {
        if let Some(turn) = snapshot[field].as_object_mut() {
            turn.remove("frames");
        }
    }
    if let Some(progress) = snapshot
        .get_mut("cast_reactions")
        .and_then(|reaction| reaction.get_mut("progress"))
        .and_then(serde_json::Value::as_object_mut)
    {
        progress.remove("frames");
    }
    if let Some(parents) = snapshot.get_mut("cast_reaction_parents").and_then(Value::as_array_mut) {
        for parent in parents {
            if let Some(progress) = parent.get_mut("progress").and_then(Value::as_object_mut) {
                progress.remove("frames");
            }
        }
    }
    if let Some(flow) = snapshot["death_flow"].as_object_mut()
        && let Some(continuation) = flow.get_mut("continuation")
        && matches!(
            continuation["variant"].as_str(),
            Some("StartTriggers" | "EndTriggers")
        )
        && let Some(turn) = continuation["fields"].as_object_mut()
    {
        turn.remove("frames");
    }
    if let Some(draw) = snapshot["declared_draw"].as_object_mut() {
        draw.remove("frames");
    }
    if let Some(payload) = snapshot.pointer("/summon_site_order/driver/stack/0/payload").cloned() {
        snapshot["summon_site_order"] = payload;
    }
    fn prompt_choices<P>(prompt: &crate::ecs::prompt::PromptFrame<P, Action>) -> Value {
        let chooser = prompt.chooser();
        json!({ "chooser": chooser, "choices": prompt.choices(chooser) })
    }
    if let Some(prompt) = state.wall_crossing_order.as_ref().and_then(|order| order.prompt()) {
        snapshot["wall_crossing_order"]["prompt"] = prompt_choices(prompt);
    }
    if let Some(attack) = &state.site_attack {
        snapshot["site_attack"]["prompt"] = prompt_choices(attack.prompt());
    }
    if let Some(overflow) = snapshot["overflow_choice"].as_object_mut() {
        overflow.remove("frame");
    }
    if let Some(continuation) = snapshot["death_flow"]["continuation"].as_object_mut()
        && continuation.get("variant").and_then(Value::as_str) == Some("DeclaredDraw")
        && let Some(draw) = continuation.get_mut("fields").and_then(Value::as_object_mut)
    {
        draw.remove("frames");
    }
    for field in [
        "random_prompt",
        "pact",
        "vault_order",
        "draw_flow",
        "cemetery_prompt",
        "recipient",
        "enduring_faith",
        "replication",
        "displace",
        "earthquake",
        "swap_facing",
        "form_choice",
        "entry_order",
        "warp_choice",
        "collection_prompt",
        "summon_sites",
        "blink",
        "projectile",
    ] {
        if let Some(prompt) = snapshot[field].as_object_mut() {
            prompt.remove("frame");
        }
    }
    if let Some(search) = snapshot["pending_search"].as_object() {
        snapshot["pending_search"] = search["player"].clone();
    }
    if let Some(choice) = snapshot.get_mut("second_wind")
        .and_then(|wind| wind.get_mut("choice")).and_then(Value::as_object_mut)
    {
        choice.remove("frame");
    }
    normalize_combat_frames(&mut snapshot);
    snapshot
}

fn normalize_combat_frames(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("combat_frame");
            fields.values_mut().for_each(normalize_combat_frames);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_combat_frames),
        _ => {}
    }
}

pub fn attempt(
    state: &mut GameState,
    step: usize,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
) -> Value {
    attempt_recording::<true>(state, step, player, action, registry, Recording::default())
        .expect("recording without a tape cannot fail tape validation")
}

/// Record an independent attempt using the shared logical state projection at
/// the response boundary and at every recorded settlement.
pub fn attempt_for_parity(
    state: &mut GameState,
    step: usize,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
) -> Value {
    let options = Recording {
        normalized: true,
        ..Recording::default()
    };
    attempt_recording::<true>(state, step, player, action, registry, options)
        .expect("recording without a tape cannot fail tape validation")
}

/// Execute against a private branch. The caller's state is updated only
/// after every expected random draw has been consumed and checked.
pub fn attempt_with_tape(
    state: &mut GameState,
    step: usize,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
    tape: RandomTape,
) -> Result<Value, TapeError> {
    replay_with_trace::<true>(state, step, player, action, registry, tape)
}

/// Keep settlement recording enabled while checking that hook diagnostics
/// have no effect on either player's observations or the game state.
pub fn replay_with_trace<const TRACE: bool>(
    state: &mut GameState,
    step: usize,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
    tape: RandomTape,
) -> Result<Value, TapeError> {
    let mut branch = state.clone();
    let options = Recording {
        tape: Some(tape),
        ..Recording::default()
    };
    let record = attempt_recording::<TRACE>(&mut branch, step, player, action, registry, options)?;
    *state = branch;
    Ok(record)
}

fn attempt_recording<const TRACE: bool>(
    state: &mut GameState,
    step: usize,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
    options: Recording,
) -> Result<Value, TapeError> {
    let offers = |state: &GameState| [0, 1].map(|p| expand_actions_with(state, p, registry));
    let before = offers(state);
    let mut trace = Vec::new();
    RECORDING.with_borrow_mut(|recording| {
        assert!(recording.is_none(), "nested replay recording");
        *recording = Some(options);
    });
    // Clear the thread-local recorder when an action unwinds.
    struct CaptureGuard;
    impl Drop for CaptureGuard {
        fn drop(&mut self) {
            RECORDING.with_borrow_mut(|recording| *recording = None);
        }
    }
    let guard = CaptureGuard;
    let result = apply_action_with::<TRACE, _>(state, player, action, registry, &mut trace);
    let recording = RECORDING
        .with_borrow_mut(Option::take)
        .expect("active recorder");
    drop(guard);
    if let Some(error) = recording.tape_error {
        return Err(error);
    }
    if let Some(tape) = &recording.tape {
        tape.finish(recording.random.len())?;
    }
    let boundary = if state.phase == Phase::Over {
        "terminal"
    } else if state.has_pending_response() {
        "waiting"
    } else {
        "action"
    };
    let result = match result {
        Ok(()) => json!({"variant": "Advanced"}),
        Err(error) => json!({"variant": "Refused", "fields": {"reason": error}}),
    };
    let events: Vec<_> = trace
        .iter()
        .enumerate()
        .map(|(sequence, hit)| {
            json!({
                "sequence": sequence.to_string(),
                "kind": hit.hook_kind,
                "source": {"card": hit.card, "controller": hit.controller},
                "visibility": "privileged",
            })
        })
        .collect();

    let after = offers(state);
    let observations = [0, 1].map(|viewer| {
        crate::ecs::observation::from_offers(
            state,
            viewer.try_into().expect("valid viewer"),
            &after[usize::from(viewer)],
        )
    });
    let mut attempt = json!({
        "step": step.to_string(),
        "boundary": boundary,
        "player": player,
        "input": action,
        "offers_before": before,
        "offers": after,
        "result": result,
        "events": events,
        "random": recording.random,
        "settlements": recording.settlements,
        "snapshot": project(state, recording.normalized),
        "observations": observations,
    });
    if !recording.clause_routes.is_empty() {
        attempt["clause_routes"] = json!(recording.clause_routes);
    }
    if recording.normalized {
        attempt["action_player"] = json!(state.action_player());
    }
    Ok(attempt)
}

#[derive(Debug, PartialEq)]
pub struct Difference<'a> {
    pub path: String,
    pub expected: Option<&'a Value>,
    pub actual: Option<&'a Value>,
}

/// First structural difference, addressed by JSON Pointer.
pub fn first_difference<'a>(expected: &'a Value, actual: &'a Value) -> Option<Difference<'a>> {
    fn child<'a>(expected: Option<&'a Value>, actual: Option<&'a Value>, path: String) -> Option<Difference<'a>> {
        match (expected, actual) {
            (Some(left), Some(right)) => walk(left, right, &path),
            _ => Some(Difference { path, expected, actual }),
        }
    }

    fn walk<'a>(expected: &'a Value, actual: &'a Value, path: &str) -> Option<Difference<'a>> {
        match (expected, actual) {
            (Value::Object(left), Value::Object(right)) => {
                for key in left
                    .keys()
                    .chain(right.keys().filter(|key| !left.contains_key(*key)))
                {
                    let path = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                    if let Some(diff) = child(left.get(key), right.get(key), path) {
                        return Some(diff);
                    }
                }
                None
            }
            (Value::Array(left), Value::Array(right)) => {
                for index in 0..left.len().max(right.len()) {
                    let path = format!("{path}/{index}");
                    if let Some(diff) = child(left.get(index), right.get(index), path) {
                        return Some(diff);
                    }
                }
                None
            }
            _ if expected == actual => None,
            _ => Some(Difference {
                path: path.to_owned(),
                expected: Some(expected),
                actual: Some(actual),
            }),
        }
    }
    walk(expected, actual, "")
}

pub(crate) mod decimal_u64 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let text = String::deserialize(deserializer)?;
        let value: u64 = text.parse().map_err(serde::de::Error::custom)?;
        if value.to_string() != text {
            return Err(serde::de::Error::custom("expected a canonical decimal u64"));
        }
        Ok(value)
    }
}

/// A number while JavaScript holds it exactly, then the same decimal string.
/// Reads both forms at any size.
pub(crate) mod json_u64 {
    use serde::{Deserialize, Deserializer, Serializer};

    const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

    pub fn serialize<S: Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        if *value > MAX_SAFE_INTEGER {
            return super::decimal_u64::serialize(value, serializer);
        }
        serializer.serialize_u64(*value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Number(u64),
            Decimal(#[serde(with = "super::decimal_u64")] u64),
        }
        Wire::deserialize(deserializer).map(|(Wire::Number(value) | Wire::Decimal(value))| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{CardId, card_by_name};
    use crate::effects::{EffectCtx, HookFn, summon_token_at};
    use crate::engine::{CastSource, CastTarget, DeckSpec, MovementTarget};
    use crate::grid::{CardinalDirection, Region};
    use crate::state::{Artifact, Site};

    fn card(name: &str) -> CardId {
        card_by_name(name).unwrap()
    }

    fn realm() -> GameState {
        use crate::engine::create_game_in_format;
        use crate::state::GameFormat;
        let deck = || DeckSpec {
            avatar: card("Avatar of Earth"),
            atlas: vec![],
            spellbook: vec![],
            collection: vec![],
        };
        let mut state = create_game_in_format(
            [deck(), deck()],
            1,
            0,
            GameFormat::Constructed,
        );
        state.phase = Phase::Main;
        state.turn = 3;
        for (sq, slot) in state.sites.iter_mut().enumerate() {
            *slot = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state
    }

    #[test]
    fn bitsets_round_trip_above_javascript_integer_precision() {
        let action = Action::Defend { units: u64::MAX };
        let value = serde_json::to_value(action).unwrap();
        assert_eq!(value["fields"]["units"], "18446744073709551615");
        assert_eq!(serde_json::from_value::<Action>(value).unwrap(), action);
    }

    #[test]
    fn rejects_noncanonical_movement_steps_before_expanding_a_path() {
        use crate::grid::Loc;
        use crate::movement::MovePath;

        let steps = [Loc { sq: 19, region: Region::Void }; 9];
        let path = MovePath::from_steps(&steps).unwrap();
        let value = serde_json::to_value(path).unwrap();
        let decoded = serde_json::from_value::<MovePath>(value).unwrap();
        assert_eq!(decoded.steps().collect::<Vec<_>>(), steps);
        for malformed in [81u64, 1 << 7, 1 << 63] {
            assert!(serde_json::from_value::<MovePath>(json!(malformed.to_string())).is_err());
        }
    }

    #[test]
    fn identifies_a_changed_attachment_in_live_state() {
        let mut state = realm();
        let carrier =
            summon_token_at(&mut state, "Beast of Burden", 0, 3, Region::Surface).unwrap();
        let riders = ["Field Laborers", "Bosk Troll"]
            .map(|name| summon_token_at(&mut state, name, 0, 3, Region::Surface).unwrap());
        for rider in riders {
            let index = state.unit_index(rider).unwrap();
            state.units[index].carried_by = Some(carrier);
        }
        let artifact = state.alloc_id();
        state.artifacts.push(Artifact {
            id: artifact,
            card: card("Bull Whip"),
            owner: 0,
            controller: 0,
            sq: 3,
            region: Region::Surface,
            carried_by: Some(carrier),
            tapped: false,
            facing: 0,
        });
        let expected = capture(&state);
        let carrier_index = state.unit_index(carrier).unwrap();
        state.relocate_unit(carrier_index, 3, Region::Surface, true);
        assert_eq!(capture(&state), expected);
        state.artifacts[0].carried_by = None;
        assert_eq!(
            first_difference(&expected, &capture(&state)).unwrap().path,
            "/artifacts/0/carried_by"
        );

        state.artifacts[0].carried_by = Some(carrier);
        state.relocate_unit(carrier_index, 3, Region::Underground, false);
        assert_eq!(state.artifacts[0].region, Region::Underground);
        assert_eq!(state.artifacts[0].carried_by, Some(carrier));
        for rider in riders {
            let row = &state.units[state.unit_index(rider).unwrap()];
            assert_eq!((row.region, row.carried_by), (Region::Underground, Some(carrier)));
        }
    }

    struct TapedDeathrites;

    fn bolt(state: &mut GameState, ctx: &EffectCtx) {
        crate::random::lightning_bolt::<false, _>(
            state,
            EffectCtx {
                source_card: card("Lightning Bolt"),
                target_sq: Some(4),
                ..*ctx
            },
            crate::damage::scripted::Return::Settlement,
            &crate::effects::NoopRegistry,
            &mut Vec::new(),
        );
    }

    impl ScriptRegistry for TapedDeathrites {
        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            match card.def().name {
                "Field Laborers" => Some(bolt),
                "Bosk Troll" => Some(deathrite),
                _ => None,
            }
        }
    }

    #[test]
    fn a_taped_random_child_resumes_each_branch_after_deathrite_ordering() {
        use crate::ecs::random_tape::TapeMode;
        use crate::effects::deal_damage_to_unit_id;
        use crate::engine::check_state_based_with;

        let mut parent = realm();
        let avatar = *parent.avatar_of(0).unwrap();
        let charm = parent.alloc_id();
        parent.artifacts.push(Artifact {
            id: charm,
            card: card("Lucky Charm"),
            owner: 0,
            controller: 0,
            sq: avatar.sq,
            region: avatar.region,
            carried_by: Some(avatar.id),
            tapped: false,
            facing: 0,
        });
        let dying = ["Field Laborers", "Bosk Troll"]
            .map(|name| summon_token_at(&mut parent, name, 0, 3, Region::Surface).unwrap());
        let targets: [_; 2] = std::array::from_fn(|_| {
            summon_token_at(&mut parent, "Skeleton", 1, 4, Region::Surface).unwrap()
        });
        for id in dying {
            deal_damage_to_unit_id(&mut parent, id, 30);
        }
        check_state_based_with::<true, _>(&mut parent, &TapedDeathrites, &mut Vec::new());
        let order = Action::OrderDeathrite { unit_id: dying[0] };
        assert!(expand_actions_with(&parent, 0, &TapedDeathrites).contains(&order));
        let before = capture(&parent);
        let mut seeded = parent.clone();
        let natural = attempt(&mut seeded, 1, 0, order, &TapedDeathrites);
        let recorded: Vec<RandomDraw> =
            serde_json::from_value(natural["random"].clone()).unwrap();
        assert_eq!(recorded.len(), 2);

        let mut replay = parent.clone();
        assert_eq!(
            attempt_with_tape(
                &mut replay,
                1,
                0,
                order,
                &TapedDeathrites,
                RandomTape::new(TapeMode::Verify, recorded.clone())
            )
            .unwrap(),
            natural,
        );
        let mut corrupt = recorded.clone();
        corrupt[0].sample ^= 1;
        let mut wrong_seed = recorded.clone();
        wrong_seed[1].seed_before ^= 1;
        for (bad, expected) in [
            (corrupt, "/random/0/sample"),
            (wrong_seed, "/random/1/seed_before"),
            (recorded[..1].to_vec(), "/random/1"),
            ([recorded.as_slice(), &recorded[..1]].concat(), "/random/2"),
        ] {
            let mut branch = parent.clone();
            let error = attempt_with_tape(
                &mut branch,
                1,
                0,
                order,
                &TapedDeathrites,
                RandomTape::new(TapeMode::Verify, bad),
            )
            .unwrap_err();
            assert!(error.to_string().contains(expected), "{error}");
            assert_eq!(capture(&branch), before);
        }

        let mut forced = recorded;
        forced[0].sample = 0;
        forced[1].sample = u32::MAX;
        let mut pending = parent.clone();
        let opening = attempt_with_tape(
            &mut pending,
            1,
            0,
            order,
            &TapedDeathrites,
            RandomTape::new(TapeMode::Supply, forced.clone()),
        )
        .unwrap();
        assert_eq!(opening["boundary"], "waiting");
        let choices = targets.map(|outcome| Action::ChooseRandomOutcome { outcome });
        assert_eq!(expand_actions_with(&pending, 0, &TapedDeathrites), choices);
        let waiting = capture(&pending);
        assert!(waiting["random_prompt"].is_null());
        let driver = &waiting["death_flow"]["frames"]["driver"];
        let [.., wave, random] = driver["stack"].as_array().unwrap().as_slice() else {
            panic!("expected a blocked wave and its random child");
        };
        assert_eq!(wave["slot"]["fields"], random["id"]);
        assert_eq!(random["parent"], wave["id"]);
        assert_eq!(random["id"], driver["decision"]["owner"]);
        assert_eq!(driver["decision"]["player"], 0);
        assert_eq!(driver["decision"]["choices"], serde_json::json!(choices));
        assert_eq!(random["payload"]["variant"], "Random");
        assert_eq!(random["payload"]["fields"]["variant"], "DamageUnit");
        assert_eq!(random["payload"]["fields"]["fields"]["amount"], 3);
        let refusal = attempt(&mut pending, 2, 1, choices[0], &TapedDeathrites);
        assert_eq!(refusal["result"]["variant"], "Refused");
        assert_eq!(refusal["random"], serde_json::json!([]));
        assert_eq!(capture(&pending), waiting);
        for picked in 0..2 {
            let mut branch = pending.clone();
            let response = attempt_with_tape(
                &mut branch,
                2,
                0,
                choices[picked],
                &TapedDeathrites,
                RandomTape::new(TapeMode::Supply, vec![]),
            )
            .unwrap();
            assert_eq!(response["result"]["variant"], "Advanced");
            assert!(!branch.has_pending_response());
            assert_eq!(branch.seed, forced[1].seed_after);
            assert!(branch.unit_index(targets[picked]).is_none());
            assert!(branch.unit_index(targets[1 - picked]).is_some());
            assert!(dying.into_iter().all(|id| branch.unit_index(id).is_none()));
            assert_eq!(capture(&pending), waiting);
        }
        assert_eq!(capture(&parent), before);
    }

    #[test]
    fn common_sense_frames_preserve_ordered_choices_and_the_shuffle_tape() {
        use crate::ecs::random_tape::TapeMode;
        use crate::effects::NoopRegistry;

        let mut state = realm();
        let spell = card("Common Sense");
        let ordinary = card("Bone Spear");
        let other = card("Bosk Troll");
        state.players[0].hand.push(spell);
        state.players[0]
            .spellbook
            .extend([ordinary, card("Yog-Sothoth"), other, ordinary]);
        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: state.players[0].avatar_unit_id,
            target_sq: None,
            target_unit: None,
        };
        let opened = attempt(&mut state, 1, 0, cast, &NoopRegistry);
        assert_eq!(opened["boundary"], "waiting");
        assert_eq!(opened["random"], serde_json::json!([]));
        let offers = [
            Action::ChooseCard {
                card: Some(ordinary),
            },
            Action::ChooseCard { card: Some(other) },
            Action::ChooseCard { card: None },
        ];
        assert_eq!(expand_actions_with(&state, 0, &NoopRegistry), offers);
        assert!(expand_actions_with(&state, 1, &NoopRegistry).is_empty());
        let waiting = capture(&state);
        let search = &waiting["pending_search"]["program_search"];
        assert_eq!(search["frame"]["id"], search["decision"]["owner"]);
        assert_eq!(search["frame"]["pc"], 1);
        assert_eq!(opened["clause_routes"][0]["handler"], "OrdinarySearch");
        assert_eq!(
            search["decision"]["choices"],
            serde_json::json!([ordinary, other, null])
        );
        let refused_wrong_player = attempt(&mut state, 2, 1, offers[0], &NoopRegistry);
        assert_eq!(refused_wrong_player["result"]["variant"], "Refused");
        assert_eq!(refused_wrong_player["random"], serde_json::json!([]));
        assert_eq!(capture(&state), waiting);
        let refusal = attempt(
            &mut state,
            2,
            0,
            Action::ChooseCard {
                card: Some(CardId(u16::MAX)),
            },
            &NoopRegistry,
        );
        assert_eq!(refusal["result"]["variant"], "Refused");
        assert_eq!(refusal["random"], serde_json::json!([]));
        assert_eq!(capture(&state), waiting);
        for (action, draws) in [(offers[0], 3), (offers[2], 4)] {
            let mut branch = state.clone();
            let completed = attempt(&mut branch, 2, 0, action, &NoopRegistry);
            assert_eq!(completed["result"]["variant"], "Advanced");
            assert!(!branch.has_pending_response());
            let selected = action == offers[0];
            assert_eq!(branch.players[0].hand.contains(&ordinary), selected);
            assert_eq!(branch.players[0].spellbook.iter().filter(|&&card| card == ordinary).count(),
                       if selected { 1 } else { 2 });
            let tape: Vec<RandomDraw> =
                serde_json::from_value(completed["random"].clone()).unwrap();
            assert_eq!(tape.len(), draws);
            let mut replay = state.clone();
            assert_eq!(
                attempt_with_tape(
                    &mut replay,
                    2,
                    0,
                    action,
                    &NoopRegistry,
                    RandomTape::new(TapeMode::Verify, tape)
                )
                .unwrap(),
                completed,
            );
            let after = capture(&replay);
            let repeated = attempt(&mut replay, 3, 0, action, &NoopRegistry);
            assert_eq!(repeated["result"]["variant"], "Refused");
            assert_eq!(repeated["random"], serde_json::json!([]));
            assert_eq!(capture(&replay), after);
        }
        assert_eq!(capture(&state), waiting);
    }

    #[test]
    fn search_program_yields_to_deathrites_after_committing_the_shuffle() {

        let mut state = realm();
        let spell = card("Common Sense");
        let selected = card("Bone Spear");
        state.players[0].hand.push(spell);
        state.players[0].spellbook.extend([selected, selected, card("Bosk Troll")]);
        let deaths = [7, 8].map(|sq| {
            let id = summon_token_at(&mut state, "Root Spider", 1, sq, Region::Underground).unwrap();
            let index = state.unit_index(id).unwrap();
            state.units[index].damage = state.unit_defence(&state.units[index]);
            id
        });
        let cast = Action::CastMagic {
            hand_idx: 0, caster_id: state.players[0].avatar_unit_id,
            target_sq: None, target_unit: None,
        };
        let opened = attempt(&mut state, 0, 0, cast, &FloodDeaths);
        let frame_id = &opened["snapshot"]["pending_search"]["program_search"]["frame"]["id"];
        assert!(frame_id.is_string());
        let find = Action::ChooseCard { card: Some(selected) };
        let resolved = attempt(&mut state, 1, 0, find, &FloodDeaths);
        assert_eq!(resolved["random"].as_array().unwrap().len(), 2);
        let continuation = &resolved["snapshot"]["death_flow"]["continuation"];
        assert_eq!(continuation["variant"], "Program");
        assert_eq!(continuation["fields"]["id"], *frame_id);
        assert_eq!(continuation["fields"]["pc"], 2);
        assert!(state.pending_search.is_none());
        assert_eq!(state.players[0].hand, [selected]);
        assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
        let waiting = capture(&state);
        let stale = attempt(&mut state, 2, 0, find, &FloodDeaths);
        assert_eq!(stale["result"]["variant"], "Refused");
        assert_eq!(stale["random"], json!([]));
        assert_eq!(capture(&state), waiting);
        let choice = Action::OrderDeathrite { unit_id: deaths[1] };
        let completed = attempt(&mut state, 3, 1, choice, &FloodDeaths);
        assert_eq!(completed["result"]["variant"], "Advanced");
        assert_eq!(completed["random"], json!([]));
        assert_eq!(state.players[0].hand, [selected]);
        assert!(!state.has_pending_response());
    }

    struct FloodDeaths;
    fn deathrite(_: &mut GameState, _: &EffectCtx) {}

    impl ScriptRegistry for FloodDeaths {
        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Root Spider").then_some(deathrite)
        }
    }

    #[test]
    fn records_a_live_continuation_and_preserves_independent_waiting_clones() {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Pond"), 0, 0));
        state.players[0].hand.push(card("Wave of Eviction"));
        let avatar = state.players[1].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = 0;
        let ids: [u16; 2] = std::array::from_fn(|_| {
            summon_token_at(&mut state, "Root Spider", 0, 1, Region::Underground).unwrap()
        });
        let caster_id = state.players[0].avatar_unit_id;
        let root = Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Movement(MovementTarget::Line { origin: 0, direction: CardinalDirection::East }),
        };
        let opened = attempt(&mut state, 1, 0, root, &FloodDeaths);
        assert_eq!(opened["boundary"], "waiting");
        let windows = opened["settlements"].as_array().unwrap();
        assert_eq!(windows[0]["boundary"], "before_death_scan");
        let suspended = windows.last().unwrap();
        assert_eq!(suspended["boundary"], "after_death_scan");
        assert_eq!(suspended["snapshot"]["settling_deaths"], true);
        assert!(suspended["snapshot"]["death_flow"].is_object());
        let before = capture(&state);
        let mut modified = before.clone();
        let stage = &mut modified["death_flow"]["continuation"]["fields"]["wave"]["next"];
        assert!(
            stage.is_number(),
            "expected a recorded movement return stage"
        );
        *stage = json!(4);
        assert_eq!(
            first_difference(&before, &modified).unwrap().path,
            "/death_flow/continuation/fields/wave/next"
        );

        let mut left = state.clone();
        let mut right = state.clone();
        let mut occupied = realm();
        occupied.clone_from(&state);
        assert_eq!(capture(&occupied), before);
        let driver = &before["death_flow"]["frames"]["driver"];
        let stack = driver["stack"].as_array().unwrap();
        assert_eq!(stack.len(), 3);
        assert_eq!(stack[0]["payload"]["variant"], "Movement");
        assert_eq!(stack[0]["payload"]["fields"]["variant"], "Wave");
        assert_eq!(stack[1]["payload"]["variant"], "Settlement");
        assert_eq!(driver["decision"]["owner"], stack[2]["id"]);
        attempt(
            &mut occupied,
            2,
            0,
            Action::OrderDeathrite { unit_id: ids[0] },
            &FloodDeaths,
        );
        occupied.clone_from(&state);
        assert_eq!(capture(&occupied), before);

        let refused = attempt(
            &mut left,
            2,
            1,
            Action::OrderDeathrite { unit_id: ids[0] },
            &FloodDeaths,
        );
        assert_eq!(refused["result"]["variant"], "Refused");
        assert_eq!(refused["snapshot"], before);
        for (branch, id) in [(&mut left, ids[0]), (&mut right, ids[1])] {
            let step = attempt(
                branch,
                3,
                0,
                Action::OrderDeathrite { unit_id: id },
                &FloodDeaths,
            );
            assert_eq!(step["result"]["variant"], "Advanced");
            assert_eq!(branch.avatar_of(1).unwrap().sq, 4);
            assert!(!branch.has_pending_response());
        }
        assert_eq!(capture(&state), before);
    }
}
