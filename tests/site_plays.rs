//! Every ability or effect that plays a site asks one question: where can this site go? It names an area, and the
//! site's own rule applies inside it.

use std::collections::BTreeSet;

use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, Activation, DeckSpec, Placement, PullApartSource, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::session::{Player, Session};
use sorcery_engine::state::{Aura, GameFormat, GameState, Phase, Site};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

/// Player 0's Avatar stands on square 6, and each side controls two rows of Valleys.
fn realm(avatar: &str) -> GameState {
    let deck = |avatar: &str| DeckSpec {
        avatar: card(avatar), atlas: vec![card("Valley"); 15], spellbook: vec![card("Foot Soldier"); 30], collection: vec![],
    };
    let mut state = create_game_in_format([deck(avatar), deck("Sorcerer")], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20 {
        site(&mut state, "Valley", u8::from(sq >= 10), sq);
    }
    for (player, sq) in [(0, 6), (1, 19)] {
        let id = state.players[player].avatar_unit_id;
        let index = state.unit_index(id).unwrap();
        state.units[index].sq = sq;
        state.players[player].hand.clear();
        state.gain_mana(player as u8, 15);
    }
    check_state_based(&mut state);
    state
}

fn site(state: &mut GameState, name: &str, player: u8, sq: u8) {
    state.sites[usize::from(sq)] = Some(Site::played(card(name), player, sq));
}

fn void(state: &mut GameState, squares: &[u8]) {
    for &sq in squares {
        state.sites[usize::from(sq)] = None;
    }
}

fn offers(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let offered = offers(state, player);
    assert!(offered.contains(&action), "{action:?} is not in {offered:?}");
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
}

/// A square, the site that a Mirror Realm copies, and whether a row is pulled apart.
type Play = (u8, Option<u8>, bool);

fn play_of(action: Action) -> Option<Play> {
    Some(match action {
        Action::AvatarPlaySite { sq, .. }
        | Action::AvatarPlayAtlasSite { sq }
        | Action::ChoosePlacement { placement: Some(Placement::Hand { sq, .. }) }
        | Action::ChooseGenesisTarget { id: Some(_), at: Some(Loc { sq, .. }) } => (sq, None, false),
        Action::PlaySiteCopy { sq, source_sq, .. } => (sq, Some(source_sq), false),
        Action::PullApart { source: PullApartSource::Site { copy_from, .. }, sq, .. } => (sq, copy_from, true),
        Action::ActivateAbility { ability: Activation::PlayAtlas { sq, copy_from }, .. } => (sq, copy_from, false),
        Action::ActivateAbility { ability: Activation::PlayAtlasInRift { sq, copy_from, .. }, .. } => (sq, copy_from, true),
        _ => return None,
    })
}

fn plays(state: &GameState, player: u8) -> BTreeSet<Play> {
    offers(state, player).into_iter().filter_map(play_of).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Avatar,
    Measurer,
    Spell,
    Pathfinder,
    Settlers,
    Road,
}

/// The ways that this ability or effect on square 6 can play the site.
fn plays_by(by: By, board: &impl Fn(&mut GameState), name: &str) -> BTreeSet<Play> {
    let mut state = realm(if by == By::Pathfinder { "Pathfinder" } else { "Sorcerer" });
    board(&mut state);
    let caster_id = state.players[0].avatar_unit_id;
    match by {
        By::Avatar => state.players[0].hand.push(card(name)),
        By::Measurer => {
            state.players[0].hand = vec![card("Reed Cord Measurer"), card(name)];
            act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
        }
        By::Spell => {
            let spell = if card(name).def().is_water_site { "Overflow" } else { "Landmass" };
            state.players[0].hand = vec![card(spell), card(name)];
            // The spell needs its threshold.
            for sq in [8, 9] {
                site(&mut state, if spell == "Overflow" { "Stream" } else { "Valley" }, 0, sq);
            }
            act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
        }
        By::Pathfinder => state.players[0].atlas.push(card(name)),
        By::Settlers => {
            state.players[0].atlas.push(card(name));
            let id = summon_token_at(&mut state, "Frontier Settlers", 0, 6, Region::Surface).unwrap();
            let index = state.unit_index(id).unwrap();
            state.units[index].entered_turn = 1;
        }
        By::Road => {
            void(&mut state, &[6]);
            state.players[0].hand = vec![card("Imperial Road"), card(name)];
            act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
            assert_eq!(state.action_player(), 0, "the opponent has no site to play");
        }
    }
    plays(&state, 0)
}

const OWN_RULES: [&str; 6] = ["Valley", "Mirage", "Cornerstone", "Heirloom Lost", "The Apex of Babel", "Mirror Realm"];

/// The squares next to 6 and further away hold the same things: a void, Rubble, an Elite site, and a Base of Babel.
fn mixed_board(state: &mut GameState) {
    void(state, &[1, 3]);
    for sq in [5, 9] {
        site(state, "Rubble", 0, sq);
    }
    for sq in [7, 13] {
        site(state, "Glastonbury Tor", 1, sq);
    }
    for sq in [11, 17] {
        site(state, "The Base of Babel", 0, sq);
    }
}

#[test]
fn only_the_current_controller_of_the_base_can_build_babel() {
    let mut state = realm("Sorcerer");
    site(&mut state, "The Base of Babel", 1, 7);
    state.players[0].hand.push(card("The Apex of Babel"));
    let build = Action::AvatarPlaySite { hand_idx: 0, sq: 7 };
    assert!(!offers(&state, 0).contains(&build));
    let registry = StaticScriptRegistry::build();
    assert!(apply_action_with::<false, _>(&mut state, 0, build, &registry, &mut Vec::new()).is_err());
    assert!(!state.avatar_of(0).unwrap().tapped);
    assert_eq!(state.players[0].hand, [card("The Apex of Babel")]);

    state.sites[7].as_mut().unwrap().controller = 0;
    act(&mut state, 0, build);
    let tower = state.sites[7].unwrap();
    assert_eq!(tower.name(), "The Tower of Babel");
    assert_eq!(tower.foundation.unwrap().physical, Some((card("The Base of Babel"), 1)));
    act(&mut state, 0, Action::FinishSelection);
}

#[test]
fn site_effects_cannot_build_babel_on_an_opposing_base() {
    let board = |state: &mut GameState| {
        site(state, "The Base of Babel", 1, 7);
        site(state, "The Apex of Babel", 1, 2);
        void(state, &[5]);
    };
    for by in [By::Avatar, By::Measurer, By::Spell, By::Pathfinder, By::Settlers, By::Road] {
        assert!(!plays_by(by, &board, "The Apex of Babel").contains(&(7, None, false)), "{by:?}");
        assert!(!plays_by(by, &board, "Mirror Realm").contains(&(7, Some(2), false)), "{by:?}");
    }
}

#[test]
fn atlas_reveals_without_playing_when_only_the_opponent_controls_a_base_of_babel() {
    for avatar in ["Pathfinder", "Sorcerer"] {
        let mut state = realm(avatar);
        site(&mut state, "The Base of Babel", 1, 7);
        site(&mut state, "The Apex of Babel", 1, 2);
        let id = if avatar == "Pathfinder" {
            state.players[0].avatar_unit_id
        } else {
            let id = summon_token_at(&mut state, "Frontier Settlers", 0, 6, Region::Surface).unwrap();
            let index = state.unit_index(id).unwrap();
            state.units[index].entered_turn = 1;
            id
        };
        for top in [card("The Apex of Babel"), card("Mirror Realm")] {
            let mut state = state.clone();
            state.players[0].atlas.push(top);
            act(&mut state, 0, Action::activate(id, Activation::RevealAtlas));
            let unit = &state.units[state.unit_index(id).unwrap()];
            assert!(unit.tapped);
            assert_eq!(unit.sq, 6);
            let seen = sorcery_engine::ecs::observation::observe(&state, 1.try_into().unwrap(), &StaticScriptRegistry::build());
            assert_eq!(seen.players[0].revealed_atlas_top, Some(top));
            assert!(!state.has_pending_response());
        }
    }
}

#[test]
fn an_effect_limits_the_area_and_keeps_the_sites_own_rule() {
    let next_to_6 = [1, 5, 6, 7, 11];
    for name in OWN_RULES {
        let anywhere = plays_by(By::Avatar, &mixed_board, name);
        assert!(!anywhere.is_empty(), "{name}");
        assert_eq!(plays_by(By::Measurer, &mixed_board, name), anywhere, "{name} by Reed Cord Measurer");
        for by in [By::Pathfinder, By::Settlers] {
            let expected = anywhere.iter().copied().filter(|(sq, ..)| next_to_6.contains(sq)).collect::<BTreeSet<_>>();
            assert!(!expected.is_empty(), "{name} by {by:?}");
            assert_eq!(plays_by(by, &mixed_board, name), expected, "{name} by {by:?}");
        }
    }
}

#[test]
fn imperial_road_lets_each_site_use_its_own_rule_next_to_the_road() {
    let squares = |name| plays_by(By::Road, &mixed_board, name).into_iter().map(|(sq, ..)| sq).collect::<BTreeSet<_>>();
    assert_eq!(squares("Valley"), BTreeSet::from([1, 5]));
    assert_eq!(squares("Mirage"), BTreeSet::from([1, 5, 11]), "it can't replace the Road that it has to be next to");
    assert_eq!(squares("Heirloom Lost"), BTreeSet::from([1, 5, 7]));
    assert_eq!(squares("The Apex of Babel"), BTreeSet::from([1, 5, 11]));
    let copies = plays_by(By::Road, &mixed_board, "Mirror Realm");
    assert!(copies.contains(&(1, Some(6), false)), "the Mirror Realm can copy the Road: {copies:?}");
    assert!(copies.iter().all(|&(sq, from, _)| [1, 5, 7, 11].contains(&sq) && from.is_some()), "{copies:?}");
}

#[test]
fn surrounded_settlers_can_still_reveal_a_site_that_makes_its_own_room() {
    let board = |_: &mut GameState| {};
    assert_eq!(plays_by(By::Settlers, &board, "Mirage"), plays_by(By::Pathfinder, &board, "Mirage"));
    assert!(plays_by(By::Settlers, &board, "Mirage").contains(&(7, None, false)));
    assert!(plays_by(By::Settlers, &board, "Valley").is_empty());
}

/// No void is next to square 6, and the row can slide toward the void on 9.
fn full_row(state: &mut GameState) {
    void(state, &[9]);
}

#[test]
fn every_effect_can_pull_a_row_apart() {
    for by in [By::Avatar, By::Measurer, By::Spell, By::Pathfinder, By::Settlers, By::Road] {
        let board = |state: &mut GameState| {
            full_row(state);
            if by == By::Spell { void(state, &[4]); }
        };
        let gaps = plays_by(by, &board, "Rift Valley").into_iter().filter(|play| play.2).count();
        assert!(gaps > 0, "{by:?} offers no gap");
    }
}

#[test]
fn a_row_that_moves_takes_imperial_road_to_its_new_square() {
    let mut state = realm("Sorcerer");
    void(&mut state, &[6, 9]);
    state.players[0].hand = vec![card("Imperial Road"), card("Stream")];
    state.players[1].hand = vec![card("Rift Valley")];
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    let pulls = offers(&state, 1).into_iter().filter(|action| matches!(action, Action::PullApart { .. })).collect::<Vec<_>>();
    let moves_the_road = *pulls.iter().find(|action| matches!(action, Action::PullApart { sq: 6, .. })).expect("a gap on square 6");
    act(&mut state, 1, moves_the_road);
    assert_eq!(state.sites[6].unwrap().card, card("Rift Valley"));
    assert_eq!(state.sites[7].unwrap().card, card("Imperial Road"));
    // Nothing next to square 7 is open, so the player has no offer there and the turn goes on.
    assert!(!state.has_pending_response());
    assert!(state.players[0].hand.contains(&card("Stream")));
}

#[test]
fn imperial_road_shows_the_opponent_their_own_ways_to_play() {
    for (name, wanted) in [("Mirror Realm", "a copy"), ("Rift Valley", "a gap")] {
        let mut state = realm("Sorcerer");
        void(&mut state, &[1, 6, 9]);
        state.players[0].hand = vec![card("Imperial Road")];
        state.players[1].hand = vec![card(name)];
        let mut session = Session::from_study_state(state);
        let seats = session.pending_players().collect::<Vec<Player>>();
        let first = seats[0];
        session.play(first, Action::AvatarPlaySite { hand_idx: 0, sq: 6 }).unwrap();
        let second = session.pending_players().next().unwrap();
        assert!(second != first, "the opponent chooses first");
        let decision = session.decision(second).unwrap();
        let special = decision.observation().visible_choices.iter().copied().find(|&action| {
            play_of(action).is_some_and(|(_, copy_from, gap)| copy_from.is_some() || gap)
        });
        session.play(second, special.unwrap_or_else(|| panic!("{name}: {wanted} is missing"))).unwrap();
        assert!(session.state().players[1].hand.is_empty());
    }
}

#[test]
fn no_site_is_played_on_a_salted_square_whatever_makes_the_room() {
    for by in [By::Avatar, By::Measurer, By::Pathfinder, By::Settlers] {
        let salted = |state: &mut GameState| {
            full_row(state);
            let id = state.alloc_id();
            state.auras.push(Aura {
                id, card: card("Salt the Earth"), owner: 1, controller: 1, sq_mask: 1 << 7,
                entered_turn: 1, entered_at: 1, animation: None, copied_from: None, mesmerism: None, border: None,
            });
        };
        let gap_on_7 = |plays: BTreeSet<Play>| plays.contains(&(7, None, true));
        assert!(gap_on_7(plays_by(by, &full_row, "Rift Valley")), "{by:?}");
        assert!(!gap_on_7(plays_by(by, &salted, "Rift Valley")), "{by:?}");
    }
}
