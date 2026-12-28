//! Units that deal the killing damage together each killed the minion.

use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, AttackTarget, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

/// Player 0 owns squares 0 to 9 and player 1 the rest, all Valleys.
fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        state.sites[usize::from(sq)] = Some(Site::played(card("Valley"), u8::from(sq >= 10), sq));
    }
    for (player, sq) in [(0usize, 0u8), (1, 19)] {
        let id = state.players[player].avatar_unit_id;
        unit_mut(&mut state, id).sq = sq;
        state.players[player].hand.clear();
        state.gain_mana(player as u8, 15);
    }
    check_state_based(&mut state);
    state
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let index = state.unit_index(id).unwrap();
    &mut state.units[index]
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, owner, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let offers = actions(state, player);
    assert!(offers.contains(&action), "{action:?} not in {offers:?}");
    apply_action_with::<true, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
}

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

/// Player 0's `attacker` attacks one of 2 copies of `defender`, and the other one joins the fight.
fn shared_kill(attacker: &str, defender: &str, also: Option<&str>) -> (GameState, [u16; 2]) {
    let mut state = realm();
    if let Some(name) = also {
        put(&mut state, name, 1, 19, Region::Surface);
    }
    let pair = [(); 2].map(|()| put(&mut state, defender, 1, 12, Region::Surface));
    let attacker_id = put(&mut state, attacker, 0, 7, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: attacker_id, dest: surface(12) });
    act(&mut state, 0, Action::ChooseMoveAttack { attacker_id, target: Some(AttackTarget::Unit(pair[0])) });
    let units = 1 << state.unit_index(pair[1]).unwrap();
    act(&mut state, 1, Action::Defend { units });
    for _ in 0..8 {
        if state.unit_index(attacker_id).is_none() || !state.has_pending_response() {
            break;
        }
        let player = state.action_player();
        let action = *actions(&state, player).last().unwrap();
        act(&mut state, player, action);
    }
    assert!(state.unit_index(attacker_id).is_none(), "the attacker died");
    (state, pair)
}

#[test]
fn accursed_albatross_kills_the_allies_of_every_killer() {
    let (state, pair) = shared_kill("Accursed Albatross", "Croll Morlocks", None);
    assert!(pair.iter().all(|&id| state.unit_index(id).is_none()), "each is the other's nearby ally");
}

#[test]
fn blunderbore_rewards_every_giant_that_shares_a_kill() {
    let (state, pair) = shared_kill("Scent Hounds", "Croll Morlocks", Some("Blunderbore"));
    for id in pair {
        assert_eq!(unit(&state, id).power_mod, 1);
    }
    assert!(state.players[0].banished.contains(&card("Scent Hounds")));
}

#[test]
fn sir_pellinore_draws_for_a_shared_kill_wherever_he_is_listed() {
    let (mut state, _) = shared_kill("Scent Hounds", "Sir Pellinore", None);
    for _ in 0..2 {
        assert!(state.has_pending_response(), "each of them draws a card");
        let player = state.action_player();
        let action = actions(&state, player)[0];
        act(&mut state, player, action);
    }
    assert_eq!(state.players[1].hand.len(), 2);
}
