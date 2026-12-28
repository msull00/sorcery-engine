//! A unit that an effect moves or teleports enters where it lands, so what waits there triggers.

use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{summon_token_at, tap_unit_id};
use sorcery_engine::engine::{
    Action, Activation, DeckChoice, DeckSpec, HandChoice, apply_action_with, check_state_based,
    create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

/// Player 0's turn, with every site a Valley of theirs and the Avatars in opposite corners.
fn realm(avatar: &str) -> GameState {
    let deck = |avatar| DeckSpec {
        avatar: card(avatar),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(avatar), deck("Sorcerer")], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        state.sites[usize::from(sq)] = Some(Site::played(card("Valley"), 0, sq));
    }
    for (player, sq) in [(0usize, 0u8), (1, 19)] {
        let id = state.players[player].avatar_unit_id;
        unit_mut(&mut state, id).sq = sq;
        state.players[player].hand.clear();
        state.gain_mana(player as u8, 20);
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

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, owner, sq, Region::Surface).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn site(state: &mut GameState, name: &str, owner: u8, sq: u8) {
    state.sites[usize::from(sq)] = Some(Site::played(card(name), owner, sq));
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let offers = actions(state, player);
    assert!(offers.contains(&action), "{action:?} not in {offers:?}");
    apply_action_with::<true, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
}

fn printed(state: &mut GameState, source_id: u16, target_sq: Option<u8>, target_unit: Option<u16>) {
    act(state, 0, Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq, target_unit },
    });
}

/// Give `player` all 4 thresholds, then cast the minion from hand to `sq`.
fn cast(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    for (at, element) in [(15, "Spire"), (16, "Stream"), (17, "Arid Desert"), (10, "Spire"), (11, "Stream"), (12, "Arid Desert")] {
        site(state, element, player, at);
    }
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    act(state, player, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state.units.iter().rev().find(|unit| unit.card == card(name)).unwrap().id
}

fn choose_unit(state: &mut GameState, player: u8, target: u16) {
    let offers = actions(state, player);
    let pick = offers.iter().copied().find(|action| match *action {
        Action::ChooseGenesisTarget { id: Some(id), .. } => id == target,
        Action::ChooseEntity { entity_id: Some(id) } => id == target,
        _ => false,
    });
    act(state, player, pick.unwrap_or_else(|| panic!("{target} not in {offers:?}")));
}

/// The Troll Bridge asks the entrant's controller to discard. They decline, so it strikes for 3.
#[track_caller]
fn bridge_strikes(state: &mut GameState, victim: u16) {
    let player = state.units[state.unit_index(victim).expect("the entrant is in play")].controller;
    let before = unit(state, victim).damage;
    let decline = Action::ChooseHandCard { choice: HandChoice::DeclineDiscard };
    assert!(actions(state, player).contains(&decline), "Troll Bridge did not trigger");
    act(state, player, decline);
    assert!(state.unit_index(victim).is_none_or(|index| state.units[index].damage == before + 3));
}

/// Player 1's minion at `sq` kills an ally of player 0, and then player 0's next turn begins.
fn killer_last_turn(sq: u8) -> (GameState, u16) {
    let mut state = realm("Sorcerer");
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    let victim = put(&mut state, "Foot Soldier", 0, sq);
    let killer = put(&mut state, "Bosk Troll", 1, sq);
    act(&mut state, 1, Action::AttackUnit { attacker_id: killer, target_id: victim });
    assert!(state.unit_index(victim).is_none());
    act(&mut state, 1, Action::EndTurn);
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    state.players[0].hand.clear();
    state.gain_mana(0, 20);
    (state, killer)
}

#[test]
fn ormund_harpooneers_pull() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 0, 7);
    site(&mut state, "Stream", 0, 8);
    let source = put(&mut state, "Ormund Harpooneers", 0, 7);
    let target = put(&mut state, "Autumn Unicorn", 1, 8);
    let pull = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == source)).unwrap();
    act(&mut state, 0, pull);
    assert_eq!(unit(&state, target).sq, 7);
    bridge_strikes(&mut state, target);
}

#[test]
fn megalurker_drags() {
    let (mut state, killer) = killer_last_turn(7);
    site(&mut state, "Troll Bridge", 0, 6);
    cast(&mut state, 0, "Megalurker", 6);
    choose_unit(&mut state, 0, killer);
    assert_eq!(unit(&state, killer).sq, 6);
    bridge_strikes(&mut state, killer);
}

#[test]
fn bitter_departed_teleports() {
    let (mut state, killer) = killer_last_turn(7);
    site(&mut state, "Troll Bridge", 1, 7);
    let departed = cast(&mut state, 0, "Bitter Departed", 5);
    choose_unit(&mut state, 0, killer);
    assert_eq!(unit(&state, departed).sq, 7);
    bridge_strikes(&mut state, departed);
}

#[test]
fn clamor_of_harpies_teleports_its_target() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 0, 6);
    let target = put(&mut state, "Foot Soldier", 1, 8);
    cast(&mut state, 0, "Clamor of Harpies", 6);
    choose_unit(&mut state, 0, target);
    bridge_strikes(&mut state, target);
}

#[test]
fn lacuna_entity_drags() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 0, 6);
    let target = put(&mut state, "Foot Soldier", 1, 7);
    cast(&mut state, 0, "Lacuna Entity", 6);
    choose_unit(&mut state, 0, target);
    bridge_strikes(&mut state, target);
}

#[test]
fn mesmer_demon_makes_its_target_step_closer() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 0, 6);
    let target = put(&mut state, "Autumn Unicorn", 1, 7);
    // A single legal target resolves without a prompt.
    cast(&mut state, 0, "Mesmer Demon", 6);
    assert!(unit(&state, target).tapped);
    bridge_strikes(&mut state, target);
}

#[test]
fn avatar_of_air_flies_a_unit() {
    let mut state = realm("Avatar of Air");
    site(&mut state, "Windmill", 0, 0);
    site(&mut state, "Troll Bridge", 1, 1);
    let flyer = put(&mut state, "Autumn Unicorn", 0, 0);
    let avatar = state.players[0].avatar_unit_id;
    printed(&mut state, avatar, Some(1), Some(flyer));
    bridge_strikes(&mut state, flyer);
}

#[test]
fn draco_corvus_teleports() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 1, 17);
    let draco = put(&mut state, "Draco Corvus", 0, 2);
    let target = put(&mut state, "Autumn Unicorn", 1, 17);
    tap_unit_id(&mut state, target);
    printed(&mut state, draco, None, Some(target));
    bridge_strikes(&mut state, draco);
}

#[test]
fn bull_demons_of_adum_enter_each_location() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 1, 6);
    let demons = put(&mut state, "Bull Demons of Adum", 0, 5);
    printed(&mut state, demons, Some(8), None);
    bridge_strikes(&mut state, demons);
    assert_eq!(unit(&state, demons).sq, 8, "it goes on after the strike");
}

#[test]
fn thundering_giant_teleports() {
    let mut state = realm("Sorcerer");
    site(&mut state, "Troll Bridge", 1, 11);
    let giant = put(&mut state, "Thundering Giant", 0, 6);
    let other = put(&mut state, "Foot Soldier", 1, 11);
    printed(&mut state, giant, Some(11), None);
    bridge_strikes(&mut state, giant);
    assert!(unit(&state, other).tapped);
}

// Codex, Moving to a Specific Location: "the controller of the effect must specify a path that is the
// fewest possible steps to the destination. If there are multiple equally short paths, the controller
// chooses." Each site on the way is entered.
#[test]
fn vesper_swarm_flies_by_a_route_its_controller_chooses() {
    let mut start = realm("Sorcerer");
    let swarm = put(&mut start, "Vesper Swarm", 0, 1);
    let wounded = put(&mut start, "Autumn Unicorn", 1, 11);
    unit_mut(&mut start, wounded).damage = 1;
    let through = |action: &Action| match action {
        Action::MoveByPath { unit_id, path, attack: None } if *unit_id == swarm => {
            path.steps().map(|step| step.sq).collect::<Vec<_>>()
        }
        _ => panic!("only routes are offered: {action:?}"),
    };
    for (bridge, stops) in [(6, true), (5, false), (11, true)] {
        let mut state = start.clone();
        site(&mut state, "Troll Bridge", 1, bridge);
        printed(&mut state, swarm, Some(11), Some(wounded));
        let routes = actions(&state, 0);
        let mut squares: Vec<_> = routes.iter().map(through).collect();
        squares.sort();
        assert_eq!(squares, [[5, 11], [6, 11], [7, 11]]);
        let middle = routes.into_iter().find(|route| through(route)[0] == 6).unwrap();
        act(&mut state, 0, middle);
        if stops {
            bridge_strikes(&mut state, swarm);
        }
        assert_eq!(unit(&state, swarm).sq, 11, "bridge at {bridge}");
    }
}
