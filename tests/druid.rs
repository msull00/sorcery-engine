use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{Elements, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, Activation, DeckSpec, apply_action_with, create_game_with_first};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::movement::MovePath;
use sorcery_engine::state::{Artifact, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn game(first: u8, player: u8, turn: u16) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Druid").unwrap(),
        atlas: vec![card_by_name("Valley").unwrap(); 8],
        spellbook: vec![card_by_name("Bone Spear").unwrap(); 8],
    };
    let mut state = create_game_with_first([deck(), deck()], 17, first);
    state.phase = Phase::Main;
    state.active_player = player;
    state.turn = turn;
    state
}

fn act(state: &mut GameState, player: u8, action: Action) {
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
}

fn tawny(state: &GameState, player: u8) -> Vec<&sorcery_engine::state::Unit> {
    let card = card_by_name("Tawny").unwrap();
    state.units.iter().filter(|u| u.card == card && u.controller == player).collect()
}

#[test]
fn both_players_summon_tawny_when_they_play_a_site_on_their_first_turn() {
    for first in [0, 1] {
        for player in [0, 1] {
            let turn = if player == first { 1 } else { 2 };
            let mut state = game(first, player, turn);
            let sq = state.avatar_of(player).unwrap().sq;
            let hand_idx = state.players[player as usize].hand.iter().position(|c| c.def().name == "Valley").unwrap() as u8;
            act(&mut state, player, Action::AvatarPlaySite { hand_idx, sq });
            let owls = tawny(&state, player);
            assert_eq!(owls.len(), 1, "first player {first}, acting player {player}");
            assert_eq!((owls[0].sq, owls[0].region), (sq, Region::Surface));
            assert_eq!(owls[0].owner, player);
        }
    }
}

#[test]
fn drawing_a_site_summons_tawny_here_only_on_the_first_turn() {
    for (turn, count) in [(1, 1), (3, 0)] {
        let mut state = game(0, 0, turn);
        let sq = state.avatar_of(0).unwrap().sq;
        state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq));
        act(&mut state, 0, Action::AvatarDrawSite);
        assert_eq!(tawny(&state, 0).len(), count);
    }
}

#[test]
fn draw_triggers_resolve_before_tawny_arrives() {
    let mut state = game(0, 0, 1);
    let sq = state.avatar_of(0).unwrap().sq;
    state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq));
    let first = summon_token_at(&mut state, "Bosk Troll", 0, sq, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Bosk Troll", 0, sq, Region::Surface).unwrap();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card_by_name("Chains of Prometheus").unwrap(), owner: 0, controller: 0,
        sq, region: Region::Surface, carried_by: None, tapped: false, facing: 0,
    });
    act(&mut state, 0, Action::AvatarDrawSite);
    assert!(tawny(&state, 0).is_empty());
    let choices = expand_actions_without_hooks(&state, 0);
    assert!(choices.contains(&Action::ChooseUnit { unit_id: first }));
    assert!(choices.contains(&Action::ChooseUnit { unit_id: second }));
    act(&mut state, 0, choices[0]);
    assert_eq!(tawny(&state, 0).len(), 1);
}

#[test]
fn tawny_is_an_air_token_and_does_not_enter_a_cemetery_when_it_dies() {
    let mut state = game(0, 0, 1);
    let card = card_by_name("Tawny").unwrap();
    assert!(card.def().is_token);
    assert_eq!(card.def().elements.0 & Elements::AIR, Elements::AIR);
    let sq = state.avatar_of(0).unwrap().sq;
    state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq));
    act(&mut state, 0, Action::AvatarDrawSite);
    let id = tawny(&state, 0)[0].id;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, id, 1);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(tawny(&state, 0).is_empty());
    assert!(!state.players[0].cemetery.contains(&card));
}

#[test]
fn site_genesis_resolves_before_tawny_enters_at_the_druids_location() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry, SiteMovementHook, deal_damage_to_unit_id};
    use sorcery_engine::grid::Loc;

    struct EntryProbe;
    impl ScriptRegistry for EntryProbe {
        fn genesis(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Valley").then_some(|state: &mut GameState, _: &EffectCtx| {
                assert!(state.units.iter().all(|unit| unit.card.def().name != "Tawny"));
            })
        }
        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            (card.def().name == "Valley").then_some(|state: &mut GameState, _: Site, id: u16, from: Option<Loc>, _: Loc, _: bool| {
                if from.is_none() && state.units[state.unit_index(id).unwrap()].card.def().name == "Tawny" {
                    deal_damage_to_unit_id(state, id, 1);
                }
            })
        }
    }

    let mut state = game(0, 0, 1);
    let origin = state.avatar_of(0).unwrap().sq;
    state.sites[origin as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, origin));
    let hand_idx = state.players[0].hand.iter().position(|c| c.def().name == "Valley").unwrap() as u8;
    let destination = origin + 1;
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, Action::AvatarPlaySite { hand_idx, sq: destination }, &EntryProbe, &mut trace).unwrap();
    assert!(tawny(&state, 0).is_empty());
    let site_entry = trace.iter().find(|hit| matches!(hit.hook_kind, sorcery_engine::effects::HookKind::SiteEntry)).expect("Tawny triggers the site she entered");
    assert_eq!(site_entry.card.def().name, "Valley");
    assert!(!state.players[0].cemetery.contains(&card_by_name("Tawny").unwrap()));
}

#[test]
fn tawny_waits_until_the_played_sites_genesis_choices_finish() {
    let mut state = game(0, 0, 1);
    let origin = state.avatar_of(0).unwrap().sq;
    state.sites[origin as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, origin));
    state.players[0].hand.push(card_by_name("Boneyard").unwrap());
    for player in 0..2 {
        state.players[player].cemetery.push(card_by_name("Field Laborers").unwrap());
    }
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx, sq: origin + 1 });
    assert!(tawny(&state, 0).is_empty());
    for player in [1, 0] {
        act(&mut state, player, Action::ChoosePlacement { placement: None });
    }
    assert_eq!(tawny(&state, 0).len(), 1);
    assert_eq!(tawny(&state, 0)[0].sq, origin);
}

// Nearby allied sites have "Whenever an enemy enters here, it takes 1 damage." A minion that takes 2
// steps chooses its route, so it can go around those sites.
#[test]
fn a_mover_can_choose_a_route_around_the_flipped_druids_sites() {
    let mut state = game(0, 0, 5);
    for sq in 0..20 {
        state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq));
    }
    let druid = state.avatar_of(0).unwrap().id;
    let slot = state.unit_index(druid).unwrap();
    state.units[slot].sq = 8;
    act(&mut state, 0, Action::activate(druid, Activation::SummonCompanion));
    let courser = summon_token_at(&mut state, "Fine Courser", 1, 12, Region::Surface).unwrap();
    let slot = state.unit_index(courser).unwrap();
    state.units[slot].entered_turn = 1;
    state.active_player = 1;
    state.turn = 6;

    let actions = expand_actions_without_hooks(&state, 1);
    for (via, survives) in [(11, true), (7, false)] {
        let steps = [via, 6].map(|sq| Loc { sq, region: Region::Surface });
        let route = Action::MoveByPath { unit_id: courser, path: MovePath::from_steps(&steps).unwrap(), attack: None };
        assert!(actions.contains(&route), "no route through {via}");
        let mut state = state.clone();
        act(&mut state, 1, route);
        assert_eq!(state.unit_index(courser).is_some(), survives, "through {via}");
    }
}
