//! Codex, Rubble: "In all other ways, Rubble is treated the same as any other site."
//! Cards that say "site" without a condition Rubble fails can therefore choose or use it.

use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::card_by_name;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};

const RUBBLE: u8 = 8;

/// Player 0's sites everywhere, except Rubble that nobody controls at square 8. The avatars
/// stand at 7 and 17.
fn realm(hand: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Elementalist").unwrap(),
        spellbook: vec![card_by_name("Zap!").unwrap(); 10],
        atlas: vec![card_by_name("Valley").unwrap(); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand = vec![card_by_name(hand).unwrap()];
    state.gain_mana(0, 12);
    for sq in 0..20u8 {
        // 3 of each other element along the far rows pay every threshold here.
        let name = match sq {
            10..=12 => "Observatory",
            13..=15 => "Active Volcano",
            16 | 18 | 19 => "Pond",
            _ => "Valley",
        };
        state.sites[usize::from(sq)] = Some(Site::played(card_by_name(name).unwrap(), 0, sq));
    }
    let mut rubble = Site::played(card_by_name("Rubble").unwrap(), 1, RUBBLE);
    rubble.is_rubble = true;
    state.sites[usize::from(RUBBLE)] = Some(rubble);
    for (player, sq) in [(0, 7), (1, 17)] {
        let avatar = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[avatar].sq = sq;
    }
    state
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let offers = actions(state, player);
    assert!(offers.contains(&action), "{action:?} is not in {offers:?}");
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
        .unwrap();
}

fn cast_at_rubble(state: &mut GameState, target_unit: Option<u16>) {
    let caster_id = state.players[0].avatar_unit_id;
    act(state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(RUBBLE), target_unit });
}

fn cast_minion(state: &mut GameState, sq: u8) {
    act(state, 0, Action::CastMinion { hand_idx: 0, sq, region: Region::Surface });
}

fn pick(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

fn spawn(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    summon_token_at(state, name, player, sq, Region::Surface).unwrap()
}

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

#[test]
fn teleport_takes_an_ally_to_rubble() {
    let mut state = realm("Teleport");
    let ally = spawn(&mut state, "Foot Soldier", 0, 0);
    cast_at_rubble(&mut state, Some(ally));
    assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, RUBBLE);
}

#[test]
fn bless_wards_rubble() {
    let mut state = realm("Bless");
    cast_at_rubble(&mut state, None);
    assert!(state.sites[usize::from(RUBBLE)].unwrap().ward);
}

#[test]
fn apply_alkahest_destroys_the_minions_on_rubble() {
    let mut state = realm("Apply Alkahest");
    let enemy = spawn(&mut state, "Foot Soldier", 1, RUBBLE);
    cast_at_rubble(&mut state, None);
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn waypoint_portal_links_rubble_to_another_site() {
    let mut state = realm("Waypoint Portal");
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    act(&mut state, 0, pick(RUBBLE));
    act(&mut state, 0, pick(0));
    let scout = spawn(&mut state, "Foot Soldier", 0, 0);
    let index = state.unit_index(scout).unwrap();
    state.units[index].entered_turn = 1;
    act(&mut state, 0, Action::MoveUnit { unit_id: scout, dest: surface(RUBBLE) });
}

#[test]
fn undead_ambush_summons_a_skeleton_on_adjacent_rubble() {
    let mut state = realm("Undead Ambush");
    let enemy = spawn(&mut state, "Foot Soldier", 1, 9);
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(9), target_unit: Some(enemy) });
    assert!(state.units.iter().any(|unit| unit.sq == RUBBLE && unit.card == card_by_name("Skeleton").unwrap()));
}

#[test]
fn minions_that_may_be_cast_elsewhere_can_be_cast_to_rubble() {
    for name in ["Saracen Scout", "Saracen Raiders"] {
        cast_minion(&mut realm(name), RUBBLE);
    }
    let mut state = realm("Apprentice Wizard");
    let cast = Action::CastMinion { hand_idx: 0, sq: RUBBLE, region: Region::Surface };
    assert!(!actions(&state, 0).contains(&cast), "nobody controls the Rubble");
    spawn(&mut state, "Ominous Owl", 0, RUBBLE);
    act(&mut state, 0, cast);
}

#[test]
fn nightwatchmen_ward_the_rubble_they_stand_on() {
    let mut state = realm("Nightwatchmen");
    spawn(&mut state, "Ominous Owl", 0, RUBBLE);
    cast_minion(&mut state, RUBBLE);
    assert!(state.sites[usize::from(RUBBLE)].unwrap().ward);
}

#[test]
fn sinterfee_silences_adjacent_rubble() {
    let mut state = realm("Sinterfee");
    cast_minion(&mut state, 7);
    act(&mut state, 0, pick(RUBBLE));
    assert!(state.site_is_silenced(RUBBLE));
}

#[test]
fn sir_perceval_can_be_sent_to_rubble() {
    let mut state = realm("Sir Perceval");
    cast_minion(&mut state, 7);
    act(&mut state, 1, pick(RUBBLE));
    let index = state.units.iter().position(|unit| unit.card == card_by_name("Sir Perceval").unwrap()).unwrap();
    state.units[index].entered_turn = 1;
    let unit_id = state.units[index].id;
    act(&mut state, 0, Action::MoveUnit { unit_id, dest: surface(RUBBLE) });
    assert!(state.has_pending_response(), "entering the chosen site draws a card");
}

#[test]
fn lord_of_the_void_banishes_adjacent_rubble() {
    let mut state = realm("Zap!");
    spawn(&mut state, "Lord of the Void", 0, 9);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, pick(RUBBLE));
    assert!(state.sites[usize::from(RUBBLE)].is_none());
}

#[test]
fn mudflow_unburrows_the_minions_under_rubble() {
    let mut state = realm("Zap!");
    state.sites[7] = Some(Site::played(card_by_name("Mudflow").unwrap(), 0, 7));
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, RUBBLE, Region::Underground).unwrap();
    state.active_player = 1;
    act(&mut state, 1, Action::EndTurn);
    act(&mut state, 0, pick(RUBBLE));
    assert_eq!(state.units[state.unit_index(burrowed).unwrap()].region, Region::Surface);
}
