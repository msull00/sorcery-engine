use sorcery_engine::engine::Restraint;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format, SearchPick, CemeteryCard, Activation};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site, Unit};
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

/// Sites cycle Valley, Spire, Arid Desert, Stream, so each element has five sources. The realm is
/// five squares wide: square 6 has neighbours 1, 5, 7 and 11.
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
        .unwrap_or_else(|| panic!("{name} did not stay at {sq}"))
}

/// Cast a minion and find it wherever its Genesis left it.
fn cast_minion_anywhere(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    act(state, player, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state
        .units
        .iter()
        .find(|u| u.card == card(name) && u.controller == player)
        .map(|u| u.id)
        .unwrap_or_else(|| panic!("{name} left the realm"))
}

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn square(state: &GameState, id: u16) -> u8 {
    unit(state, id).sq
}

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

fn choose(id: Option<u16>) -> Action {
    Action::ChooseEntity { entity_id: id }
}

fn banished(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].banished.contains(&card(name))
}

fn pass_turn(state: &mut GameState) {
    act(state, state.active_player, Action::EndTurn);
    act(state, state.active_player, Action::DrawChoice { deck: DeckChoice::Spellbook });
}

/// End the active player's turn and stop before the next player's draw choice.
fn pass_turn_end_only(state: &mut GameState) {
    act(state, state.active_player, Action::EndTurn);
}

fn aura_at(state: &mut GameState, name: &str, controller: u8, mask: u32) -> u16 {
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card(name),
        sq_mask: mask,
        controller,
        owner: controller,
        entered_turn: 1,
        entered_at: 0,
        border: None,
        mesmerism: None,
        animation: None,
        copied_from: None,
    });
    id
}

// --- Keywords ---

#[test]
fn keyword_cards_carry_their_printed_keywords() {
    let expected: &[(&str, u32)] = &[
        ("Frog (Blue)", Keywords::SUBMERGE),
        ("Frog (Green)", Keywords::SUBMERGE),
        ("Frog (Red)", Keywords::SUBMERGE),
        ("Arjaro Exorcist", Keywords::SPELLCASTER),
        ("Guardian Angel", Keywords::AIRBORNE),
        ("Asmodeus", Keywords::STEALTH),
        ("Far East Assassin", Keywords::STEALTH),
        ("Ghost Ship", Keywords::VOIDWALK),
    ];
    for &(name, flag) in expected {
        assert!(card(name).def().keywords.has(flag), "{name} keyword");
    }
}

// --- Frogs ---

#[test]
fn frog_variants_are_zero_power_submergers() {
    for name in ["Frog (Blue)", "Frog (Green)", "Frog (Red)"] {
        let mut state = realm();
        let frog = put(&mut state, name, 0, 3, Region::Underwater);
        assert_eq!(unit(&state, frog).region, Region::Underwater, "{name} enters underwater");
        assert_eq!(state.unit_power(&unit(&state, frog)), 0);
    }
}

// --- Arjaro Exorcist ---

#[test]
fn exorcist_offers_adjacent_visible_demons_spirits_and_auras() {
    let mut state = realm();
    let demon = put(&mut state, "Vile Imp", 1, 7, Region::Surface);
    let spirit = put(&mut state, "Cloud Spirit", 0, 11, Region::Surface);
    let mortal = put(&mut state, "Eltham Townsfolk", 1, 5, Region::Surface);
    let far = put(&mut state, "Vile Imp", 1, 8, Region::Surface);
    let hidden = put(&mut state, "Gossamer Ghost", 1, 1, Region::Surface);
    assert!(unit(&state, hidden).stealth);
    let aura = aura_at(&mut state, "Flood", 1, bit(7) | bit(8) | bit(12) | bit(13));
    let far_aura = aura_at(&mut state, "Flood", 1, bit(13) | bit(14) | bit(18) | bit(19));
    cast_minion(&mut state, 0, "Arjaro Exorcist", 6);
    let offers = actions(&state, 0);
    for id in [demon, spirit] {
        assert!(offers.contains(&choose(Some(id))), "{id} is an adjacent Demon or Spirit");
    }
    assert!(offers.contains(&choose(Some(aura))), "an aura covering an adjacent square");
    for id in [mortal, far, hidden, far_aura] {
        assert!(!offers.contains(&choose(Some(id))), "{id} is not a legal target");
    }
    assert!(!offers.contains(&choose(None)), "the Genesis is not optional");
    assert!(actions(&state, 1).is_empty(), "only the Exorcist's controller chooses");
    act(&mut state, 0, choose(Some(demon)));
    assert!(banished(&state, 1, "Vile Imp"));
    assert!(state.players[1].cemetery.is_empty(), "banished, not killed");
    assert!(state.unit_index(demon).is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn exorcist_breaks_only_enemy_ward_with_or_without_a_target_prompt() {
    for owner in [1, 0] {
        for prompted in [false, true] {
            let mut state = realm();
            let spirit = put(&mut state, "Cloud Spirit", owner, 7, Region::Surface);
            unit_mut(&mut state, spirit).ward = true;
            if prompted {
                put(&mut state, "Vile Imp", 1, 11, Region::Surface);
            }
            cast_minion(&mut state, 0, "Arjaro Exorcist", 6);
            if prompted {
                assert!(unit(&state, spirit).ward);
                act(&mut state, 0, choose(Some(spirit)));
            }
            assert_eq!(alive(&state, spirit), owner == 1);
            if owner == 1 {
                assert!(!unit(&state, spirit).ward);
            }
            assert_eq!(banished(&state, owner, "Cloud Spirit"), owner == 0);
            assert!(!state.has_pending_response());
        }
    }
}

#[test]
fn exorcist_banishes_an_adjacent_aura_for_its_owner() {
    let mut state = realm();
    let aura = aura_at(&mut state, "Flood", 1, bit(11) | bit(12) | bit(16) | bit(17));
    cast_minion(&mut state, 0, "Arjaro Exorcist", 6);
    assert!(!state.has_pending_response(), "the aura is the only target");
    assert!(state.auras.iter().all(|a| a.id != aura));
    assert!(banished(&state, 1, "Flood"));
    assert!(state.players[1].cemetery.is_empty());
}

#[test]
fn exorcist_with_no_target_does_nothing() {
    let mut state = realm();
    let bystander = put(&mut state, "Eltham Townsfolk", 1, 7, Region::Surface);
    let exorcist = cast_minion(&mut state, 0, "Arjaro Exorcist", 6);
    assert!(!state.has_pending_response());
    assert!(alive(&state, bystander) && alive(&state, exorcist));
}

#[test]
fn exorcist_cannot_banish_itself_but_may_banish_an_ally() {
    let mut state = realm();
    let ally = put(&mut state, "Cloud Spirit", 0, 7, Region::Surface);
    let exorcist = cast_minion(&mut state, 0, "Arjaro Exorcist", 6);
    assert!(state.unit_index(ally).is_none(), "the lone legal target is banished without a choice");
    assert!(alive(&state, exorcist));
}

// --- Instigator Imp ---

#[test]
fn imp_makes_two_enemy_minions_at_a_nearby_location_fight() {
    let mut state = realm();
    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let boars = put(&mut state, "Wild Boars", 1, 7, Region::Surface);
    cast_minion(&mut state, 0, "Instigator Imp", 6);
    assert!(!state.has_pending_response(), "exactly two enemies need no choice of fighters");
    assert!(!alive(&state, boars), "the 3 power Troll kills the 2/2 Boars");
    assert_eq!(unit(&state, troll).damage, 2, "the Boars struck back at once");
}

#[test]
fn imp_lets_the_controller_pick_both_fighters_from_three_enemies() {
    let mut state = realm();
    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let boars = put(&mut state, "Wild Boars", 1, 7, Region::Surface);
    let sheep = put(&mut state, "Eltham Townsfolk", 1, 7, Region::Surface);
    let ally = put(&mut state, "Snow Leopard", 0, 7, Region::Surface);
    cast_minion(&mut state, 0, "Instigator Imp", 6);
    assert!(!state.has_pending_response() || actions(&state, 0).contains(&choose(Some(troll))));
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(troll))) && offers.contains(&choose(Some(boars))));
    assert!(!offers.contains(&choose(Some(ally))), "allies are not enemy minions");
    act(&mut state, 0, choose(Some(troll)));
    let second = actions(&state, 0);
    assert!(!second.contains(&choose(Some(troll))), "the second fighter is another minion");
    assert!(second.contains(&choose(Some(sheep))));
    act(&mut state, 0, choose(Some(sheep)));
    assert!(!alive(&state, sheep), "the Townsfolk dies to the Troll");
    assert_eq!(unit(&state, troll).damage, 2);
    assert_eq!(unit(&state, boars).damage, 0, "the third enemy took no part");
    assert!(!state.has_pending_response());
}

#[test]
fn imp_needs_two_enemy_minions_at_one_location_and_ignores_allies_and_avatars() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    put(&mut state, "Wild Boars", 1, 8, Region::Surface);
    put(&mut state, "Snow Leopard", 0, 7, Region::Surface);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 7;
    let imp = cast_minion(&mut state, 0, "Instigator Imp", 6);
    assert!(!state.has_pending_response(), "no location holds two enemy minions");
    assert!(alive(&state, imp));
    assert_eq!(unit(&state, enemy_avatar).damage, 0);
}

#[test]
fn imp_chooses_among_locations_with_two_enemies_and_skips_far_ones() {
    let mut state = realm();
    let a = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let b = put(&mut state, "Wild Boars", 1, 7, Region::Surface);
    let c = put(&mut state, "Raal Dromedary", 1, 11, Region::Surface);
    let d = put(&mut state, "Swamp Buffalo", 1, 11, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 9, Region::Surface);
    put(&mut state, "Wild Boars", 1, 9, Region::Surface);
    cast_minion(&mut state, 0, "Instigator Imp", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&Action::ChooseDestination { dest: surface(7) }));
    assert!(offers.contains(&Action::ChooseDestination { dest: surface(11) }));
    assert!(!offers.contains(&Action::ChooseDestination { dest: surface(9) }), "not nearby");
    act(&mut state, 0, Action::ChooseDestination { dest: surface(11) });
    assert!(!alive(&state, c) && !alive(&state, d), "two 2/2 minions kill each other");
    assert_eq!(unit(&state, a).damage + unit(&state, b).damage, 0);
}

#[test]
fn imp_cannot_target_a_location_in_another_region() {
    let mut state = realm();
    put(&mut state, "Aaj-kegon Ghost Crabs", 1, 7, Region::Underground);
    put(&mut state, "Aaj-kegon Ghost Crabs", 1, 7, Region::Underground);
    let imp = cast_minion(&mut state, 0, "Instigator Imp", 6);
    assert!(!state.has_pending_response(), "the Imp is on the surface and they are underground");
    assert!(alive(&state, imp));
}

// --- Guardian Angel ---

#[test]
fn angel_flies_to_a_weaker_ally_and_wards_it() {
    let mut state = realm();
    let weak = put(&mut state, "Eltham Townsfolk", 0, 7, Region::Surface);
    let equal = put(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    let stronger = put(&mut state, "Gyre Hippogriffs", 0, 14, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let angel = cast_minion_anywhere(&mut state, 0, "Guardian Angel", 6);
    let _ = (equal, stronger, enemy);
    assert!(!state.has_pending_response(), "the Townsfolk is the only weaker ally");
    assert_eq!(square(&state, angel), 7, "flew to the weaker ally");
    assert!(unit(&state, weak).ward, "and warded it");
    assert!(!unit(&state, angel).ward);
}

#[test]
fn angel_offers_every_weaker_ally_and_never_a_stronger_or_enemy_one() {
    let mut state = realm();
    let near = put(&mut state, "Eltham Townsfolk", 0, 7, Region::Surface);
    let far = put(&mut state, "Wild Boars", 0, 14, Region::Surface);
    let equal = put(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    let angel = cast_minion_anywhere(&mut state, 0, "Guardian Angel", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(near))) && offers.contains(&choose(Some(far))));
    assert!(!offers.contains(&choose(Some(equal))), "power 3 is not weaker than 3");
    assert!(!offers.contains(&choose(Some(enemy))), "allied minions only");
    act(&mut state, 0, choose(Some(far)));
    assert!(state.has_pending_response(), "equally short routes to square 14 remain to choose between");
    let routes = actions(&state, 0);
    assert!(routes.iter().all(|a| matches!(a, Action::MoveByPath { unit_id, .. } if *unit_id == angel)));
    act(&mut state, 0, routes[0]);
    assert_eq!(square(&state, angel), 14);
    assert!(unit(&state, far).ward);
    assert!(!unit(&state, near).ward);
}

// Codex, Airborne: "When taking a step, it may move diagonally." Moving to a Specific Location: the
// path has "the fewest possible steps".
#[test]
fn angel_flies_diagonally_in_1_step() {
    let mut state = realm();
    let weak = put(&mut state, "Eltham Townsfolk", 0, 12, Region::Surface);
    let angel = cast_minion_anywhere(&mut state, 0, "Guardian Angel", 6);
    assert!(!state.has_pending_response(), "1 diagonal step is the only shortest route");
    assert_eq!(square(&state, angel), 12);
    assert!(unit(&state, weak).ward);
}

#[test]
fn angel_does_not_fly_to_an_ally_already_sharing_its_location() {
    let mut state = realm();
    let here = put(&mut state, "Eltham Townsfolk", 0, 6, Region::Surface);
    let angel = cast_minion_anywhere(&mut state, 0, "Guardian Angel", 6);
    assert!(!state.has_pending_response());
    assert_eq!(square(&state, angel), 6);
    assert!(!unit(&state, here).ward, "that is not flying to it");
}

#[test]
fn angel_without_a_weaker_ally_does_nothing() {
    let mut state = realm();
    put(&mut state, "Gyre Hippogriffs", 0, 7, Region::Surface);
    let angel = cast_minion_anywhere(&mut state, 0, "Guardian Angel", 6);
    assert!(!state.has_pending_response());
    assert_eq!(square(&state, angel), 6);
}

// --- Hotwheel ---

#[test]
fn hotwheel_rolls_two_steps_forward_striking_a_unit_at_each_location_it_enters() {
    let mut state = realm();
    let here = put(&mut state, "Eltham Townsfolk", 1, 6, Region::Surface);
    let first = put(&mut state, "Bosk Troll", 1, 11, Region::Surface);
    let second = put(&mut state, "Wild Boars", 1, 16, Region::Surface);
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 6);
    assert!(!state.has_pending_response());
    assert_eq!(square(&state, wheel), 16, "player 0 rolls north: two steps");
    assert_eq!(unit(&state, here).damage, 0, "no strike where it was summoned");
    assert_eq!(unit(&state, first).damage, 2, "Hotwheel strikes with its 2 power");
    assert!(!alive(&state, second), "the Boars (2/2) die at the second location");
    assert_eq!(unit(&state, wheel).damage, 0, "a strike takes no retaliation");
}

#[test]
fn hotwheel_asks_which_unit_to_strike_when_several_share_a_location() {
    let mut state = realm();
    let a = put(&mut state, "Bosk Troll", 1, 11, Region::Surface);
    let b = put(&mut state, "Wild Boars", 1, 11, Region::Surface);
    let ally = put(&mut state, "Snow Leopard", 0, 11, Region::Surface);
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 6);
    assert_eq!(square(&state, wheel), 11, "stopped at the first location to choose");
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(a))) && offers.contains(&choose(Some(b))));
    assert!(offers.contains(&choose(Some(ally))), "another unit includes an ally");
    assert!(!offers.contains(&choose(Some(wheel))));
    act(&mut state, 0, choose(Some(b)));
    assert!(!alive(&state, b));
    assert_eq!(unit(&state, a).damage, 0);
    assert_eq!(square(&state, wheel), 16, "then the second step");
}

#[test]
fn hotwheel_resumes_automatic_genesis_after_site_entry() {
    let mut state = realm();
    state.sites[11] = Some(Site::played(card("Troll Bridge"), 1, 11));
    state.players[0].hand = vec![card("Wild Boars")];
    let prey = put(&mut state, "Wild Boars", 1, 16, Region::Surface);
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 6);
    assert_eq!(square(&state, wheel), 11);
    let reply = Action::discard(0);
    let before = actions(&state, 0);
    assert!(apply(&mut state, 1, reply).is_err());
    assert_eq!(actions(&state, 0), before);
    let mut replay = state.clone();
    act(&mut replay, 0, reply);
    act(&mut state, 0, Action::discard(0));
    assert_eq!(actions(&state, 0), actions(&replay, 0));
    assert!(apply(&mut state, 0, reply).is_err());
    assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == card("Wild Boars")).count(), 1);
    assert_eq!(square(&state, wheel), 16);
    assert!(!alive(&state, prey));
    assert!(actions(&state, 0).contains(&Action::EndTurn));
}

#[test]
fn hotwheel_finishes_its_summon_after_a_strike_deathrite_and_site_entry() {
    let mut state = realm();
    state.sites[16] = Some(Site::played(card("Blessed Well"), 1, 16));
    let pigs = put(&mut state, "Muddy Pigs", 1, 11, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 11, Region::Surface);
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 6);
    act(&mut state, 0, choose(Some(pigs)));
    assert!(!alive(&state, pigs));
    assert_eq!(square(&state, wheel), 16);
    assert!(actions(&state, 0).contains(&Action::EndTurn));
}

#[test]
fn hotwheel_stops_at_the_realms_edge_and_strikes_only_where_it_entered() {
    let mut state = realm();
    let edge = put(&mut state, "Wild Boars", 1, 16, Region::Surface);
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 11);
    assert_eq!(square(&state, wheel), 16, "only one square lies ahead");
    assert!(!alive(&state, edge));
    assert!(!state.has_pending_response());
}

#[test]
fn hotwheel_rolls_south_for_the_second_player() {
    let mut state = realm();
    state.sites[2].as_mut().unwrap().controller = 1;
    state.sites[16].as_mut().unwrap().controller = 1;
    pass_turn(&mut state);
    let prey = put(&mut state, "Wild Boars", 0, 6, Region::Surface);
    set_mana(&mut state, 1, 20);
    let wheel = cast_minion_anywhere(&mut state, 1, "Hotwheel", 16);
    assert_eq!(square(&state, wheel), 6);
    assert!(!alive(&state, prey));
}

#[test]
fn hotwheel_stops_when_a_step_is_blocked() {
    let mut state = realm();
    state.sites[11] = None;
    let wheel = cast_minion_anywhere(&mut state, 0, "Hotwheel", 6);
    assert_eq!(square(&state, wheel), 6, "the void ahead is not a legal step");
}

// --- Highland Falconer ---

fn found(card: SearchPick) -> Action {
    Action::ChooseFoundCard { card: Some(card) }
}

const FIND_NONE: Action = Action::ChooseFoundCard { card: None };

fn on_board(state: &GameState, name: &str) -> Vec<u16> {
    state.units.iter().filter(|u| u.card == card(name)).map(|u| u.id).collect()
}

#[test]
fn falconer_summons_a_cheap_airborne_beast_from_hand_here() {
    let mut state = realm();
    state.players[0].spellbook.clear();
    state.players[0].hand = vec![
        card("Highland Falconer"),
        card("Wild Boars"),
        card("Plumed Pegasus"),
        card("Cloud Spirit"),
        card("Ominous Owl"),
    ];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offers = actions(&state, 0);
    assert!(offers.contains(&found(SearchPick::Hand(3))), "the Owl: a Beast, Airborne, cost 1: {offers:?}");
    for (index, why) in [(0, "Wild Boars has no Airborne"), (1, "Plumed Pegasus costs 3"), (2, "Cloud Spirit is no Beast")] {
        assert!(!offers.contains(&found(SearchPick::Hand(index))), "{why}");
    }
    assert!(offers.contains(&FIND_NONE), "it is a may");
    act(&mut state, 0, found(SearchPick::Hand(3)));
    let owl = on_board(&state, "Ominous Owl");
    assert_eq!(owl.len(), 1);
    assert_eq!(square(&state, owl[0]), 6, "summoned here");
    assert_eq!(state.players[0].hand.len(), 3);
    assert!(!state.has_pending_response());
}

#[test]
fn falconer_searching_the_spellbook_takes_a_beast_and_shuffles() {
    let mut state = realm();
    let mut book = vec![card("Foot Soldier"); 12];
    book[4] = card("Blood Ravens");
    book[7] = card("Gyre Hippogriffs");
    book[9] = card("Vampire Bats");
    state.players[0].spellbook = book.clone().into();
    state.players[0].hand = vec![card("Highland Falconer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(actions(&state, 0).contains(&Action::SearchSpellbook));
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(_)) })));
    act(&mut state, 0, Action::SearchSpellbook);
    let offers = actions(&state, 0);
    assert!(offers.contains(&found(SearchPick::Spellbook(card("Blood Ravens")))) && offers.contains(&found(SearchPick::Spellbook(card("Vampire Bats")))));
    assert!(!offers.contains(&found(SearchPick::Spellbook(card("Gyre Hippogriffs")))), "Hippogriffs cost 4");
    assert!(!actions(&state, 0).contains(&Action::SearchSpellbook));
    act(&mut state, 0, found(SearchPick::Spellbook(card("Blood Ravens"))));
    let ravens = on_board(&state, "Blood Ravens");
    assert_eq!(ravens.len(), 1);
    assert_eq!(square(&state, ravens[0]), 6);
    assert_eq!(state.players[0].spellbook.len(), book.len() - 1);
    assert!(!state.has_pending_response());
}

#[test]
fn falconer_may_search_the_spellbook_and_find_nothing_or_decline() {
    let mut state = realm();
    state.players[0].hand = vec![card("Highland Falconer")];
    let mut declined = state.clone();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(actions(&state, 0).contains(&Action::SearchSpellbook), "search and find nothing, still shuffling");
    act(&mut state, 0, Action::SearchSpellbook);
    act(&mut state, 0, FIND_NONE);
    assert!(!state.has_pending_response());
    assert_eq!(on_board(&state, "Highland Falconer").len(), 1);
    act(&mut declined, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut declined, 0, FIND_NONE);
    assert!(!declined.has_pending_response());
}

#[test]
fn falconer_does_not_search_the_cemetery() {
    let mut state = realm();
    state.players[0].spellbook.clear();
    state.players[0].cemetery.push(card("Ominous Owl"));
    state.players[0].hand = vec![card("Highland Falconer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    assert!(!state.has_pending_response(), "nothing in hand or spellbook to find");
    assert!(on_board(&state, "Ominous Owl").is_empty());
}

// --- Brobdingnag Bullfrog ---

fn carried_by(state: &GameState, id: u16) -> Option<u16> {
    unit(state, id).carried_by
}

fn put_artifact(state: &mut GameState, name: &str, owner: u8, sq: u8, carried_by: Option<u16>) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    });
    id
}

fn artifact_row(state: &GameState, id: u16) -> Artifact {
    *state.artifacts.iter().find(|a| a.id == id).unwrap()
}

#[test]
fn bullfrog_swallows_the_only_other_minion_here_disabled() {
    let mut state = realm();
    let victim = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let bystander = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let frog = cast_minion(&mut state, 0, "Brobdingnag Bullfrog", 6);
    assert!(!state.has_pending_response(), "one candidate resolves unasked");
    assert_eq!(carried_by(&state, victim), Some(frog));
    assert!(unit(&state, victim).is_disabled());
    assert_eq!(carried_by(&state, bystander), None);
    assert_eq!(square(&state, victim), 6);
}

#[test]
fn bullfrog_asks_which_minion_to_swallow_and_may_take_an_ally() {
    let mut state = realm();
    let enemy = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    state.players[0].hand = vec![card("Brobdingnag Bullfrog")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(enemy))) && offers.contains(&choose(Some(ally))), "{offers:?}");
    assert!(!offers.contains(&choose(Some(avatar(&state, 0)))), "an Avatar is not a minion");
    act(&mut state, 0, choose(Some(ally)));
    let frog = state.units.iter().find(|u| u.card == card("Brobdingnag Bullfrog")).unwrap().id;
    assert_eq!(carried_by(&state, ally), Some(frog));
    assert_eq!(carried_by(&state, enemy), None);
}

#[test]
fn bullfrog_breaks_an_enemy_ward_before_swallowing_but_can_choose_a_warded_ally() {
    for (owner, prompt) in [(1, false), (1, true), (0, true)] {
        let mut state = realm();
        let victim = put(&mut state, "Foot Soldier", owner, 6, Region::Surface);
        unit_mut(&mut state, victim).ward = true;
        if prompt { put(&mut state, "Apprentice Wizard", 0, 6, Region::Surface); }
        let frog = cast_minion(&mut state, 0, "Brobdingnag Bullfrog", 6);
        if prompt {
            assert!(actions(&state, 0).contains(&choose(Some(victim))));
            act(&mut state, 0, choose(Some(victim)));
        }
        assert!(!state.has_pending_response());
        assert_eq!(carried_by(&state, victim), (owner == 0).then_some(frog));
        assert_eq!(unit(&state, victim).is_disabled(), owner == 0);
        assert!(!unit(&state, victim).ward);
    }
}

#[test]
fn bullfrog_swallows_nothing_when_alone_and_cannot_see_stealth() {
    let mut state = realm();
    let hidden = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    unit_mut(&mut state, hidden).stealth = true;
    let frog = cast_minion(&mut state, 0, "Brobdingnag Bullfrog", 6);
    assert!(!state.has_pending_response());
    assert_eq!(carried_by(&state, hidden), None, "a hidden minion cannot be targeted");
    assert!(unit(&state, frog).carried_by.is_none());
}

#[test]
fn bullfrog_cannot_drop_or_pick_up_and_the_belly_survives_silence() {
    let mut state = realm();
    let victim = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let frog = cast_minion(&mut state, 0, "Brobdingnag Bullfrog", 6);
    if state.has_pending_response() {
        act(&mut state, 0, choose(Some(victim)));
    }
    assert_eq!(carried_by(&state, victim), Some(frog));
    assert!(
        !actions(&state, 0).iter().any(|a| matches!(a, Action::DropCargo { unit_id, .. } | Action::PickUpCargo { unit_id, .. } if *unit_id == frog)),
        "no drop, no pick up"
    );
    unit_mut(&mut state, frog).silenced = true;
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(carried_by(&state, victim), Some(frog), "an ongoing effect outlives silence");
    assert!(unit(&state, victim).is_disabled());
    assert_eq!(carried_by(&state, other), None);
}

#[test]
fn bullfrog_belly_moves_with_the_frog_and_leaving_the_realm_frees_the_rider() {
    let mut state = realm();
    let victim = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let frog = cast_minion(&mut state, 0, "Brobdingnag Bullfrog", 6);
    assert_eq!(carried_by(&state, victim), Some(frog));
    sorcery_engine::effects::kill_minion(&mut state, frog);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(!alive(&state, frog));
    assert_eq!(carried_by(&state, victim), None);
    assert!(!unit(&state, victim).is_disabled());
}

// --- Hyperparasite ---

fn pick_up_unit(state: &GameState, carrier: u16, rider: u16) -> Action {
    Action::PickUpCargo { unit_id: carrier, artifacts: 0, units: 1 << state.unit_index(rider).unwrap() }
}

fn drop_unit(state: &GameState, carrier: u16, rider: u16) -> Action {
    Action::DropCargo { unit_id: carrier, artifacts: 0, units: 1 << state.unit_index(rider).unwrap() }
}

#[test]
fn hyperparasite_picks_up_one_minion_of_either_side_and_disables_it() {
    let mut state = realm();
    let para = put(&mut state, "Hyperparasite", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let offers = actions(&state, 0);
    assert!(offers.contains(&pick_up_unit(&state, para, enemy)), "{offers:?}");
    assert!(offers.contains(&pick_up_unit(&state, para, ally)));
    assert!(!offers.contains(&pick_up_unit(&state, para, far)), "other location");
    assert!(!offers.contains(&pick_up_unit(&state, para, avatar(&state, 0))), "not an Avatar");
    let both = Action::PickUpCargo { unit_id: para, artifacts: 0, units: (1 << state.unit_index(enemy).unwrap()) | (1 << state.unit_index(ally).unwrap()) };
    assert!(!offers.contains(&both), "a single minion only");
    let take = pick_up_unit(&state, para, enemy);
    act(&mut state, 0, take);
    assert_eq!(carried_by(&state, enemy), Some(para));
    assert!(unit(&state, enemy).is_disabled());
    assert!(!unit(&state, ally).is_disabled());
}

#[test]
fn hyperparasite_cannot_take_its_own_steps_while_carrying_but_can_drop_and_pick_again() {
    let mut state = realm();
    let para = put(&mut state, "Hyperparasite", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let moves = |state: &GameState| {
        actions(state, 0).iter().filter(|a| matches!(a, Action::MoveUnit { unit_id, .. } | Action::MoveByPath { unit_id, .. } if *unit_id == para)).count()
    };
    assert!(moves(&state) > 0, "free to move before carrying");
    let take = pick_up_unit(&state, para, enemy);
    act(&mut state, 0, take);
    assert_eq!(moves(&state), 0, "cannot move while carrying");
    assert!(state.unit_keywords(&unit(&state, para)).has(Keywords::IMMOBILE));
    assert!(actions(&state, 0).contains(&drop_unit(&state, para, enemy)), "may drop it");
    let release = drop_unit(&state, para, enemy);
    act(&mut state, 0, release);
    assert_eq!(carried_by(&state, enemy), None);
    assert!(!unit(&state, enemy).is_disabled(), "disabled only while carried");
    assert!(!actions(&state, 0).contains(&pick_up_unit(&state, para, enemy)), "one pick up per turn");
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(actions(&state, 0).contains(&pick_up_unit(&state, para, enemy)), "the same minion again");
    assert!(moves(&state) > 0);
}

#[test]
fn hyperparasite_silenced_releases_its_minion() {
    let mut state = realm();
    let para = put(&mut state, "Hyperparasite", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let take = pick_up_unit(&state, para, enemy);
    act(&mut state, 0, take);
    assert!(unit(&state, enemy).is_disabled());
    unit_mut(&mut state, para).silenced = true;
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(carried_by(&state, enemy), None);
    assert!(!unit(&state, enemy).is_disabled());
}

// --- Lord of Greed ---

#[test]
fn greed_snatches_an_artifact_from_anywhere_at_the_end_of_its_controllers_turn() {
    let mut state = realm();
    let greed = put(&mut state, "Lord of Greed", 0, 6, Region::Surface);
    let lone = put_artifact(&mut state, "Aquamarine Core", 1, 17, None);
    pass_turn_end_only(&mut state);
    let row = artifact_row(&state, lone);
    assert_eq!(row.carried_by, Some(greed), "taken into his hands from across the realm");
    assert_eq!((row.sq, row.region), (6, Region::Surface));
    assert_eq!(row.controller, 0);
}

#[test]
fn greed_takes_from_an_ally_and_a_stealthy_bearer_and_asks_when_several() {
    let mut state = realm();
    let greed = put(&mut state, "Lord of Greed", 0, 6, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let sneak = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    unit_mut(&mut state, sneak).stealth = true;
    let held = put_artifact(&mut state, "Aquamarine Core", 0, 7, Some(ally));
    let hidden = put_artifact(&mut state, "Amethyst Core", 1, 12, Some(sneak));
    pass_turn_end_only(&mut state);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(held))) && offers.contains(&choose(Some(hidden))), "{offers:?}");
    act(&mut state, 0, choose(Some(hidden)));
    assert_eq!(artifact_row(&state, hidden).carried_by, Some(greed), "no targeting, so Stealth does not protect it");
    assert_eq!(artifact_row(&state, held).carried_by, Some(ally));
}

#[test]
fn greed_must_snatch_but_does_nothing_with_only_its_own_artifacts_and_cannot_drop() {
    let mut state = realm();
    let greed = put(&mut state, "Lord of Greed", 0, 6, Region::Surface);
    let mine = put_artifact(&mut state, "Aquamarine Core", 0, 6, Some(greed));
    assert!(
        !actions(&state, 0).iter().any(|a| matches!(a, Action::Drop { unit_id, .. } | Action::DropArtifacts { unit_id, .. } | Action::DropCargo { unit_id, .. } if *unit_id == greed)),
        "can't drop artifacts"
    );
    pass_turn_end_only(&mut state);
    assert!(!state.has_pending_response());
    assert_eq!(artifact_row(&state, mine).carried_by, Some(greed));
}

#[test]
fn greed_does_not_snatch_at_the_end_of_the_opponents_turn() {
    let mut state = realm();
    let _greed = put(&mut state, "Lord of Greed", 1, 6, Region::Surface);
    let lone = put_artifact(&mut state, "Aquamarine Core", 0, 17, None);
    pass_turn_end_only(&mut state);
    assert_eq!(artifact_row(&state, lone).carried_by, None, "player 0's turn ends, Greed is player 1's");
}

#[test]
fn bullfrog_belly_resists_a_slide_that_would_carry_the_rider_away() {
    let mut state = realm();
    let frog = put(&mut state, "Brobdingnag Bullfrog", 0, 7, Region::Surface);
    let rider = put(&mut state, "Apprentice Wizard", 0, 7, Region::Surface);
    let free = put(&mut state, "Apprentice Wizard", 0, 8, Region::Surface);
    unit_mut(&mut state, rider).carried_by = Some(frog);
    state.players[0].hand = vec![card("Slide")];
    let caster = avatar(&state, 0);
    let cast = |target| Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: Some(target) };
    assert!(apply(&mut state.clone(), 0, cast(free)).is_ok(), "a free ally can be slid");
    let outcome = apply(&mut state, 0, cast(rider));
    let slid = outcome.is_ok()
        && actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseDirection { .. }));
    assert!(!slid, "no direction is offered for the swallowed minion");
    assert_eq!(square(&state, rider), 7);
    assert_eq!(carried_by(&state, rider), Some(frog));
}

// --- Lady Iseult ---

fn kill(state: &mut GameState, id: u16) {
    sorcery_engine::effects::kill_minion(state, id);
    sorcery_engine::engine::check_state_based(state);
}

fn hand_has(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].hand.contains(&card(name))
}

fn in_cemetery(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card(name))
}

#[test]
fn iseult_returns_a_nearby_dying_ally_to_hand_instead_of_the_cemetery() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Lady Iseult", 6);
    let ally = cast_minion(&mut state, 0, "Apprentice Wizard", 7);
    kill(&mut state, ally);
    assert!(!alive(&state, ally));
    assert!(hand_has(&state, 0, "Apprentice Wizard"));
    assert!(!in_cemetery(&state, 0, "Apprentice Wizard"));
}

#[test]
fn iseult_covers_an_ally_sharing_her_location_and_one_killed_by_damage() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Lady Iseult", 6);
    let ally = cast_minion(&mut state, 0, "Apprentice Wizard", 6);
    unit_mut(&mut state, ally).damage = 5;
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(!alive(&state, ally));
    assert!(hand_has(&state, 0, "Apprentice Wizard"));
    assert!(!in_cemetery(&state, 0, "Apprentice Wizard"));
}

#[test]
fn iseult_ignores_far_allies_enemies_herself_and_avatars() {
    let mut state = realm();
    let lady = cast_minion(&mut state, 0, "Lady Iseult", 6);
    let far = cast_minion(&mut state, 0, "Apprentice Wizard", 18);
    let enemy = put(&mut state, "Apprentice Wizard", 1, 7, Region::Surface);
    kill(&mut state, far);
    kill(&mut state, enemy);
    assert!(in_cemetery(&state, 0, "Apprentice Wizard"), "too far to be nearby");
    assert!(!hand_has(&state, 0, "Apprentice Wizard") && !hand_has(&state, 1, "Apprentice Wizard"));
    kill(&mut state, lady);
    assert!(in_cemetery(&state, 0, "Lady Iseult"), "she only protects others");
    assert!(!hand_has(&state, 0, "Lady Iseult"));
}

#[test]
fn iseult_silenced_protects_nobody() {
    let mut state = realm();
    let lady = cast_minion(&mut state, 0, "Lady Iseult", 6);
    unit_mut(&mut state, lady).silenced = true;
    let ally = cast_minion(&mut state, 0, "Apprentice Wizard", 7);
    kill(&mut state, ally);
    assert!(in_cemetery(&state, 0, "Apprentice Wizard"));
    assert!(!hand_has(&state, 0, "Apprentice Wizard"));
}

#[test]
fn iseult_cannot_save_a_sacrificed_ally() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Lady Iseult", 6);
    let victim = cast_minion(&mut state, 0, "Apprentice Wizard", 7);
    state.players[0].hand = vec![card("Cauldron Crones")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
    act(&mut state, 0, choose(Some(victim)));
    assert!(!alive(&state, victim));
    assert!(in_cemetery(&state, 0, "Apprentice Wizard"), "sacrifice supersedes the replacement");
    assert!(!hand_has(&state, 0, "Apprentice Wizard"));
}

// --- Asmodeus ---

fn ability(state: &GameState, id: u16) -> Vec<Action> {
    actions(state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == id))
        .collect()
}

fn asmodeus_action(id: u16) -> Action {
    Action::ActivateAbility { source_id: id, ability: Activation::BreakStealth }
}

#[test]
fn asmodeus_breaks_stealth_to_destroy_everything_else_here_including_the_site() {
    let mut state = realm();
    let asmodeus = put(&mut state, "Asmodeus", 0, 6, Region::Surface);
    assert!(unit(&state, asmodeus).stealth, "enters with a Stealth mark");
    let enemy = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    let ally = put(&mut state, "Apprentice Wizard", 0, 6, Region::Surface);
    let neighbour = put(&mut state, "Apprentice Wizard", 1, 7, Region::Surface);
    let floor = put_artifact(&mut state, "Aquamarine Core", 1, 6, None);
    let held = put_artifact(&mut state, "Amethyst Core", 1, 6, Some(enemy));
    let elsewhere = put_artifact(&mut state, "Amethyst Core", 1, 7, None);
    assert_eq!(ability(&state, asmodeus).len(), 1);
    act(&mut state, 0, asmodeus_action(asmodeus));
    assert!(alive(&state, asmodeus), "the rest, not himself");
    assert!(!unit(&state, asmodeus).stealth, "the Stealth mark is the cost");
    for id in [enemy, ally] {
        assert!(!alive(&state, id));
    }
    assert!(alive(&state, neighbour), "only this location");
    assert!(alive(&state, avatar(&state, 0)) && alive(&state, avatar(&state, 1)));
    let left: Vec<u16> = state.artifacts.iter().map(|a| a.id).collect();
    assert_eq!(left, vec![elsewhere], "{floor} and {held} are destroyed");
    assert!(state.sites[6].is_some_and(|site| site.is_rubble), "the site becomes rubble");
    assert!(ability(&state, asmodeus).is_empty(), "no mark, no ability");
}

#[test]
fn asmodeus_needs_a_stealth_mark_and_is_not_offered_after_losing_it() {
    let mut state = realm();
    let asmodeus = put(&mut state, "Asmodeus", 0, 6, Region::Surface);
    unit_mut(&mut state, asmodeus).stealth = false;
    assert!(ability(&state, asmodeus).is_empty());
    assert!(apply(&mut state, 0, asmodeus_action(asmodeus)).is_err());
}

#[test]
fn asmodeus_cannot_destroy_a_warded_minion_the_ward_breaks_instead() {
    let mut state = realm();
    let asmodeus = put(&mut state, "Asmodeus", 0, 6, Region::Surface);
    let warded = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    unit_mut(&mut state, warded).ward = true;
    act(&mut state, 0, asmodeus_action(asmodeus));
    assert!(alive(&state, warded));
    assert!(!unit(&state, warded).ward);
}

// --- Far East Assassin ---

fn throw(assassin: u16, artifact_id: u16, target_id: u16) -> Action {
    Action::ActivateAbility {
        source_id: assassin,
        ability: Activation::ThrowArtifact { artifact_id, target_id },
    }
}

#[test]
fn assassin_throws_a_carried_artifact_at_an_adjacent_unit_for_its_cost() {
    let mut state = realm();
    let assassin = put(&mut state, "Far East Assassin", 0, 6, Region::Surface);
    let target = put(&mut state, "Ten-tonne Slug", 1, 7, Region::Surface);
    let artifact = put_artifact(&mut state, "All-terrain Vestments", 0, 6, Some(assassin));
    let offers = ability(&state, assassin);
    let unrelated = put_artifact(&mut state, "Aquamarine Core", 0, 6, None);
    state.artifacts.swap(0, 1);
    assert!(state.apply(0, throw(assassin, unrelated, target)).is_err());
    assert!(!unit(&state, assassin).tapped);
    assert_eq!(unit(&state, target).damage, 0);
    assert!(offers.contains(&throw(assassin, artifact, target)), "{offers:?}");
    act(&mut state, 0, throw(assassin, artifact, target));
    assert_eq!(unit(&state, target).damage, 3, "damage equals the artifact's mana cost");
    let row = artifact_row(&state, artifact);
    assert_eq!(row.carried_by, None);
    assert_eq!((row.sq, row.region), (7, Region::Surface), "it lands at the target's location");
    assert!(unit(&state, assassin).tapped);
    assert!(!unit(&state, assassin).stealth, "an activated ability breaks Stealth");
    assert!(ability(&state, assassin).is_empty(), "tapped");
}

#[test]
fn assassin_needs_a_carried_artifact_and_an_adjacent_target() {
    let mut state = realm();
    let assassin = put(&mut state, "Far East Assassin", 0, 6, Region::Surface);
    let near = put(&mut state, "Ten-tonne Slug", 1, 7, Region::Surface);
    let far = put(&mut state, "Ten-tonne Slug", 1, 8, Region::Surface);
    let same = put(&mut state, "Ten-tonne Slug", 1, 6, Region::Surface);
    assert!(ability(&state, assassin).is_empty(), "nothing to throw");
    put_artifact(&mut state, "Aquamarine Core", 0, 6, Some(assassin));
    let targets: Vec<u16> = ability(&state, assassin)
        .iter()
        .filter_map(|a| match a { Action::ActivateAbility { ability: Activation::ThrowArtifact { target_id, .. }, .. } => Some(*target_id), _ => None })
        .collect();
    assert!(targets.contains(&near) && targets.contains(&same), "{targets:?}");
    assert!(!targets.contains(&far), "two squares away");
    assert!(!targets.contains(&assassin), "not itself");
}

#[test]
fn assassin_may_pick_up_the_thrown_artifact_again_where_it_landed() {
    let mut state = realm();
    let assassin = put(&mut state, "Far East Assassin", 0, 6, Region::Surface);
    let target = put(&mut state, "Ten-tonne Slug", 1, 6, Region::Surface);
    let artifact = put_artifact(&mut state, "Aquamarine Core", 0, 6, Some(assassin));
    act(&mut state, 0, throw(assassin, artifact, target));
    assert_eq!(unit(&state, target).damage, 1);
    assert_eq!(artifact_row(&state, artifact).carried_by, None, "uncontrolled in the target's location");
    let pickups = actions(&state, 0).into_iter().filter(|a| matches!(a, Action::PickUp { unit_id, artifact_id } if *unit_id == assassin && *artifact_id == artifact) || matches!(a, Action::PickUpCargo { unit_id, .. } | Action::PickUpArtifacts { unit_id, .. } if *unit_id == assassin)).count();
    assert!(pickups > 0, "the Assassin shares the location, so it may pick the artifact up");
}

// --- Ghost Ship ---

fn haunt(owner: u8, index: usize) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) }
}

/// A Ghost Ship in the void at square 12, with Spirits in both cemeteries.
fn ghost_realm() -> (GameState, u16) {
    let mut state = realm();
    state.sites[12] = None;
    let ship = put(&mut state, "Ghost Ship", 0, 12, Region::Void);
    state.players[0].cemetery.push(card("Cloud Spirit"));
    state.players[1].cemetery.push(card("Apprentice Wizard"));
    state.players[1].cemetery.push(card("Cloud Spirit"));
    (state, ship)
}

fn sail(ship: u16, sq: u8) -> Action {
    Action::MoveUnit { unit_id: ship, dest: surface(sq) }
}

#[test]
fn ghost_ship_entering_a_site_from_the_void_summons_a_spirit_from_either_cemetery() {
    let (mut state, ship) = ghost_realm();
    act(&mut state, 0, sail(ship, 11));
    assert!(state.has_pending_response());
    let offers = actions(&state, 0);
    assert!(offers.contains(&haunt(0, 0)) && offers.contains(&haunt(1, 1)), "{offers:?}");
    assert!(!offers.contains(&haunt(1, 0)), "a Wizard is not a Spirit");
    assert!(offers.contains(&Action::ChooseCemeteryCard { card: None }), "it is a may");
    act(&mut state, 0, haunt(1, 1));
    let spirit = state.units.iter().find(|u| u.card == card("Cloud Spirit")).expect("the Spirit entered");
    assert_eq!((spirit.sq, spirit.region), (11, Region::Surface), "to the Ship's location");
    assert_eq!(spirit.controller, 0, "you control a Spirit from the opponent's cemetery");
    assert_eq!(spirit.owner, 1);
    assert!(state.players[1].cemetery.contains(&card("Apprentice Wizard")));
    assert!(!state.players[1].cemetery.contains(&card("Cloud Spirit")));
    assert_eq!(state.players[0].cemetery.len(), 1);
    assert!(!state.has_pending_response());
}

#[test]
fn ghost_ship_may_decline() {
    let (mut state, ship) = ghost_realm();
    act(&mut state, 0, sail(ship, 11));
    act(&mut state, 0, Action::ChooseCemeteryCard { card: None });
    assert!(!state.has_pending_response());
    assert!(state.units.iter().all(|u| u.card != card("Cloud Spirit")));
    assert_eq!(state.players[0].cemetery.len() + state.players[1].cemetery.len(), 3);
}

#[test]
fn ghost_ship_does_nothing_without_a_spirit_or_between_sites() {
    let (mut empty, ship) = ghost_realm();
    empty.players[0].cemetery.clear();
    empty.players[1].cemetery.clear();
    act(&mut empty, 0, sail(ship, 11));
    assert!(!empty.has_pending_response(), "no Spirit to summon");

    let (mut sites, _) = ghost_realm();
    let sea = put(&mut sites, "Ghost Ship", 0, 6, Region::Surface);
    act(&mut sites, 0, sail(sea, 7));
    assert!(!sites.has_pending_response(), "a surface move between sites is not entering from the void");
}

// --- Lord of Destruction ---

fn enemy_site(state: &mut GameState, sq: u8) {
    state.sites[usize::from(sq)].as_mut().unwrap().controller = 1;
}

#[test]
fn destruction_destroys_the_site_it_strikes_and_every_other_minion_there() {
    let mut state = realm();
    enemy_site(&mut state, 7);
    let lord = put(&mut state, "Lord of Destruction", 0, 7, Region::Surface);
    let ally = put(&mut state, "Apprentice Wizard", 0, 7, Region::Surface);
    let tapped = put(&mut state, "Apprentice Wizard", 1, 7, Region::Surface);
    unit_mut(&mut state, tapped).tapped = true;
    let bystander = put(&mut state, "Apprentice Wizard", 1, 8, Region::Surface);
    act(&mut state, 0, Action::AttackSite { attacker_id: lord, sq: 7 });
    act(&mut state, 1, Action::Defend { units: 0 });
    assert!(!state.has_pending_response());
    assert!(alive(&state, lord), "not itself");
    assert!(!alive(&state, ally) && !alive(&state, tapped), "other minions there, either side");
    assert!(alive(&state, bystander));
    assert!(alive(&state, avatar(&state, 0)));
    assert!(state.sites[7].is_some_and(|site| site.is_rubble), "the struck site is destroyed");
}

#[test]
fn another_attacker_striking_the_same_site_only_damages_it() {
    let mut state = realm();
    enemy_site(&mut state, 7);
    let soldier = put(&mut state, "Amazon Warriors", 0, 7, Region::Surface);
    let ally = put(&mut state, "Apprentice Wizard", 0, 7, Region::Surface);
    act(&mut state, 0, Action::AttackSite { attacker_id: soldier, sq: 7 });
    assert!(alive(&state, ally));
    assert!(state.sites[7].is_some_and(|site| !site.is_rubble));
}

// --- Bridge Troll ---

#[test]
fn troll_drains_an_attackers_remaining_mana_and_pays_it_out_next_turn() {
    let mut state = realm();
    let troll = put(&mut state, "Bridge Troll", 1, 7, Region::Surface);
    let raider = put(&mut state, "Amazon Warriors", 0, 7, Region::Surface);
    let mut control = state.clone();
    set_mana(&mut state, 0, 9);
    act(&mut state, 0, Action::AttackUnit { attacker_id: raider, target_id: troll });
    assert_eq!(state.available_mana(0), 0, "all of their remaining mana is spent");
    pass_turn_end_only(&mut state);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    pass_turn_end_only(&mut control);
    act(&mut control, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.available_mana(1), control.available_mana(1) + 9, "given to the Troll's controller next turn");
    pass_turn_end_only(&mut state);
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    pass_turn_end_only(&mut state);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    pass_turn_end_only(&mut control);
    act(&mut control, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    pass_turn_end_only(&mut control);
    act(&mut control, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.available_mana(1), control.available_mana(1), "only the one turn");
}

#[test]
fn troll_ignores_attacks_on_other_units() {
    let mut state = realm();
    let troll = put(&mut state, "Bridge Troll", 0, 7, Region::Surface);
    let other = put(&mut state, "Amazon Warriors", 1, 9, Region::Surface);
    let attacker = put(&mut state, "Amazon Warriors", 0, 9, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: other });
    let _ = troll;
    assert!(state.available_mana(0) > 0, "attacking a different unit costs nothing");
}

#[test]
fn troll_silenced_does_not_drain() {
    let mut state = realm();
    let troll = put(&mut state, "Bridge Troll", 1, 7, Region::Surface);
    unit_mut(&mut state, troll).silenced = true;
    let raider = put(&mut state, "Amazon Warriors", 0, 7, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: raider, target_id: troll });
    assert!(state.available_mana(0) > 0);
}

// --- Aino ---

fn edge_dest(sq: u8) -> Action {
    Action::ChooseDestination { dest: surface(sq) }
}

#[test]
fn aino_may_step_across_the_top_edge_at_end_of_turn_and_gains_stealth() {
    let mut state = realm();
    let aino = put(&mut state, "Aino", 0, 1, Region::Surface);
    assert!(!unit(&state, aino).stealth);
    pass_turn_end_only(&mut state);
    assert!(state.has_pending_response());
    let offers = actions(&state, 0);
    assert!(offers.contains(&edge_dest(16)) && offers.contains(&choose(None)), "{offers:?}");
    act(&mut state, 0, edge_dest(16));
    assert_eq!(square(&state, aino), 16, "the bottom of the same column");
    assert!(unit(&state, aino).stealth);
    assert!(!state.has_pending_response());
}

#[test]
fn aino_steps_up_from_the_bottom_edge_and_may_decline() {
    let mut state = realm();
    let aino = put(&mut state, "Aino", 0, 17, Region::Surface);
    let mut declined = state.clone();
    pass_turn_end_only(&mut state);
    assert!(actions(&state, 0).contains(&edge_dest(2)));
    act(&mut state, 0, edge_dest(2));
    assert_eq!(square(&state, aino), 2);
    pass_turn_end_only(&mut declined);
    act(&mut declined, 0, choose(None));
    assert_eq!(square(&declined, aino), 17);
    assert!(!unit(&declined, aino).stealth);
}

#[test]
fn aino_off_the_edges_has_no_step_and_one_with_stealth_may_still_step() {
    let mut inner = realm();
    put(&mut inner, "Aino", 0, 7, Region::Surface);
    pass_turn_end_only(&mut inner);
    assert!(!inner.has_pending_response(), "not on the top or bottom row");

    let mut hidden = realm();
    let aino = put(&mut hidden, "Aino", 0, 3, Region::Surface);
    unit_mut(&mut hidden, aino).stealth = true;
    pass_turn_end_only(&mut hidden);
    assert!(actions(&hidden, 0).contains(&edge_dest(18)), "already having Stealth does not matter");
}

#[test]
fn aino_only_acts_at_the_end_of_her_controllers_turn() {
    let mut state = realm();
    put(&mut state, "Aino", 1, 1, Region::Surface);
    pass_turn_end_only(&mut state);
    assert!(!state.has_pending_response());
}

// --- Gargantula ---


fn free(freer: u16, prisoner: u16) -> Action {
    Action::ActivateAbility { source_id: freer, ability: Activation::FreeCaptive { unit_id: prisoner, restraint: Restraint::Cocoon } }
}

#[test]
fn gargantula_drags_an_adjacent_minion_here_and_wraps_it_in_a_cocoon() {
    let mut state = realm();
    let enemy = put(&mut state, "Amazon Warriors", 1, 7, Region::Surface);
    let far = put(&mut state, "Amazon Warriors", 1, 8, Region::Surface);
    state.players[0].hand = vec![card("Gargantula")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(enemy))), "{offers:?}");
    assert!(!offers.contains(&choose(Some(far))), "two squares away");
    assert!(!offers.contains(&choose(Some(avatar(&state, 1)))), "an Avatar is not a minion");
    assert!(offers.contains(&choose(None)), "it is a may");
    act(&mut state, 0, choose(Some(enemy)));
    assert_eq!(square(&state, enemy), 6, "dragged to Gargantula");
    assert!(unit(&state, enemy).is_disabled(), "disabled in the cocoon");
    assert!(!unit(&state, far).is_disabled());
}

#[test]
fn gargantula_chooses_a_stealthed_minion_without_targeting_it() {
    let mut state = realm();
    let hidden = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    unit_mut(&mut state, hidden).stealth = true;
    unit_mut(&mut state, hidden).ward = true;
    cast_minion(&mut state, 0, "Gargantula", 6);
    assert!(actions(&state, 0).contains(&choose(Some(hidden))));
    act(&mut state, 0, choose(Some(hidden)));
    assert_eq!(square(&state, hidden), 6);
    assert!(unit(&state, hidden).is_disabled());
    assert!(!unit(&state, hidden).ward, "disabling removes the mark");
}

#[test]
fn gargantula_cocoons_a_minion_already_here_and_may_decline() {
    let mut state = realm();
    let enemy = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    state.players[0].hand = vec![card("Gargantula")];
    let mut declined = state.clone();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, choose(Some(enemy)));
    assert!(unit(&state, enemy).is_disabled());
    act(&mut declined, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut declined, 0, choose(None));
    assert!(!unit(&declined, enemy).is_disabled());
}

#[test]
fn gargantula_cannot_cocoon_a_minion_that_forced_movement_cannot_drag() {
    let mut state = realm();
    let dreig = put(&mut state, "Talamh Dreig", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Gargantula")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    act(&mut state, 0, choose(Some(dreig)));
    assert_eq!(square(&state, dreig), 7, "it stays put");
    assert!(!unit(&state, dreig).is_disabled(), "not dragged here, so not wrapped");
}

#[test]
fn freeing_a_captive_never_commits_a_blind_atlas_play() {
    use sorcery_engine::session::{Choice, Session, SpecialChoice};
    let mut state = realm();
    let prisoner = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    let rescuer = cast_minion(&mut state, 0, "Gargantula", 6);
    act(&mut state, 0, choose(Some(prisoner)));
    state.players[0].atlas.push(card("Valley"));
    let mut session = Session::from_study_state(state);
    let viewer = 0u8.try_into().unwrap();
    let decision = session.decision(viewer).unwrap();
    assert!(decision.observation().players[0].revealed_atlas_top.is_none());
    assert!(!decision.special_choices().iter().any(|option| {
        matches!(option, SpecialChoice::CommitAtlas { source } if *source == rescuer)
    }));
    let choice = decision.observation().visible_choices.iter()
        .position(|&action| action == free(rescuer, prisoner)).unwrap();
    session.submit(viewer, &decision, Choice::Visible(choice)).unwrap();
    assert!(!unit(session.state(), prisoner).is_disabled());
    assert!(session.observe(viewer).players[0].revealed_atlas_top.is_none());
    assert_eq!(session.state().players[0].atlas.last(), Some(&card("Valley")));
}

#[test]
fn a_unit_at_the_cocoon_taps_to_free_it() {
    let mut state = realm();
    let enemy = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    let spider = cast_minion(&mut state, 0, "Gargantula", 6);
    act(&mut state, 0, choose(Some(enemy)));
    let offers = actions(&state, 0);
    assert!(offers.contains(&free(spider, enemy)), "{offers:?}");
    let elsewhere = put(&mut state, "Apprentice Wizard", 0, 8, Region::Surface);
    assert!(!actions(&state, 0).contains(&free(elsewhere, enemy)), "only a unit at its location");
    act(&mut state, 0, free(spider, enemy));
    assert!(unit(&state, spider).tapped);
    assert!(!unit(&state, enemy).is_disabled(), "freed");
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::FreeCaptive { .. }, .. })));
}

// --- Balor of the Evil Eye ---


fn gaze(balor: u16, direction: sorcery_engine::grid::CardinalDirection) -> Action {
    Action::ActivateAbility { source_id: balor, ability: Activation::Aim(direction) }
}

use sorcery_engine::grid::CardinalDirection::{East, West};

fn hurt(state: &GameState, id: u16) -> i16 {
    unit(state, id).damage
}

#[test]
fn balor_hits_one_unit_at_each_other_location_in_a_direction() {
    let mut state = realm();
    let balor = put(&mut state, "Balor of the Evil Eye", 0, 6, Region::Surface);
    let near = put(&mut state, "Amazon Warriors", 1, 7, Region::Surface);
    let ally = put(&mut state, "Amazon Warriors", 0, 8, Region::Surface);
    let below = put(&mut state, "Khamaseen Mummy", 1, 8, Region::Underground);
    let behind = put(&mut state, "Amazon Warriors", 1, 5, Region::Surface);
    let same = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
    assert!(actions(&state, 0).contains(&gaze(balor, East)));
    act(&mut state, 0, gaze(balor, East));
    assert!(!state.has_pending_response(), "one unit at each location, so nothing to choose");
    assert_eq!(hurt(&state, near), 2);
    assert_eq!(hurt(&state, ally), 2, "allies are hit too");
    assert_eq!(hurt(&state, below), 2, "the underground is a separate location in the line");
    assert_eq!(hurt(&state, behind), 0, "the wrong direction");
    assert_eq!(hurt(&state, same), 0, "its own location is not another location");
    assert_eq!(hurt(&state, balor), 0);
}

#[test]
fn balor_asks_which_unit_to_hit_where_several_share_a_location() {
    let mut state = realm();
    let balor = put(&mut state, "Balor of the Evil Eye", 0, 6, Region::Surface);
    let first = put(&mut state, "Amazon Warriors", 1, 9, Region::Surface);
    let second = put(&mut state, "Amazon Warriors", 1, 9, Region::Surface);
    let lone = put(&mut state, "Amazon Warriors", 1, 7, Region::Surface);
    act(&mut state, 0, gaze(balor, East));
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(first))) && offers.contains(&choose(Some(second))), "{offers:?}");
    assert!(!offers.contains(&choose(Some(lone))), "the lone unit was settled already");
    act(&mut state, 0, choose(Some(second)));
    assert_eq!((hurt(&state, first), hurt(&state, second), hurt(&state, lone)), (0, 2, 2));
    assert!(!state.has_pending_response());
}

#[test]
fn balor_acts_once_per_turn_and_only_toward_units() {
    let mut state = realm();
    let balor = put(&mut state, "Balor of the Evil Eye", 0, 6, Region::Surface);
    put(&mut state, "Amazon Warriors", 1, 5, Region::Surface);
    let offers = actions(&state, 0);
    assert!(offers.contains(&gaze(balor, West)));
    assert!(!offers.contains(&gaze(balor, East)), "no unit that way");
    act(&mut state, 0, gaze(balor, West));
    assert!(ability(&state, balor).is_empty(), "once on your turn");
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(!ability(&state, balor).is_empty(), "ready again on the next turn");
}

#[test]
fn hosted_search_results_hide_spellbook_order_and_duplicate_positions() {
    use sorcery_engine::ecs::observation::observe_for_policy;
    let mut expected = None;
    for order in [
        ["Ominous Owl", "Wild Boars", "Vampire Bats", "Ominous Owl"],
        ["Vampire Bats", "Ominous Owl", "Vampire Bats", "Wild Boars"],
    ] {
        let mut state = realm();
        state.players[0].spellbook = order.map(card).to_vec().into();
        state.players[0].hand = vec![card("Highland Falconer")];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
        let registry = StaticScriptRegistry::build();
        let view = |state: &GameState, player: u8| observe_for_policy(state, player.try_into().unwrap(), &registry).visible_choices;
        assert_eq!(view(&state, 0), [Action::SearchSpellbook, FIND_NONE]);
        act(&mut state, 0, Action::SearchSpellbook);
        let choices = view(&state, 0);
        assert_eq!(choices.len(), 3);
        assert!(choices.contains(&found(SearchPick::Spellbook(card("Ominous Owl")))));
        assert!(choices.contains(&found(SearchPick::Spellbook(card("Vampire Bats")))));
        assert!(view(&state, 1).is_empty());
        assert_eq!(expected.get_or_insert_with(|| choices.clone()), &choices);
        assert_eq!(choices, actions(&state, 0));
    }
}

#[test]
fn spirit_summons_validate_the_cemetery_and_pay_once_on_acceptance() {
    for mana in [1, 2] {
        let (mut state, ship) = ghost_realm();
        state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 1, 5));
        set_mana(&mut state, 0, mana);
        act(&mut state, 0, sail(ship, 11));
        if mana < 2 {
            assert!(!state.has_pending_response());
            assert!(apply(&mut state, 0, haunt(1, 1)).is_err());
            continue;
        }
        let mut decline = state.clone();
        act(&mut decline, 0, Action::ChooseCemeteryCard { card: None });
        assert_eq!(decline.available_mana(0), mana);
        for invalid in [haunt(0, 1), haunt(1, 0), haunt(2, 0), haunt(1, usize::MAX)] {
            assert!(apply(&mut state, 0, invalid).is_err());
            assert_eq!(state.available_mana(0), mana);
        }
        act(&mut state, 0, haunt(1, 1));
        assert_eq!(state.available_mana(0), 0);
        assert_eq!(state.players[1].cemetery.as_slice(), [card("Apprentice Wizard")]);
    }
}
