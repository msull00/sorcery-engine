use sorcery_engine::engine::Activation;
use sorcery_engine::engine::SearchPick;
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::engine::PullApartSource;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{kill_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;


fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn unit(state: &GameState, id: u16) -> Unit {
    state.units[state.unit_index(id).unwrap()]
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let idx = state.unit_index(id).unwrap();
    &mut state.units[idx]
}

fn alive(state: &GameState, id: u16) -> bool {
    sorcery_engine::effects::unit_is_alive(state, id)
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

/// Sites cycle Valley, Spire, Arid Desert, Stream, so each element has five sources.
fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = ["Valley", "Spire", "Arid Desert", "Stream"][sq % 4];
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[19].as_mut().unwrap().controller = 1;
    let p0_av = state.players[0].avatar_unit_id;
    let p1_av = state.players[1].avatar_unit_id;
    unit_mut(&mut state, p0_av).sq = 0;
    unit_mut(&mut state, p1_av).sq = 19;
    state.players[0].hand.clear();
    state.players[1].hand.clear();
    set_mana(&mut state, 0, 20);
    set_mana(&mut state, 1, 20);
    state
}

fn registry() -> StaticScriptRegistry {
    StaticScriptRegistry::build()
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &registry(), &mut Vec::new())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    apply(state, player, action).unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &registry())
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn cast_minion(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    act(state, player, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state
        .units
        .iter()
        .find(|u| u.card == card(name) && u.sq == sq && u.controller == player)
        .map(|u| u.id)
        .unwrap()
}

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
}

fn choose(id: Option<u16>) -> Action {
    Action::ChooseEntity { entity_id: id }
}


fn rubble(state: &mut GameState, sq: u8) {
    state.sites[usize::from(sq)] = Some(Site::played(card("Rubble"), 0, sq));
}

fn atlas_top(state: &mut GameState, player: u8, name: &str) {
    state.players[usize::from(player)].atlas.push(card(name));
}

fn on_board(state: &GameState, name: &str) -> Vec<Unit> {
    state.units.iter().copied().filter(|u| u.card == card(name)).collect()
}

fn found(card: SearchPick) -> Action {
    Action::ChooseFoundCard { card: Some(card) }
}

const FIND_NONE: Action = Action::ChooseFoundCard { card: None };

#[test]
fn dryad_plays_the_top_site_to_an_adjacent_rubble() {
    let mut state = realm();
    rubble(&mut state, 5);
    atlas_top(&mut state, 0, "Ghost Town");
    let atlas = state.players[0].atlas.len();
    cast_minion(&mut state, 0, "Emberleaf Dryad", 6);
    assert_eq!(state.sites[5].unwrap().card, card("Ghost Town"));
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert_eq!(on_board(&state, "Emberleaf Dryad").len(), 1);
}

#[test]
fn dryad_offers_each_adjacent_rubble() {
    let mut state = realm();
    rubble(&mut state, 5);
    rubble(&mut state, 7);
    rubble(&mut state, 12);
    atlas_top(&mut state, 0, "Ghost Town");
    state.players[0].hand.push(card("Emberleaf Dryad"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert_eq!(offered, vec![Action::AvatarPlayAtlasSite { sq: 5 }, Action::AvatarPlayAtlasSite { sq: 7 }]);
    act(&mut state, 0, Action::AvatarPlayAtlasSite { sq: 7 });
    assert_eq!(state.sites[7].unwrap().card, card("Ghost Town"));
    assert!(state.sites[5].unwrap().is_rubble || state.sites[5].unwrap().card == card("Rubble"));
    assert!(!state.has_pending_response());
}

#[test]
fn dryad_without_adjacent_rubble_does_nothing() {
    let mut state = realm();
    rubble(&mut state, 12);
    atlas_top(&mut state, 0, "Ghost Town");
    let atlas = state.players[0].atlas.len();
    cast_minion(&mut state, 0, "Emberleaf Dryad", 6);
    assert_eq!(state.players[0].atlas.len(), atlas);
    assert!(!state.has_pending_response());
}

#[test]
fn dryad_site_genesis_prompt_chains_with_the_entry() {
    let mut state = realm();
    rubble(&mut state, 5);
    atlas_top(&mut state, 0, "Croaking Swamp");
    state.players[0].hand.push(card("Emberleaf Dryad"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    // The played site's own Genesis is pending and the Dryad entry waits behind it.
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert!(!offered.is_empty());
    let accept = offered[0];
    act(&mut state, 0, accept);
    assert!(!state.has_pending_response(), "{:?}", actions(&state, 0));
    assert_eq!(on_board(&state, "Emberleaf Dryad").len(), 1);
    assert_eq!(state.sites[5].unwrap().card, card("Croaking Swamp"));
}

fn void(state: &mut GameState, sq: u8) {
    state.sites[usize::from(sq)] = None;
}

fn hand_plays(offered: &[Action]) -> Vec<Action> {
    offered.iter().copied().filter(|a| matches!(a, Action::AvatarPlaySite { .. })).collect()
}

#[test]
fn reed_cord_offers_hand_plays_and_a_site_draw() {
    let mut state = realm();
    void(&mut state, 10);
    state.players[0].hand = vec![card("Ghost Town"), card("Foot Soldier")];
    state.players[0].hand.push(card("Reed Cord Measurer"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 2, sq: 6, region: Region::Surface });
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert!(offered.contains(&Action::AvatarPlaySite { hand_idx: 0, sq: 10 }), "{offered:?}");
    assert!(offered.contains(&Action::AvatarDrawSite));
    assert!(hand_plays(&offered).iter().all(|a| matches!(a, Action::AvatarPlaySite { hand_idx: 0, .. })));
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 10 });
    assert_eq!(state.sites[10].unwrap().card, card("Ghost Town"));
    assert!(!state.players[0].hand.contains(&card("Ghost Town")));
    assert!(!state.has_pending_response());
    assert_eq!(on_board(&state, "Reed Cord Measurer").len(), 1);
}

#[test]
fn reed_cord_draws_a_site_instead() {
    let mut state = realm();
    void(&mut state, 10);
    state.players[0].hand = vec![card("Ghost Town"), card("Reed Cord Measurer")];
    let atlas = state.players[0].atlas.len();
    act(&mut state, 0, Action::CastMinion { hand_idx: 1, sq: 6, region: Region::Surface });
    act(&mut state, 0, Action::AvatarDrawSite);
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert_eq!(state.players[0].hand, vec![card("Ghost Town"), card("Valley")]);
    assert!(state.sites[10].is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn reed_cord_with_nothing_to_play_draws_without_asking() {
    let mut state = realm();
    state.players[0].hand = vec![card("Reed Cord Measurer")];
    let atlas = state.players[0].atlas.len();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert_eq!(state.players[0].hand, vec![card("Valley")]);
}

#[test]
fn reed_cord_with_an_empty_atlas_and_no_plays_does_nothing() {
    let mut state = realm();
    state.players[0].atlas.clear();
    state.players[0].hand = vec![card("Reed Cord Measurer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert!(state.players[0].hand.is_empty());
    assert_eq!(on_board(&state, "Reed Cord Measurer").len(), 1);
}

#[test]
fn reed_cord_site_genesis_prompt_chains_with_the_entry() {
    let mut state = realm();
    void(&mut state, 10);
    state.players[0].hand = vec![card("Croaking Swamp"), card("Reed Cord Measurer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 1, sq: 6, region: Region::Surface });
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 10 });
    assert!(state.has_pending_response(), "the played site opens its Genesis first");
    assert!(on_board(&state, "Frog").is_empty());
    let accept = actions(&state, 0)[0];
    act(&mut state, 0, accept);
    assert!(!state.has_pending_response(), "{:?}", actions(&state, 0));
    assert_eq!(on_board(&state, "Reed Cord Measurer").len(), 1);
}

#[test]
fn reed_cord_draw_waits_for_a_chains_prompt_before_the_entry_resumes() {
    let mut state = realm();
    state.players[0].hand = vec![card("Reed Cord Measurer")];
    let id = state.alloc_id();
    state.artifacts.push(sorcery_engine::state::Artifact {
        id,
        card: card("Chains of Prometheus"),
        owner: 0,
        controller: 0,
        sq: 4,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    let trolls = [8, 9].map(|sq| put(&mut state, "Bosk Troll", 0, sq, Region::Surface));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert_eq!(state.players[0].hand, vec![card("Valley")]);
    assert!(state.has_pending_response());
    assert_eq!(actions(&state, 0), trolls.map(|unit_id| Action::ChooseUnit { unit_id }));
    act(&mut state, 0, Action::ChooseUnit { unit_id: trolls[0] });
    assert!(unit(&state, trolls[0]).tapped);
    assert!(!state.has_pending_response());
    assert_eq!(on_board(&state, "Reed Cord Measurer").len(), 1);
}

fn settlers_at(state: &mut GameState, sq: u8) -> u16 {
    put(state, "Frontier Settlers", 0, sq, Region::Surface)
}

fn settlers_action(id: u16, sq: u8) -> Action {
    Action::ActivateAbility { source_id: id, ability: Activation::PlayAtlas { sq, copy_from: None } }
}

#[test]
fn settlers_play_the_top_site_to_an_adjacent_void_and_move_there() {
    let mut state = realm();
    void(&mut state, 5);
    rubble(&mut state, 7);
    atlas_top(&mut state, 0, "Ghost Town");
    let id = settlers_at(&mut state, 6);
    let offered = actions(&state, 0);
    assert!(offered.contains(&settlers_action(id, 5)));
    assert!(offered.contains(&settlers_action(id, 7)));
    assert!(!offered.contains(&settlers_action(id, 11)), "occupied sites are not offered");
    act(&mut state, 0, settlers_action(id, 5));
    assert_eq!(state.sites[5].unwrap().card, card("Ghost Town"));
    let settlers = unit(&state, id);
    assert_eq!((settlers.sq, settlers.region), (5, Region::Surface));
    assert!(settlers.tapped);
}

// Rift Valley and a Mirror Realm that copies it bring their own placement, as they do for Pathfinder.
#[test]
fn settlers_pull_a_row_apart_for_rift_valley() {
    for (top, copied) in [("Rift Valley", false), ("Mirror Realm", true)] {
        let mut state = realm();
        for sq in 0..20 {
            state.sites[sq] = Some(Site::played(card("Ghost Town"), 0, sq as u8));
        }
        void(&mut state, 9);
        if copied {
            state.sites[7] = Some(Site::played(card("Rift Valley"), 0, 7));
        }
        atlas_top(&mut state, 0, top);
        let id = settlers_at(&mut state, 6);
        let rifts: Vec<_> = actions(&state, 0).into_iter().filter(|action| matches!(action,
            Action::ActivateAbility { source_id, ability: Activation::PlayAtlasInRift { .. } } if *source_id == id)).collect();
        assert!(!rifts.is_empty(), "no rift for {top}");
        let play = rifts[0];
        let Action::ActivateAbility { ability: Activation::PlayAtlasInRift { sq, copy_from, .. }, .. } = play else { unreachable!() };
        assert_eq!(copy_from.is_some(), copied);
        assert!([1, 5, 6, 7, 11].contains(&sq), "next to the Settlers");
        act(&mut state, 0, play);
        assert_eq!(state.sites[usize::from(sq)].unwrap().card, card("Rift Valley"));
        assert_eq!(unit(&state, id).sq, sq);
        assert_eq!(state.sites.iter().flatten().count(), 20);
    }
}

// Owner ruling, December 29, 2026: the gap must be adjacent, and the unit moves there. Its own site
// may slide with it, but not to 2 squares from the gap.
#[test]
fn a_rift_that_slides_the_settlers_2_squares_from_the_gap_is_not_offered() {
    use sorcery_engine::engine::RiftDirection::{East, West};
    let mut state = realm();
    for sq in 5..10 {
        state.sites[sq] = Some(Site::played(card("Ghost Town"), 0, sq as u8));
    }
    void(&mut state, 9);
    atlas_top(&mut state, 0, "Rift Valley");
    let id = settlers_at(&mut state, 7);
    let offered = actions(&state, 0);
    let play = |sq, direction| Action::ActivateAbility {
        source_id: id,
        ability: Activation::PlayAtlasInRift { sq, direction, copy_from: None },
    };
    assert!(offered.contains(&play(7, East)), "their own site slides and the gap is beside them");
    assert!(offered.contains(&play(8, East)), "their site stays");
    assert!(!offered.contains(&play(6, East)), "they would slide to 8, 2 squares from the gap");
    assert!(!offered.contains(&play(6, West)), "no void on that side");
    act(&mut state, 0, play(7, East));
    assert_eq!(unit(&state, id).sq, 7);
}

#[test]
fn settlers_lose_the_ability_after_using_it() {
    let mut state = realm();
    void(&mut state, 5);
    void(&mut state, 4);
    atlas_top(&mut state, 0, "Ghost Town");
    atlas_top(&mut state, 0, "Ghost Town");
    let id = settlers_at(&mut state, 6);
    act(&mut state, 0, settlers_action(id, 5));
    unit_mut(&mut state, id).tapped = false;
    let offered = actions(&state, 0);
    assert!(
        !offered.iter().any(|a| matches!(a, Action::ActivateAbility { source_id, ability: Activation::PlayAtlas { .. } } if *source_id == id)),
        "{offered:?}"
    );
}

#[test]
fn settlers_cannot_act_while_summoning_sick_or_tapped() {
    let mut state = realm();
    void(&mut state, 5);
    atlas_top(&mut state, 0, "Ghost Town");
    let id = settlers_at(&mut state, 6);
    unit_mut(&mut state, id).entered_turn = state.turn;
    assert!(!actions(&state, 0).contains(&settlers_action(id, 5)));
    unit_mut(&mut state, id).entered_turn = 1;
    unit_mut(&mut state, id).tapped = true;
    assert!(!actions(&state, 0).contains(&settlers_action(id, 5)));
    assert!(apply(&mut state, 0, settlers_action(id, 5)).is_err());
}

#[test]
fn settlers_site_genesis_prompt_resolves_before_they_move() {
    let mut state = realm();
    void(&mut state, 5);
    atlas_top(&mut state, 0, "Croaking Swamp");
    let id = settlers_at(&mut state, 6);
    act(&mut state, 0, settlers_action(id, 5));
    assert!(state.has_pending_response());
    assert_eq!(unit(&state, id).sq, 6);
    let accept = actions(&state, 0)[0];
    act(&mut state, 0, accept);
    assert!(!state.has_pending_response());
    assert_eq!(unit(&state, id).sq, 5);
}

fn illusionist_action(id: u16) -> Action {
    Action::ActivateAbility { source_id: id, ability: Activation::Search }
}

fn varied_spellbook(state: &mut GameState, player: u8) {
    let names = ["Foot Soldier", "Border Militia", "Sacred Scarabs", "Rimland Nomads", "Field Laborers"];
    state.players[usize::from(player)].spellbook = (0..30).map(|i| card(names[i % names.len()])).collect();
}

fn spellbook_has(state: &GameState, name: &str) -> usize {
    state.players[0].spellbook.iter().filter(|&&c| c == card(name)).count()
}

#[test]
fn illusionist_summons_a_copy_from_hand_nearby_without_shuffling() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    let book = state.players[0].spellbook.clone();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].hand = vec![card("Adept Illusionist")];
    assert!(actions(&state, 0).contains(&illusionist_action(id)));
    act(&mut state, 0, illusionist_action(id));
    assert!(unit(&state, id).tapped);
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Hand(0))), "{offered:?}");
    assert!(offered.contains(&Action::SearchSpellbook));
    assert!(offered.contains(&FIND_NONE));
    act(&mut state, 0, found(SearchPick::Hand(0)));
    let places = actions(&state, 0);
    assert!(places.iter().all(|a| matches!(a, Action::ChooseDestination { dest } if dest.region == Region::Surface)));
    assert!(places.contains(&Action::ChooseDestination { dest: Loc { sq: 7, region: Region::Surface } }));
    assert!(!places.contains(&Action::ChooseDestination { dest: Loc { sq: 19, region: Region::Surface } }));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 7, region: Region::Surface } });
    assert_eq!(on_board(&state, "Adept Illusionist").len(), 2);
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.players[0].spellbook, book, "no spellbook search, no shuffle");
    assert!(!state.has_pending_response());
}

#[test]
fn illusionist_takes_a_copy_from_the_cemetery_without_shuffling() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    let book = state.players[0].spellbook.clone();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].cemetery = vec![card("Foot Soldier"), card("Adept Illusionist")].into();
    act(&mut state, 0, illusionist_action(id));
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Cemetery(CemeteryCard { owner: 0, index: 1 }))), "{offered:?}");
    act(&mut state, 0, found(SearchPick::Cemetery(CemeteryCard { owner: 0, index: 1 })));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 5, region: Region::Surface } });
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Foot Soldier")]);
    assert_eq!(state.players[0].spellbook, book);
    assert_eq!(on_board(&state, "Adept Illusionist").len(), 2);
}

#[test]
fn illusionist_searching_the_spellbook_shuffles() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    state.players[0].spellbook[3] = card("Adept Illusionist");
    let before = state.players[0].spellbook.clone();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    act(&mut state, 0, illusionist_action(id));
    assert!(actions(&state, 0).contains(&Action::SearchSpellbook));
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(_)) })));
    act(&mut state, 0, Action::SearchSpellbook);
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Spellbook(card("Adept Illusionist")))), "{offered:?}");
    assert!(!actions(&state, 0).contains(&Action::SearchSpellbook));
    act(&mut state, 0, found(SearchPick::Spellbook(card("Adept Illusionist"))));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 7, region: Region::Surface } });
    assert_eq!(on_board(&state, "Adept Illusionist").len(), 2);
    assert_eq!(state.players[0].spellbook.len(), before.len() - 1);
    assert_eq!(spellbook_has(&state, "Adept Illusionist"), 0);
    let mut rest = before.clone();
    rest.remove(3);
    assert_ne!(state.players[0].spellbook, rest, "the spellbook was shuffled");
    let mut sorted = state.players[0].spellbook.clone();
    sorted.sort_by_key(|c| c.0);
    rest.sort_by_key(|c| c.0);
    assert_eq!(sorted, rest);
}

#[test]
fn illusionist_may_search_the_spellbook_and_find_nothing() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    let before = state.players[0].spellbook.clone();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].hand = vec![card("Adept Illusionist")];
    act(&mut state, 0, illusionist_action(id));
    act(&mut state, 0, Action::SearchSpellbook);
    act(&mut state, 0, FIND_NONE);
    assert_ne!(state.players[0].spellbook, before);
    assert_eq!(state.players[0].hand, vec![card("Adept Illusionist")]);
    assert_eq!(on_board(&state, "Adept Illusionist").len(), 1);
    assert!(!state.has_pending_response());
}

#[test]
fn illusionist_needs_a_searchable_zone_and_an_untapped_source() {
    let mut state = realm();
    state.players[0].spellbook.clear();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    assert!(!actions(&state, 0).contains(&illusionist_action(id)));
    state.players[0].cemetery = vec![card("Adept Illusionist")].into();
    assert!(actions(&state, 0).contains(&illusionist_action(id)));
    unit_mut(&mut state, id).tapped = true;
    assert!(!actions(&state, 0).contains(&illusionist_action(id)));
    assert!(apply(&mut state, 0, illusionist_action(id)).is_err());
    unit_mut(&mut state, id).tapped = false;
    unit_mut(&mut state, id).entered_turn = state.turn;
    assert!(!actions(&state, 0).contains(&illusionist_action(id)), "summoning sickness");
}

#[test]
fn illusionist_can_decline_after_tapping() {
    let mut state = realm();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].hand = vec![card("Adept Illusionist")];
    act(&mut state, 0, illusionist_action(id));
    act(&mut state, 0, FIND_NONE);
    assert!(unit(&state, id).tapped);
    assert_eq!(state.players[0].hand.len(), 1);
    assert!(!state.has_pending_response());
}

fn knights_here(state: &GameState, sq: u8) -> usize {
    state.units.iter().filter(|u| u.card == card("Brother Knight") && u.sq == sq).count()
}

#[test]
fn knight_summons_a_copy_from_hand_here_and_the_copy_chains() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    state.players[0].hand = vec![card("Brother Knight"), card("Brother Knight")];
    let book = state.players[0].spellbook.clone();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Hand(0))), "{offered:?}");
    assert!(offered.contains(&FIND_NONE));
    assert!(!offered.iter().any(|a| matches!(a, Action::ChooseDestination { .. })), "summoned here, no location choice");
    act(&mut state, 0, found(SearchPick::Hand(0)));
    assert_eq!(knights_here(&state, 6), 2);
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.players[0].spellbook, book, "hand search needs no shuffle");
    // The copy's own Genesis is pending and the first Knight's entry waits behind it.
    assert!(state.has_pending_response());
    act(&mut state, 0, FIND_NONE);
    assert!(!state.has_pending_response());
    assert_eq!(knights_here(&state, 6), 2);
}

#[test]
fn knight_searching_the_spellbook_shuffles() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    state.players[0].spellbook[4] = card("Brother Knight");
    let before = state.players[0].spellbook.clone();
    state.players[0].hand = vec![card("Brother Knight")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(actions(&state, 0).contains(&Action::SearchSpellbook));
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(_)) })));
    act(&mut state, 0, Action::SearchSpellbook);
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Spellbook(card("Brother Knight")))), "{offered:?}");
    assert!(!actions(&state, 0).contains(&Action::SearchSpellbook));
    act(&mut state, 0, found(SearchPick::Spellbook(card("Brother Knight"))));
    assert_eq!(knights_here(&state, 6), 2);
    assert_eq!(spellbook_has(&state, "Brother Knight"), 0);
    assert_eq!(state.players[0].spellbook.len(), before.len() - 1);
    act(&mut state, 0, FIND_NONE);
    assert!(!state.has_pending_response());
}

#[test]
fn knight_may_decline() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    state.players[0].hand = vec![card("Brother Knight"), card("Brother Knight")];
    let book = state.players[0].spellbook.clone();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, FIND_NONE);
    assert_eq!(knights_here(&state, 6), 1);
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(state.players[0].spellbook, book);
    assert!(!state.has_pending_response());
}

#[test]
fn knight_without_a_copy_or_a_spellbook_does_not_ask() {
    let mut state = realm();
    state.players[0].spellbook.clear();
    state.players[0].hand = vec![card("Brother Knight")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert_eq!(knights_here(&state, 6), 1);
}

#[test]
fn knight_chain_of_three_resolves_every_entry() {
    let mut state = realm();
    varied_spellbook(&mut state, 0);
    state.players[0].hand = vec![card("Brother Knight"), card("Brother Knight"), card("Brother Knight")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, found(SearchPick::Hand(0)));
    act(&mut state, 0, found(SearchPick::Hand(0)));
    assert_eq!(knights_here(&state, 6), 3);
    act(&mut state, 0, FIND_NONE);
    assert!(!state.has_pending_response());
    assert!(state.players[0].hand.is_empty());
}

fn angel_book(state: &mut GameState) {
    varied_spellbook(state, 0);
    // Index 29 is the top of the spellbook. Seven spells from the top are indices 23..=29.
    state.players[0].spellbook[27] = card("Avenging Angel");
    state.players[0].spellbook[10] = card("Guardian Angel");
}

#[test]
fn apostles_summon_an_angel_from_the_top_seven_and_shuffle() {
    let mut state = realm();
    angel_book(&mut state);
    let before = state.players[0].spellbook.clone();
    state.players[0].hand = vec![card("Apostles of Thamariel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offered = actions(&state, 0);
    assert!(offered.contains(&found(SearchPick::Spellbook(card("Avenging Angel")))), "{offered:?}");
    assert!(!offered.contains(&found(SearchPick::Spellbook(card("Guardian Angel")))), "outside the top seven");
    assert!(offered.contains(&FIND_NONE));
    act(&mut state, 0, found(SearchPick::Spellbook(card("Avenging Angel"))));
    let places = actions(&state, 0);
    assert!(places.contains(&Action::ChooseDestination { dest: Loc { sq: 8, region: Region::Surface } }));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 8, region: Region::Surface } });
    assert_eq!(on_board(&state, "Avenging Angel").len(), 1);
    assert_eq!(state.players[0].spellbook.len(), before.len() - 1);
    assert_eq!(spellbook_has(&state, "Avenging Angel"), 0);
    assert_eq!(spellbook_has(&state, "Guardian Angel"), 1);
    let mut rest = before.clone();
    rest.remove(27);
    assert_ne!(state.players[0].spellbook, rest, "shuffled afterwards");
    assert!(!state.has_pending_response());
}

#[test]
fn apostles_that_decline_still_shuffle() {
    let mut state = realm();
    angel_book(&mut state);
    let before = state.players[0].spellbook.clone();
    state.players[0].hand = vec![card("Apostles of Thamariel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, FIND_NONE);
    assert!(on_board(&state, "Avenging Angel").is_empty());
    assert_eq!(state.players[0].spellbook.len(), before.len());
    assert_ne!(state.players[0].spellbook, before);
    assert!(!state.has_pending_response());
}

#[test]
fn apostles_without_an_angel_on_top_just_shuffle() {
    let mut state = realm();
    angel_book(&mut state);
    state.players[0].spellbook[27] = card("Foot Soldier");
    let before = state.players[0].spellbook.clone();
    state.players[0].hand = vec![card("Apostles of Thamariel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert_ne!(state.players[0].spellbook, before);
}

#[test]
fn the_angel_is_banished_when_its_apostles_leave_the_realm() {
    let mut state = realm();
    angel_book(&mut state);
    state.players[0].hand = vec![card("Apostles of Thamariel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, found(SearchPick::Spellbook(card("Avenging Angel"))));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 8, region: Region::Surface } });
    let apostles = on_board(&state, "Apostles of Thamariel")[0].id;
    let angel = on_board(&state, "Avenging Angel")[0].id;
    kill_unit_id(&mut state, apostles);
    settle(&mut state);
    assert!(!alive(&state, apostles));
    assert!(!alive(&state, angel));
    assert!(state.players[0].banished.contains(&card("Avenging Angel")));
    assert!(!state.players[0].cemetery.contains(&card("Avenging Angel")));
}

#[test]
fn an_angel_stays_when_a_different_apostles_leave() {
    let mut state = realm();
    angel_book(&mut state);
    let other = put(&mut state, "Apostles of Thamariel", 0, 12, Region::Surface);
    state.players[0].hand = vec![card("Apostles of Thamariel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, found(SearchPick::Spellbook(card("Avenging Angel"))));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 8, region: Region::Surface } });
    kill_unit_id(&mut state, other);
    settle(&mut state);
    let angel = on_board(&state, "Avenging Angel")[0].id;
    assert!(alive(&state, angel));
}

fn crones_setup() -> GameState {
    let mut state = realm();
    state.players[0].hand = vec![card("Cauldron Crones")];
    state
}

#[test]
fn crones_sacrifice_another_minion_here_to_draw_a_spell() {
    let mut state = realm();
    let ally = cast_minion(&mut state, 0, "Field Laborers", 6);
    state.players[0].hand = vec![card("Cauldron Crones")];
    let far = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    state.players[0].spellbook.push(card("Border Militia"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offered = actions(&state, 0);
    assert_eq!(offered, vec![choose(Some(ally)), choose(None)], "only your own other minions here");
    act(&mut state, 0, choose(Some(ally)));
    assert!(!alive(&state, ally));
    assert!(alive(&state, far) && alive(&state, enemy));
    assert_eq!(state.players[0].hand, vec![card("Border Militia")]);
    assert!(state.players[0].cemetery.contains(&card("Field Laborers")));
    assert!(!state.has_pending_response());
    assert_eq!(on_board(&state, "Cauldron Crones").len(), 1);
}

#[test]
fn crones_may_decline_to_sacrifice() {
    let mut state = crones_setup();
    let ally = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let hand = state.players[0].hand.len();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, choose(None));
    assert!(alive(&state, ally));
    assert_eq!(state.players[0].hand.len(), hand - 1);
    assert!(!state.has_pending_response());
}

#[test]
fn crones_with_nothing_to_sacrifice_do_not_ask() {
    let mut state = crones_setup();
    put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert!(state.players[0].hand.is_empty());
}

#[test]
fn dryad_mirror_realm_on_top_copies_a_nearby_site() {
    let mut state = realm();
    rubble(&mut state, 5);
    atlas_top(&mut state, 0, "Mirror Realm");
    state.players[0].hand.push(card("Emberleaf Dryad"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offered = actions(&state, 0);
    assert!(!offered.is_empty());
    assert!(offered.iter().all(|a| matches!(a, Action::PlaySiteCopy { hand_idx: None, sq: 5, .. })), "{offered:?}");
    assert!(!offered.contains(&Action::PlaySiteCopy { hand_idx: None, sq: 5, source_sq: 5 }));
    let Action::PlaySiteCopy { source_sq, .. } = offered[0] else { unreachable!() };
    let copied = state.sites[usize::from(source_sq)].unwrap().card;
    act(&mut state, 0, offered[0]);
    assert_eq!(state.sites[5].unwrap().card, copied);
    assert!(!state.has_pending_response());
}

#[test]
fn settlers_mirror_realm_on_top_copies_a_nearby_site() {
    let mut state = realm();
    void(&mut state, 5);
    atlas_top(&mut state, 0, "Mirror Realm");
    let id = settlers_at(&mut state, 6);
    let offered: Vec<Action> = actions(&state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::ActivateAbility { source_id, ability: Activation::PlayAtlas { sq: 5, .. } } if *source_id == id))
        .collect();
    assert!(!offered.is_empty());
    let Action::ActivateAbility { ability: Activation::PlayAtlas { copy_from: Some(source), .. }, .. } = offered[0] else { panic!("{:?}", offered[0]) };
    let copied = state.sites[usize::from(source)].unwrap().card;
    act(&mut state, 0, offered[0]);
    assert_eq!(state.sites[5].unwrap().card, copied);
    assert_eq!(unit(&state, id).sq, 5);
}

#[test]
fn reed_cord_plays_a_rift_valley_from_hand() {
    let mut state = realm();
    void(&mut state, 10);
    state.players[0].hand = vec![card("Rift Valley"), card("Reed Cord Measurer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 1, sq: 6, region: Region::Surface });
    let offered = actions(&state, 0);
    let rifts: Vec<&Action> = offered.iter().filter(|a| matches!(a, Action::PullApart { source: PullApartSource::Site { .. }, .. })).collect();
    assert!(!rifts.is_empty(), "{offered:?}");
    act(&mut state, 0, *rifts[0]);
    assert!(!state.players[0].hand.contains(&card("Rift Valley")));
    assert!(!state.has_pending_response());
}

#[test]
fn changed_search_slot_cannot_summon_a_replacement_on_selection_or_placement() {
    for placed in [false, true] {
        let mut state = realm();
        let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
        state.players[0].hand = vec![card("Adept Illusionist")];
        act(&mut state, 0, illusionist_action(id));
        let select = found(SearchPick::Hand(0));
        if placed {
            act(&mut state, 0, select);
        }
        state.players[0].hand[0] = card("Brother Knight");
        let dest = Loc { sq: 7, region: Region::Surface };
        act(&mut state, 0, if placed { Action::ChooseDestination { dest } } else { select });
        assert_eq!(state.players[0].hand, [card("Brother Knight")]);
        assert_eq!(on_board(&state, "Adept Illusionist").len(), 1);
        assert!(!state.has_pending_response());
    }
}

#[test]
fn borrowed_search_retains_its_definition_when_the_host_loses_the_mask() {
    use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities, remove_mask};
    let mut state = realm();
    let host = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let definition = card("Adept Illusionist");
    state.players[0].hand = vec![definition, card("Foot Soldier")];
    grant_abilities(&mut state, host, definition, GrantDuration::Mask);
    act(&mut state, 0, illusionist_action(host));
    assert!(unit(&state, host).tapped);
    assert_eq!(unit(&state, host).card, card("Foot Soldier"));
    remove_mask(&mut state, host);
    assert!(!actions(&state, 0).contains(&found(SearchPick::Hand(1))));
    act(&mut state, 0, found(SearchPick::Hand(0)));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 7, region: Region::Surface } });
    assert_eq!(on_board(&state, "Adept Illusionist").len(), 1);
    assert_eq!(state.players[0].hand, [card("Foot Soldier")]);
    assert!(!state.has_pending_response());
}

#[test]
fn cemetery_access_is_optional_and_precedes_looking_in_the_spellbook() {
    for (mana, pay) in [(1, false), (4, false), (4, true)] {
        let mut state = realm();
        state.sites[2] = Some(Site::played(card("Bureau of Occult Control"), 1, 2));
        let name = "Adept Illusionist";
        let id = put(&mut state, name, 0, 6, Region::Surface);
        state.players[0].hand = vec![card(name)];
        state.players[0].cemetery.push(card(name));
        varied_spellbook(&mut state, 0);
        let book = state.players[0].spellbook.clone();
        set_mana(&mut state, 0, mana);
        act(&mut state, 0, illusionist_action(id));
        let cemetery = found(SearchPick::Cemetery(CemeteryCard { owner: 0, index: 0 }));
        if mana >= 2 {
            assert_eq!(actions(&state, 0), [Action::ChoosePayment { pay: true }, Action::ChoosePayment { pay: false }]);
            assert!(apply(&mut state, 0, Action::SearchSpellbook).is_err());
            act(&mut state, 0, Action::ChoosePayment { pay });
        } else {
            assert!(apply(&mut state, 0, Action::ChoosePayment { pay: true }).is_err());
        }
        let balance = if pay { mana - 2 } else { mana };
        assert_eq!(state.available_mana(0), balance);
        let choices = actions(&state, 0);
        assert_eq!(choices.contains(&cemetery), pay);
        assert!(choices.contains(&found(SearchPick::Hand(0))));
        assert!(choices.contains(&Action::SearchSpellbook));
        if !pay { assert!(apply(&mut state, 0, cemetery).is_err()); }
        act(&mut state, 0, Action::SearchSpellbook);
        assert_eq!(actions(&state, 0).contains(&cemetery), pay);
        act(&mut state, 0, if pay { cemetery } else { found(SearchPick::Hand(0)) });
        act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 7, region: Region::Surface } });
        assert_eq!(state.players[0].cemetery.is_empty(), pay);
        assert_eq!(state.players[0].hand.is_empty(), !pay);
        assert_ne!(state.players[0].spellbook, book);
        assert_eq!(state.available_mana(0), balance);
    }
}

#[test]
fn optional_search_cannot_probe_for_a_matching_card_before_committing() {
    let mut state = realm();
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].hand.clear();
    let mut other = state.clone();
    other.players[0].spellbook[1] = card("Adept Illusionist");
    let start = illusionist_action(id);
    for game in [&mut state, &mut other] {
        assert!(actions(game, 0).contains(&start));
        act(game, 0, start);
        assert!(apply(game, 0, found(SearchPick::Spellbook(card("Adept Illusionist")))).is_err());
        assert_eq!(actions(game, 0), [Action::SearchSpellbook, FIND_NONE]);
        act(game, 0, Action::SearchSpellbook);
    }
    assert_eq!(actions(&state, 0), [FIND_NONE]);
    assert_eq!(actions(&other, 0), [found(SearchPick::Spellbook(card("Adept Illusionist"))), FIND_NONE]);
}

#[test]
fn illusionist_summons_from_the_controlled_pile_with_original_ownership() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 1, 2));
    let id = put(&mut state, "Adept Illusionist", 0, 6, Region::Surface);
    state.players[0].cemetery.push(card("Adept Illusionist"));
    state.players[1].cemetery.extend([card("Foot Soldier"), card("Adept Illusionist")]);
    act(&mut state, 0, illusionist_action(id));
    assert!(!actions(&state, 0).contains(&found(SearchPick::Cemetery(CemeteryCard { owner: 0, index: 0 }))));
    act(&mut state, 0, found(SearchPick::Cemetery(CemeteryCard { owner: 1, index: 1 })));
    act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 5, region: Region::Surface } });
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Adept Illusionist")]);
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Foot Soldier")]);
    let copy = state.units.iter().find(|u| u.sq == 5).unwrap();
    assert_eq!((copy.controller, copy.owner), (0, 1));
}
