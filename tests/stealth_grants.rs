use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        spellbook: vec![card("Zap!"); 8],
        atlas: vec![card("Valley"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = match sq {
            0..=2 => "Spire",
            15 | 16 => "Sinister Pond",
            _ => "Valley",
        };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn summon(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, player, sq, region).unwrap()
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, action: Action) -> Vec<TraceHit> {
    let player = state.action_player();
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, player, action, registry, &mut trace).unwrap();
    trace
}

fn equip(state: &mut GameState, card: CardId, sq: u8, carried_by: Option<u16>) {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card,
        owner: 0,
        controller: 0,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    });
}

fn vanishment(state: &mut GameState) -> Action {
    state.players[0].hand = vec![card("Vanishment")];
    Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    }
}

fn cast_minion(state: &mut GameState, registry: &StaticScriptRegistry, name: &str, sq: u8) -> u16 {
    let card = card(name);
    state.players[0].hand = vec![card];
    act(
        state,
        registry,
        Action::CastMinion {
            hand_idx: 0,
            sq,
            region: Region::Surface,
        },
    );
    state
        .units
        .iter()
        .find(|unit| unit.card == card)
        .unwrap()
        .id
}

#[test]
fn fox_and_survivors_resolve_stealth_on_their_own_turn_and_check_current_enemy_region() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let fox = cast_minion(&mut state, &registry, "Sly Fox", 7);
    let survivors = cast_minion(&mut state, &registry, "Survivors of Serava", 6);
    summon(&mut state, "Cave Trolls", 1, 6, Region::Underground);
    let mut danger = state.clone();
    let enemy = summon(&mut danger, "Bosk Troll", 1, 12, Region::Surface);
    let enemy_slot = danger.unit_index(enemy).unwrap();
    danger.units[enemy_slot].stealth = true;

    for (mut branch, survivors_visible) in [(state, false), (danger, true)] {
        act(&mut branch, &registry, Action::EndTurn);
        assert!(!unit(&branch, fox).stealth && !unit(&branch, survivors).stealth);
        let trace = act(
            &mut branch,
            &registry,
            Action::OrderEndTrigger {
                source_id: survivors,
            },
        );
        assert_eq!(
            trace
                .iter()
                .filter(|hit| hit.hook_kind == HookKind::EndOfTurn)
                .map(|hit| hit.card)
                .collect::<Vec<_>>(),
            [card("Survivors of Serava"), card("Sly Fox")],
        );
        assert!(unit(&branch, fox).stealth);
        assert_eq!(unit(&branch, survivors).stealth, !survivors_visible);
    }
}

#[test]
fn vanishment_grants_marks_before_chains_and_preserves_the_paid_spell_through_the_draw() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let first = summon(&mut state, "Bosk Troll", 0, 3, Region::Surface);
    let second = summon(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    let below = summon(&mut state, "Root Spider", 0, 6, Region::Underground);
    let enemy = summon(&mut state, "Bosk Troll", 1, 3, Region::Surface);
    equip(&mut state, card("Chains of Prometheus"), 7, None);
    let cast = vanishment(&mut state);
    let wrong = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(3),
        target_unit: Some(first),
    };
    assert!(
        apply_action_with::<false, _>(&mut state, 0, wrong, &registry, &mut vec![]).is_err()
    );
    let mut terminal = state.clone();
    terminal.players[0].spellbook.clear();

    act(&mut state, &registry, cast);
    let offers = [first, second].map(|unit_id| Action::ChooseUnit { unit_id });
    assert_eq!(expand_actions_with(&state, 0, &registry), offers);
    let observed = observe_for_policy(&state, 1u8.try_into().unwrap(), &registry);
    assert!([first, second, below].into_iter().all(|id| {
        observed
            .units
            .iter()
            .any(|unit| unit.id == id && unit.stealth)
    }));
    assert!(!unit(&state, enemy).stealth);
    assert!(!state.avatar_of(0).unwrap().stealth);
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, &registry, offers[1]);
    assert!(unit(&state, second).tapped && unit(&state, second).stealth);
    assert_eq!(state.players[0].hand.as_slice(), &[card("Zap!")]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Vanishment")]);

    act(&mut terminal, &registry, cast);
    assert!(terminal.decked_out && terminal.phase == Phase::Over);
    assert_eq!(
        terminal.players[0].cemetery.as_slice(),
        &[card("Vanishment")]
    );
    assert!(unit(&terminal, first).stealth);
}

#[test]
fn granted_stealth_respects_mark_restrictions_and_persists_through_silence() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Watchtower"), 1, 1));
    let watched = summon(&mut state, "Bosk Troll", 0, 6, Region::Surface);
    let monks = summon(&mut state, "Monks of Kobalsa", 0, 7, Region::Surface);
    let disabled = summon(&mut state, "Bosk Troll", 0, 9, Region::Surface);
    let immune = summon(&mut state, "Bosk Troll", 0, 17, Region::Surface);
    let silenced = summon(&mut state, "Bosk Troll", 0, 18, Region::Surface);
    let (disabled_slot, silenced_slot) = (
        state.unit_index(disabled).unwrap(),
        state.unit_index(silenced).unwrap(),
    );
    state.units[disabled_slot].disabled = true;
    state.units[silenced_slot].silenced = true;
    equip(&mut state, card("Amulet of Niniane"), 17, Some(immune));
    let cast = vanishment(&mut state);
    act(&mut state, &registry, cast);
    assert!(
        [watched, monks, disabled]
            .into_iter()
            .all(|id| !unit(&state, id).stealth)
    );
    assert!(unit(&state, silenced).stealth);
    // Vanishment doesn't target, so "can't be targeted or damaged by magic" doesn't stop it.
    assert!(unit(&state, immune).stealth);
}
