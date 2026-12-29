//! Moves Freely costs no movement, but the minion still needs a route (Codex: Moves Freely).

use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, AttackTarget, DeckSpec, create_game_in_format};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

/// A realm holding only the named sites.
fn realm(sites: &[(u8, &str)]) -> GameState {
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for site in state.sites.iter_mut() {
        *site = None;
    }
    for &(sq, name) in sites.iter().chain(&[(15, "Valley"), (19, "Valley")]) {
        state.sites[usize::from(sq)] = Some(Site::played(card(name), 0, sq));
    }
    for (player, sq) in [(0, 15), (1, 19)] {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn put(state: &mut GameState, name: &str, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, 0, sq, region).unwrap();
    let slot = state.unit_index(id).unwrap();
    state.units[slot].entered_turn = 1;
    id
}

/// Every place the minion is offered a move to.
fn offered(state: &GameState, id: u16) -> Vec<(u8, Region)> {
    let mut to: Vec<_> = state
        .actions(0)
        .into_iter()
        .filter_map(|action| match action {
            Action::MoveUnit { unit_id, dest } if unit_id == id => Some((dest.sq, dest.region)),
            Action::MoveByPath { unit_id, path, .. } if unit_id == id => path.destination().map(|at| (at.sq, at.region)),
            _ => None,
        })
        .collect();
    to.sort_by_key(|&(sq, region)| (sq, region as u8));
    to.dedup();
    to
}

use Region::{Surface, Underwater};

// The Codex's map: w1 and w2 are at 0 and 1, A is at 2, B is at 5 and w3 is at 7. Square 6 is void.
const MAP: [(u8, &str); 5] = [(0, "Floodplain"), (1, "Floodplain"), (2, "Valley"), (5, "Valley"), (7, "Floodplain")];

#[test]
fn sir_pelleas_walks_the_first_codex_example() {
    let mut state = realm(&MAP);
    let pelleas = put(&mut state, "Sir Pelleas", 0, Underwater);
    // Floodplain floods adjacent sites, so check which sites are water first.
    let water = state.terrain_masks().water;
    if water & 0b100 == 0 {
        assert_eq!(
            offered(&state, pelleas),
            [(0, Surface), (1, Surface), (1, Underwater), (2, Surface), (5, Surface)],
            "2 free steps and 1 paid step, with no teleport to w3"
        );
    } else {
        panic!("the map needs water sites that don't flood their neighbors: {water:b}");
    }
}

#[test]
fn sir_pelleas_walks_the_second_codex_example() {
    let mut state = realm(&MAP);
    let pelleas = put(&mut state, "Sir Pelleas", 5, Surface);
    assert_eq!(
        offered(&state, pelleas),
        [(0, Surface), (0, Underwater), (1, Surface), (1, Underwater)],
        "the paid step comes first, so A is out of reach"
    );
}

#[test]
fn outback_strider_needs_a_route_of_unoccupied_land() {
    let mut state = realm(&[(0, "Valley"), (1, "Valley"), (2, "Valley"), (3, "Valley"), (4, "Valley"), (12, "Valley")]);
    let strider = put(&mut state, "Outback Strider", 0, Surface);
    assert_eq!(offered(&state, strider), [(1, Surface), (2, Surface), (3, Surface), (4, Surface)], "12 has no route");
    put(&mut state, "Foot Soldier", 3, Surface);
    assert_eq!(offered(&state, strider), [(1, Surface), (2, Surface), (3, Surface)], "the step onto 3 uses its movement");
    put(&mut state, "Foot Soldier", 0, Surface);
    assert_eq!(offered(&state, strider), [(1, Surface), (2, Surface)], "leaving an occupied site isn't free either");
}

#[test]
fn outback_strider_attacks_after_free_steps() {
    let mut state = realm(&[(0, "Valley"), (1, "Valley"), (2, "Valley")]);
    let strider = put(&mut state, "Outback Strider", 0, Surface);
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 2, Surface).unwrap();
    state.apply(0, Action::MoveUnit { unit_id: strider, dest: Loc { sq: 2, region: Surface } }).unwrap();
    state
        .apply(0, Action::ChooseMoveAttack { attacker_id: strider, target: Some(AttackTarget::Unit(enemy)) })
        .unwrap();
}

#[test]
fn a_silenced_mover_pays_for_every_step() {
    let mut state = realm(&[(0, "Valley"), (1, "Valley"), (2, "Valley")]);
    let strider = put(&mut state, "Outback Strider", 0, Surface);
    let slot = state.unit_index(strider).unwrap();
    state.units[slot].silenced = true;
    assert_eq!(offered(&state, strider), [(1, Surface)]);
}

#[test]
fn east_west_dragon_does_not_cross_a_void_sideways() {
    let mut state = realm(&[(0, "Valley"), (1, "Valley"), (3, "Valley"), (4, "Valley")]);
    let dragon = put(&mut state, "East-West Dragon", 0, Surface);
    assert_eq!(offered(&state, dragon), [(1, Surface)]);
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    assert_eq!(
        offered(&state, dragon),
        [(1, Surface), (2, Surface), (3, Surface), (4, Surface), (7, Surface)],
        "free along its row, then 1 paid step"
    );
}

#[test]
fn a_large_lake_does_not_flood_the_action_list() {
    let sites: Vec<_> = (0..15).map(|sq| (sq, "Floodplain")).collect();
    let mut state = realm(&sites);
    let pelleas = put(&mut state, "Sir Pelleas", 0, Surface);
    let moves = state.actions(0).len();
    assert!(moves < 400, "{moves} actions");
    assert!(offered(&state, pelleas).contains(&(14, Underwater)));
}
