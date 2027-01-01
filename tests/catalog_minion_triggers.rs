use sorcery_engine::session::Player;
use sorcery_engine::engine::HandChoice;
use sorcery_engine::engine::{Activation, UnitEffect};
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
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

/// Answer pending prompts with their first offer until `player`'s main phase.
fn advance_to(state: &mut GameState, player: u8) {
    while state.active_player != player || state.phase != Phase::Main {
        let chooser = state.action_player();
        let next = actions(state, chooser)[0];
        act(state, chooser, next);
    }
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

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

/// Damage taken, which an Avatar tracks as lost life.
fn hurt(state: &GameState, id: u16) -> i16 {
    let unit = unit(state, id);
    if unit.is_avatar { unit.max_life() - unit.life } else { unit.damage }
}

fn can_end_turn(state: &GameState, player: u8) -> bool {
    actions(state, player).contains(&Action::EndTurn)
}

fn attacks(state: &GameState, player: u8, attacker: u16) -> Vec<Action> {
    actions(state, player)
        .into_iter()
        .filter(|action| {
            matches!(
                action,
                Action::AttackUnit { attacker_id, .. } | Action::AttackUnitAt { attacker_id, .. }
                    | Action::AttackSite { attacker_id, .. } | Action::MoveAndAttack { attacker_id, .. }
                    if *attacker_id == attacker
            )
        })
        .collect()
}

// --- Genesis ---

#[test]
fn vile_imp_may_deal_two_damage_to_a_visible_adjacent_unit() {
    let mut state = realm();
    let toads = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    let ally = put(&mut state, "Gloam Toads", 0, 5, Region::Surface);
    let far = put(&mut state, "Gloam Toads", 1, 13, Region::Surface);
    let hidden = put(&mut state, "Moss Troll", 1, 11, Region::Surface);
    assert!(unit(&state, hidden).stealth);
    let imp = cast_minion(&mut state, 0, "Vile Imp", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(toads))) && offers.contains(&choose(Some(ally))));
    assert!(offers.contains(&choose(None)), "the damage is optional");
    assert!(!offers.contains(&choose(Some(far))), "not adjacent");
    assert!(!offers.contains(&choose(Some(hidden))), "Stealth blocks targeting");
    assert!(!offers.contains(&choose(Some(imp))), "the Imp is not its own target");
    act(&mut state, 0, choose(Some(toads)));
    assert_eq!(unit(&state, toads).damage, 2);
    assert_eq!(unit(&state, ally).damage, 0);
    assert!(!state.has_pending_response());
}

#[test]
fn vile_imp_can_decline_and_does_nothing_without_a_target() {
    let mut state = realm();
    let toads = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    cast_minion(&mut state, 0, "Vile Imp", 6);
    act(&mut state, 0, choose(None));
    assert_eq!(unit(&state, toads).damage, 0);
    assert!(!state.has_pending_response());

    let mut lonely = realm();
    cast_minion(&mut lonely, 0, "Vile Imp", 6);
    assert!(!lonely.has_pending_response(), "no unit to offer, so no choice");
}

#[test]
fn dreadwing_strikes_its_controllers_avatar_unless_a_card_is_discarded() {
    let mut state = realm();
    state.players[0].hand.extend([card("Valley"), card("Foot Soldier")]);
    let dreadwing = cast_minion(&mut state, 0, "Dreadwing", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&Action::discard(0)));
    assert!(offers.contains(&Action::discard(1)));
    let decline = Action::ChooseHandCard { choice: HandChoice::DeclineDiscard };
    assert!(offers.contains(&decline));
    assert!(!offers.contains(&choose(None)));
    assert!(apply(&mut state, 0, Action::discard(usize::MAX)).is_err());
    assert_eq!(state.pending_choice_source(Player::P0, decline), Some(card("Dreadwing")));
    let mut discard = state.clone();
    act(&mut discard, 0, Action::discard(1));
    assert_eq!(hurt(&discard, discard.players[0].avatar_unit_id), 0);
    assert_eq!(discard.players[0].hand.len(), 1);
    assert!(discard.players[0].cemetery.contains(&card("Foot Soldier")));

    // The Dreadwing is not at the Avatar's location, and still strikes.
    act(&mut state, 0, decline);
    assert_eq!(hurt(&state, state.players[0].avatar_unit_id), 4);
    assert!(alive(&state, dreadwing));
}

#[test]
fn dreadwing_with_an_empty_hand_strikes_without_asking() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Dreadwing", 6);
    assert_eq!(hurt(&state, state.players[0].avatar_unit_id), 4);
    assert!(!state.has_pending_response());
}

#[test]
fn archangel_gabriel_gives_another_allied_minion_a_private_spell() {
    let mut state = realm();
    let ally = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 0, 11, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.players[0].spellbook.push(card("Lava Elemental"));
    let hand_before = state.players[0].hand.len();
    let gabriel = cast_minion(&mut state, 0, "Archangel Gabriel", 6);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id: gabriel });
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(ally))) && offers.contains(&choose(Some(other))));
    assert!(!offers.contains(&choose(Some(enemy))) && !offers.contains(&choose(Some(gabriel))));
    let avatar = state.players[0].avatar_unit_id;
    assert!(!offers.contains(&choose(Some(avatar))), "an Avatar is not a minion");
    act(&mut state, 0, choose(Some(other)));
    assert_eq!(state.private_spell_at(other, 0, 0), Some(card("Lava Elemental")));
    assert_eq!(state.private_spell_at(ally, 0, 0), None);
    assert_eq!(state.players[0].hand.len(), hand_before, "only they can cast it");
}

#[test]
fn printed_entry_keywords_compete_with_genesis() {
    for name in [
        "Archangel Gabriel", "Archangel Michael", "Archangel Raphael", "Archangel Samael",
        "Kingswood Poachers", "Morgana le Fay", "Shameless Squire", "Sir Yvain",
    ] {
        let mut state = realm();
        put(&mut state, "Frog", 1, 7, Region::Surface);
        put(&mut state, "Frog", 0, 8, Region::Surface);
        let unit_id = cast_minion(&mut state, 0, name, 6);
        let entrant = unit(&state, unit_id);
        assert!(!entrant.ward && !entrant.stealth && state.artifacts.is_empty(), "{name}");
        let offers = actions(&state, 0);
        assert!(offers.contains(&Action::OrderGenesis { unit_id }), "{name}");
        assert!(offers.contains(&Action::OrderEntryKeyword { unit_id }), "{name}");
        assert_eq!(offers.len(), 2, "{name}");
        assert!(actions(&state, 1).is_empty());
        act(&mut state, 0, Action::OrderEntryKeyword { unit_id });
        let entrant = unit(&state, unit_id);
        match name {
            "Kingswood Poachers" | "Morgana le Fay" => assert!(entrant.stealth),
            "Shameless Squire" | "Sir Yvain" => {
                assert_eq!(state.artifacts.len(), 1);
                assert_eq!(state.artifacts[0].carried_by, Some(unit_id));
            }
            _ => assert!(entrant.ward),
        }
    }
}

#[test]
fn archangel_michael_finishes_genesis_after_a_bridge_choice() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 1, 7));
    state.players[0].hand = vec![card("Wild Boars")];
    let michael = cast_minion(&mut state, 0, "Archangel Michael", 6);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id: michael });
    act(&mut state, 0, Action::ChooseUnitStep { unit_id: michael, dest: surface(7) });
    act(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert_eq!(unit(&state, michael).sq, 7);
    assert!(!unit(&state, michael).ward, "the bridge consumed Michael's Ward");
    assert_eq!(unit(&state, michael).damage, 0);
    assert!(actions(&state, 0).contains(&Action::EndTurn));
}

#[test]
fn michael_can_take_the_bridge_strike_before_gaining_ward() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 1, 7));
    state.players[0].hand = vec![card("Wild Boars")];
    let unit_id = cast_minion(&mut state, 0, "Archangel Michael", 6);
    act(&mut state, 0, Action::OrderGenesis { unit_id });
    act(&mut state, 0, Action::ChooseUnitStep { unit_id, dest: surface(7) });
    assert!(!unit(&state, unit_id).ward);
    act(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert_eq!(unit(&state, unit_id).damage, 3);
    assert!(unit(&state, unit_id).ward);
    assert!(!state.has_pending_response());
}

#[test]
fn michael_can_step_out_of_range_of_the_pale_worm_before_gaining_ward() {
    for genesis_first in [false, true] {
        let mut state = realm();
        put(&mut state, "Order of the Pale Worm", 1, 5, Region::Surface);
        let unit_id = cast_minion(&mut state, 0, "Archangel Michael", 6);
        assert!(!unit(&state, unit_id).ward);
        let first = if genesis_first {
            Action::OrderGenesis { unit_id }
        } else {
            Action::OrderEntryKeyword { unit_id }
        };
        act(&mut state, 0, first);
        act(&mut state, 0, Action::ChooseUnitStep { unit_id, dest: surface(7) });
        assert_eq!(unit(&state, unit_id).ward, genesis_first);
    }
}

#[test]
fn michael_keeps_a_declared_ward_trigger_when_his_step_silences_him() {
    let mut state = realm();
    put(&mut state, "Sisters of Silence", 1, 8, Region::Surface);
    let unit_id = cast_minion(&mut state, 0, "Archangel Michael", 6);
    act(&mut state, 0, Action::OrderGenesis { unit_id });
    act(&mut state, 0, Action::ChooseUnitStep { unit_id, dest: surface(7) });
    assert!(unit(&state, unit_id).silenced);
    assert!(unit(&state, unit_id).ward);
}

#[test]
fn archangel_michael_steps_then_strikes_every_enemy_at_his_new_location() {
    let mut state = realm();
    let first = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let friend = put(&mut state, "Gloam Toads", 0, 7, Region::Surface);
    let left_behind = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let elsewhere = put(&mut state, "Foot Soldier", 1, 11, Region::Surface);
    let michael = cast_minion(&mut state, 0, "Archangel Michael", 6);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id: michael });
    let steps: Vec<u8> = actions(&state, 0)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseUnitStep { unit_id, dest } if unit_id == michael => Some(dest.sq),
            _ => None,
        })
        .collect();
    assert!(steps.contains(&7) && steps.contains(&5) && steps.contains(&1) && steps.contains(&11));
    assert!(!steps.contains(&6), "a step changes location");
    act(&mut state, 0, Action::ChooseUnitStep { unit_id: michael, dest: surface(7) });
    assert_eq!(unit(&state, michael).sq, 7);
    assert_eq!(unit(&state, first).damage, 4, "struck for Michael's power");
    assert!(!alive(&state, second));
    assert_eq!(unit(&state, friend).damage, 0, "allies are not enemies");
    assert!(alive(&state, left_behind) && alive(&state, elsewhere));
    assert_eq!(unit(&state, left_behind).damage, 0);
}

#[test]
fn archangel_michael_with_no_legal_step_still_strikes_where_he_stands() {
    let mut state = realm();
    for sq in [1, 3, 6, 7, 8] {
        state.sites[sq] = None;
    }
    let enemy = put(&mut state, "Gloam Toads", 1, 2, Region::Surface);
    let michael = cast_minion(&mut state, 0, "Archangel Michael", 2);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id: michael });
    assert!(!state.has_pending_response(), "no step to declare");
    assert_eq!(unit(&state, michael).sq, 2);
    assert_eq!(unit(&state, enemy).damage, 4);
}

#[test]
fn archangel_raphael_strikes_or_wards_a_nearby_avatar() {
    let mut state = realm();
    let own = state.players[0].avatar_unit_id;
    let enemy_avatar = state.players[1].avatar_unit_id;
    unit_mut(&mut state, enemy_avatar).sq = 7;
    let raphael = cast_minion(&mut state, 0, "Archangel Raphael", 6);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id: raphael });
    let strike = |unit_id| Action::ChooseUnitEffect { unit_id, effect: UnitEffect::Strike };
    let grant = |unit_id| Action::ChooseUnitEffect { unit_id, effect: UnitEffect::GrantWard };
    let offers = actions(&state, 0);
    for avatar in [own, enemy_avatar] {
        assert!(offers.contains(&strike(avatar)) && offers.contains(&grant(avatar)));
        assert_eq!(state.pending_choice_source(Player::P0, grant(avatar)), Some(card("Archangel Raphael")));
        assert_eq!(state.pending_choice_source(Player::P1, strike(avatar)), None);
    }
    assert_eq!(state.pending_choice_source(Player::P0, strike(raphael)), None);
    let invalid = Action::activate(enemy_avatar, Activation::Printed { slot: 0, target_sq: None, target_unit: None });
    assert!(apply(&mut state, 0, invalid).is_err());
    assert_eq!(actions(&state, 0), offers);
    let registry = StaticScriptRegistry::build();
    let policy = |seat: u8| sorcery_engine::ecs::observation::observe_for_policy(
        &state, seat.try_into().unwrap(), &registry,
    ).visible_choices;
    assert_eq!(policy(0), offers);
    assert!(policy(1).is_empty());
    let mut ward = state.clone();
    act(&mut ward, 0, grant(own));
    assert!(unit(&ward, own).ward);
    assert_eq!(hurt(&ward, own), 0);
    act(&mut state, 0, strike(enemy_avatar));
    assert_eq!(state.pending_choice_source(Player::P0, strike(enemy_avatar)), None);
    assert_eq!(hurt(&state, enemy_avatar), 4);
    assert!(alive(&state, raphael));
}

#[test]
fn archangel_raphael_ignores_avatars_that_are_not_nearby() {
    let mut apart = realm();
    let unit_id = cast_minion(&mut apart, 0, "Archangel Raphael", 17);
    act(&mut apart, 0, Action::OrderGenesis { unit_id });
    assert!(!apart.has_pending_response(), "both Avatars are two or more steps away");

    let mut close = realm();
    let far = close.players[1].avatar_unit_id;
    let unit_id = cast_minion(&mut close, 0, "Archangel Raphael", 18);
    act(&mut close, 0, Action::OrderGenesis { unit_id });
    let offers = actions(&close, 0);
    assert!(offers.iter().any(|a| matches!(a, Action::ChooseUnitEffect { unit_id, .. } if *unit_id == far)));
}

#[test]
fn miracle_workers_return_only_a_minion_that_died_this_turn() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Ogre Goons"));
    let victim = put(&mut state, "Castle Servants", 0, 5, Region::Surface);
    kill_unit_id(&mut state, victim);
    settle(&mut state);
    let cemetery = &state.players[0].cemetery;
    let servants = cemetery.iter().position(|&c| c == card("Castle Servants")).unwrap();
    let ogre = cemetery.iter().position(|&c| c == card("Ogre Goons")).unwrap();
    cast_minion(&mut state, 0, "Miracle Workers", 6);
    let offers = actions(&state, 0);
    let pick = |index: usize| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) };
    assert!(offers.contains(&pick(servants)));
    assert!(!offers.contains(&pick(ogre)), "it died on an earlier turn");
    assert!(offers.contains(&Action::ChooseCemeteryCard { card: None }), "the return is optional");
    let mut decline = state.clone();
    act(&mut decline, 0, Action::ChooseCemeteryCard { card: None });
    assert!(decline.players[0].cemetery.contains(&card("Castle Servants")));
    act(&mut state, 0, pick(servants));
    assert!(state.players[0].hand.contains(&card("Castle Servants")));
    assert!(!state.players[0].cemetery.contains(&card("Castle Servants")));
}

#[test]
fn miracle_workers_without_a_minion_that_died_this_turn_resolve_without_a_choice() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Ogre Goons"));
    cast_minion(&mut state, 0, "Miracle Workers", 6);
    assert!(!state.has_pending_response());
}

#[test]
fn carrion_beetles_banish_three_cards_from_one_chosen_cemetery() {
    let mut state = realm();
    state.players[0].cemetery.extend([card("Valley"), card("Spire"), card("Stream"), card("Zap!"), card("Lava Elemental")]);
    state.players[1].cemetery.extend([card("Ogre Goons"), card("Foot Soldier")]);
    cast_minion(&mut state, 0, "Carrion Beetles", 6);
    let pile = |owner: u8| Action::ChoosePlayer { player: owner };
    let offers = actions(&state, 0);
    assert!(offers.contains(&pile(0)) && offers.contains(&pile(1)));

    let mut small = state.clone();
    act(&mut small, 0, pile(1));
    assert!(small.players[1].cemetery.is_empty(), "a cemetery of three or fewer is banished whole");
    assert_eq!(small.players[1].banished.len(), 2);
    assert_eq!(small.players[0].cemetery.len(), 5);

    act(&mut state, 0, pile(0));
    let pick = |index: u16| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: usize::from(index) }) };
    for index in [4, 0] {
        assert!(actions(&state, 0).contains(&pick(index)));
        act(&mut state, 0, pick(index));
    }
    // Three cards are left, so the rest follow.
    act(&mut state, 0, pick(0));
    assert_eq!(state.players[0].cemetery.len(), 2);
    assert_eq!(state.players[0].banished.len(), 3);
    assert_eq!(state.players[1].cemetery.len(), 2, "only one cemetery is touched");
    assert!(!state.has_pending_response());
}

/// "One cemetery" can be an empty one, so the player may leave the cards where they are.
#[test]
fn carrion_beetles_can_name_an_empty_cemetery() {
    let mut state = realm();
    state.players[0].cemetery.extend([card("Valley"), card("Spire")]);
    cast_minion(&mut state, 0, "Carrion Beetles", 6);
    act(&mut state, 0, Action::ChoosePlayer { player: 1 });
    assert_eq!(state.players[0].cemetery.len(), 2);
    assert!(!state.has_pending_response());

    let mut empty = realm();
    cast_minion(&mut empty, 0, "Carrion Beetles", 6);
    assert!(!empty.has_pending_response(), "nothing to choose between 2 empty cemeteries");
}

fn cemetery_pick(owner: u8, index: u16) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: usize::from(index) }) }
}

#[test]
fn redmane_hyena_banishes_up_to_three_cards_and_becomes_a_demon_with_two_more_power_if_any_is_one() {
    let demon = card("Vile Imp");
    let mut state = realm();
    state.players[0].cemetery.extend([card("Valley"), demon]);
    state.players[1].cemetery.extend([card("Foot Soldier"), card("Ogre Goons")]);
    cast_minion(&mut state, 0, "Redmane Hyena", 6);
    let hyena = state.units.iter().find(|u| u.card == card("Redmane Hyena")).unwrap().id;
    let before = state.unit_attack(&unit(&state, hyena));
    assert!(!state.treats_as_evil(&unit(&state, hyena), 1));
    assert!(actions(&state, 0).contains(&cemetery_pick(1, 1)), "either cemetery is offered");
    assert!(actions(&state, 0).contains(&Action::ChooseCemeteryCard { card: None }), "up to three, so stopping is allowed");
    act(&mut state, 0, cemetery_pick(0, 1));
    act(&mut state, 0, cemetery_pick(1, 0));
    assert!(state.has_pending_response(), "a third card may still be banished");
    act(&mut state, 0, Action::ChooseCemeteryCard { card: None });
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].banished.len(), 1);
    assert_eq!(state.players[1].banished.len(), 1);
    let now = unit(&state, hyena);
    assert!(state.treats_as_evil(&now, 1), "a Demon is Evil");
    assert_eq!(state.unit_attack(&now), before + 2);
}

#[test]
fn redmane_hyena_stays_a_beast_when_no_banished_card_is_a_demon() {
    let mut state = realm();
    state.players[1].cemetery.extend([card("Foot Soldier"), card("Ogre Goons"), card("Valley"), card("Spire")]);
    cast_minion(&mut state, 0, "Redmane Hyena", 6);
    let hyena = state.units.iter().find(|u| u.card == card("Redmane Hyena")).unwrap().id;
    let before = state.unit_attack(&unit(&state, hyena));
    for _ in 0..3 {
        act(&mut state, 0, cemetery_pick(1, 0));
    }
    assert!(!state.has_pending_response(), "three cards end the Genesis");
    assert_eq!(state.players[1].banished.len(), 3);
    assert!(!state.treats_as_evil(&unit(&state, hyena), 1));
    assert_eq!(state.unit_attack(&unit(&state, hyena)), before);
}

#[test]
fn redmane_hyena_with_empty_cemeteries_resolves_without_a_choice() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Redmane Hyena", 6);
    assert!(!state.has_pending_response());
}

#[test]
fn xeraphine_konrul_banishes_two_of_three_chosen_dead_minions_and_returns_the_third_at_end_of_turn() {
    let mut state = realm();
    put(&mut state, "Xeraphine Konrul", 0, 6, Region::Surface);
    state.players[0].cemetery.extend([card("Foot Soldier"), card("Valley"), card("Ogre Goons"), card("Gloam Toads")]);
    let hand = state.players[0].hand.len();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.has_pending_response());
    let offers = actions(&state, 0);
    assert!(!offers.contains(&cemetery_pick(0, 1)), "a site is not a dead minion");
    assert!(offers.contains(&cemetery_pick(0, 0)) && offers.contains(&Action::ChooseCemeteryCard { card: None }));

    let mut declined = state.clone();
    act(&mut declined, 0, Action::ChooseCemeteryCard { card: None });
    assert_eq!(declined.players[0].cemetery.len(), 4);
    assert_eq!(declined.players[0].hand.len(), hand);

    for index in [0, 2, 3] {
        act(&mut state, 0, cemetery_pick(0, index));
    }
    let offers = actions(&state, 0);
    assert!(offers.contains(&cemetery_pick(0, 2)));
    assert!(!offers.contains(&cemetery_pick(0, 1)) && !offers.contains(&Action::ChooseCemeteryCard { card: None }), "only the three chosen minions may return");
    act(&mut state, 0, cemetery_pick(0, 2));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Valley")]);
    assert_eq!(state.players[0].banished.len(), 2);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert_eq!(state.players[0].hand.last(), Some(&card("Ogre Goons")));
}

#[test]
fn xeraphine_konrul_needs_three_dead_minions() {
    let mut state = realm();
    put(&mut state, "Xeraphine Konrul", 0, 6, Region::Surface);
    state.players[0].cemetery.extend([card("Foot Soldier"), card("Valley"), card("Ogre Goons")]);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].cemetery.len(), 3);
}

// --- Deathrite ---

#[test]
fn estranged_loner_may_summon_horrible_hybrids_from_the_collection_when_it_dies() {
    let mut state = realm();
    state.players[0].collection.push(card("Horrible Hybrids"));
    let loner = put(&mut state, "Estranged Loner", 0, 6, Region::Surface);
    kill_unit_id(&mut state, loner);
    settle(&mut state);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(loner))) && offers.contains(&choose(None)));
    let mut decline = state.clone();
    act(&mut decline, 0, choose(None));
    assert!(decline.units.iter().all(|u| u.card != card("Horrible Hybrids")));
    assert_eq!(decline.players[0].collection.len(), 1);

    act(&mut state, 0, choose(Some(loner)));
    let hybrids = state.units.iter().find(|u| u.card == card("Horrible Hybrids")).unwrap();
    assert_eq!((hybrids.sq, hybrids.region, hybrids.controller), (6, Region::Surface, 0));
    assert!(state.players[0].collection.is_empty());
    assert!(!alive(&state, loner));
}

#[test]
fn estranged_loner_with_no_hybrids_in_the_collection_dies_quietly() {
    let mut state = realm();
    let loner = put(&mut state, "Estranged Loner", 0, 6, Region::Surface);
    kill_unit_id(&mut state, loner);
    settle(&mut state);
    assert!(!state.has_pending_response());
    assert!(!alive(&state, loner));
}

/// Fills the spellbook so the next cards drawn are `top`, first one on top.
fn stack_spellbook(state: &mut GameState, player: usize, top: &[&str]) {
    state.players[player].spellbook = (0..4).map(|_| card("Bone Spear")).collect();
    for name in top.iter().rev() {
        state.players[player].spellbook.push(card(name));
    }
}

#[test]
fn squeakers_reveal_five_spells_and_summon_every_pigs_of_the_sounder_among_them() {
    let mut state = realm();
    let squeakers = put(&mut state, "Squeakers", 0, 6, Region::Surface);
    stack_spellbook(&mut state, 0, &["Pigs of the Sounder", "Bone Spear", "Pigs of the Sounder", "Bone Spear", "Pigs of the Sounder", "Pigs of the Sounder"]);
    kill_unit_id(&mut state, squeakers);
    settle(&mut state);
    let pigs: Vec<_> = state.units.iter().filter(|u| u.card == card("Pigs of the Sounder")).collect();
    assert_eq!(pigs.len(), 3, "the sixth spell is not revealed");
    assert!(pigs.iter().all(|u| (u.sq, u.region, u.controller) == (6, Region::Surface, 0)));
    let book = &state.players[0].spellbook;
    assert_eq!(book.len(), 10 - 3, "the rest return to the spellbook");
    assert_eq!(book.last(), Some(&card("Pigs of the Sounder")), "the unrevealed sixth spell is the new top");
    assert!(book[..3].iter().all(|&c| c == card("Bone Spear")), "revealed spells that are not summoned sit at the bottom");
}

#[test]
fn squeakers_with_no_pigs_among_the_revealed_spells_summon_nothing() {
    let mut state = realm();
    let squeakers = put(&mut state, "Squeakers", 0, 6, Region::Surface);
    let before = state.players[0].spellbook.len();
    kill_unit_id(&mut state, squeakers);
    settle(&mut state);
    assert!(state.units.iter().all(|u| u.card != card("Pigs of the Sounder")));
    assert_eq!(state.players[0].spellbook.len(), before);
    assert!(!state.has_pending_response());
}

#[test]
fn pigs_of_the_sounder_summon_every_grand_old_boar_among_the_next_five_spells() {
    let mut state = realm();
    let pigs = put(&mut state, "Pigs of the Sounder", 0, 6, Region::Surface);
    stack_spellbook(&mut state, 0, &["Grand Old Boar", "Pigs of the Sounder", "Grand Old Boar", "Bone Spear", "Bone Spear"]);
    kill_unit_id(&mut state, pigs);
    settle(&mut state);
    let boars = state.units.iter().filter(|u| u.card == card("Grand Old Boar") && u.sq == 6).count();
    assert_eq!(boars, 2);
    assert_eq!(state.players[0].spellbook.iter().filter(|&&c| c == card("Pigs of the Sounder")).count(), 1, "another Pigs is not a Boar");
}

#[test]
fn squeakers_summon_pigs_whose_own_deathrite_then_summons_boars() {
    let mut state = realm();
    let squeakers = put(&mut state, "Squeakers", 0, 6, Region::Surface);
    stack_spellbook(&mut state, 0, &["Pigs of the Sounder", "Bone Spear", "Bone Spear", "Bone Spear", "Bone Spear", "Grand Old Boar", "Grand Old Boar"]);
    kill_unit_id(&mut state, squeakers);
    settle(&mut state);
    let pigs = state.units.iter().find(|u| u.card == card("Pigs of the Sounder")).unwrap().id;
    kill_unit_id(&mut state, pigs);
    settle(&mut state);
    assert!(state.units.iter().all(|u| u.card != card("Pigs of the Sounder")));
    assert_eq!(state.units.iter().filter(|u| u.card == card("Grand Old Boar") && u.sq == 6).count(), 2);
}

#[test]
fn the_green_knight_strikes_a_chosen_nearby_enemy_when_it_dies() {
    let mut state = realm();
    let knight = put(&mut state, "The Green Knight", 0, 6, Region::Surface);
    let near = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    let also = put(&mut state, "Gloam Toads", 1, 12, Region::Surface);
    let far = put(&mut state, "Gloam Toads", 1, 9, Region::Surface);
    let ally = put(&mut state, "Gloam Toads", 0, 5, Region::Surface);
    kill_unit_id(&mut state, knight);
    settle(&mut state);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(near))) && offers.contains(&choose(Some(also))));
    assert!(!offers.contains(&choose(Some(far))) && !offers.contains(&choose(Some(ally))));
    assert!(!offers.contains(&choose(None)), "the strike is mandatory");
    act(&mut state, 0, choose(Some(also)));
    assert_eq!(unit(&state, also).damage, 3);
    assert_eq!(unit(&state, near).damage, 0);
    assert!(!alive(&state, knight));
}

// --- Forced attacks ---

fn moves(state: &GameState, player: u8, unit_id: u16) -> Vec<Loc> {
    actions(state, player)
        .into_iter()
        .filter_map(|action| match action {
            Action::MoveUnit { unit_id: id, dest } if id == unit_id => Some(dest),
            _ => None,
        })
        .collect()
}

#[test]
fn tvinnax_berserker_must_attack_when_he_can_and_may_end_the_turn_when_he_cannot() {
    let mut state = realm();
    let tvinnax = put(&mut state, "Tvinnax Berserker", 0, 6, Region::Surface);
    assert!(can_end_turn(&state, 0), "nothing in reach");
    assert!(moves(&state, 0, tvinnax).len() > 1, "free to move while there is nothing to attack");
    let victim = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    assert!(!can_end_turn(&state, 0), "he must attack the unit he can reach");
    assert_eq!(moves(&state, 0, tvinnax), vec![surface(7)], "the only move left reaches the victim");
    // Tapped, he cannot attack, so the obligation lapses.
    unit_mut(&mut state, tvinnax).tapped = true;
    assert!(can_end_turn(&state, 0));
    assert_eq!(unit(&state, victim).damage, 0);
}

#[test]
fn tvinnax_berserker_attacks_what_he_shares_a_location_with_instead_of_walking_away() {
    let mut state = realm();
    let tvinnax = put(&mut state, "Tvinnax Berserker", 0, 6, Region::Surface);
    let victim = put(&mut state, "Gloam Toads", 1, 6, Region::Surface);
    assert!(moves(&state, 0, tvinnax).is_empty());
    assert!(!can_end_turn(&state, 0));
    assert_eq!(attacks(&state, 0, tvinnax), vec![Action::AttackUnit { attacker_id: tvinnax, target_id: victim }]);
    act(&mut state, 0, Action::AttackUnit { attacker_id: tvinnax, target_id: victim });
    while state.has_pending_response() {
        let chooser = state.action_player();
        let next = actions(&state, chooser)[0];
        act(&mut state, chooser, next);
    }
    assert!(unit(&state, victim).damage > 0);
    assert!(can_end_turn(&state, 0), "the attack is spent");
}

#[test]
fn tvinnax_berserker_cannot_decline_the_attack_after_moving() {
    let mut state = realm();
    let tvinnax = put(&mut state, "Tvinnax Berserker", 0, 6, Region::Surface);
    let victim = put(&mut state, "Gloam Toads", 1, 7, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: tvinnax, dest: surface(7) });
    let offers = actions(&state, 0);
    let attack = Action::ChooseMoveAttack { attacker_id: tvinnax, target: Some(sorcery_engine::engine::AttackTarget::Unit(victim)) };
    assert!(offers.contains(&attack));
    assert!(
        !offers.contains(&Action::ChooseMoveAttack { attacker_id: tvinnax, target: None }),
        "he must attack"
    );
}

#[test]
fn the_green_knight_forces_enemy_minions_that_can_attack_him_to_do_so() {
    let mut state = realm();
    let knight = put(&mut state, "The Green Knight", 0, 7, Region::Surface);
    let bait = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    advance_to(&mut state, 1);
    assert!(
        !attacks(&state, 1, enemy).iter().any(|a| matches!(a, Action::AttackUnit { target_id, .. } if *target_id == bait)),
        "the soldier may not attack the minion it shares a location with"
    );
    assert_eq!(moves(&state, 1, enemy), vec![surface(7)], "he can only walk to the Green Knight");
    assert!(!can_end_turn(&state, 1));
    act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: surface(7) });
    let offers = actions(&state, 1);
    assert!(offers.contains(&Action::ChooseMoveAttack {
        attacker_id: enemy,
        target: Some(sorcery_engine::engine::AttackTarget::Unit(knight)),
    }));
    assert!(!offers.contains(&Action::ChooseMoveAttack { attacker_id: enemy, target: None }));
}

#[test]
fn the_green_knight_does_not_bind_a_minion_that_cannot_attack_him() {
    let mut state = realm();
    put(&mut state, "The Green Knight", 0, 7, Region::Surface);
    let tapped = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    advance_to(&mut state, 1);
    assert!(!can_end_turn(&state, 1), "the ready soldier is bound");
    unit_mut(&mut state, tapped).tapped = true;
    assert!(can_end_turn(&state, 1));
    let far = put(&mut state, "Foot Soldier", 1, 17, Region::Surface);
    assert!(moves(&state, 1, far).len() > 1, "out of reach of the Knight, a minion is free");
}

// Codex, Mandatory Actions: "You must resolve mandatory actions during your main phase before doing
// anything else." With more than 1, the player picks which comes first.
#[test]
fn attacks_on_the_green_knight_come_before_anything_else() {
    let mut state = realm();
    put(&mut state, "The Green Knight", 0, 7, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    advance_to(&mut state, 1);
    for soldier in [first, second] {
        let offers = actions(&state, 1);
        assert!(offers.contains(&Action::MoveUnit { unit_id: soldier, dest: surface(7) }));
        assert!(offers.iter().all(|a| matches!(a, Action::MoveUnit { .. })), "{offers:?}");
        act(&mut state, 1, Action::MoveUnit { unit_id: soldier, dest: surface(7) });
        while state.has_pending_response() || state.action_player() != 1 {
            let chooser = state.action_player();
            let next = actions(&state, chooser)[0];
            act(&mut state, chooser, next);
        }
    }
    assert!(can_end_turn(&state, 1));
}

// --- Abilities from hand ---

#[test]
fn sir_gareth_transforms_an_allied_mortal_from_hand_with_air_and_water_thresholds() {
    let mut state = realm();
    let soldier = put(&mut state, "Castle Servants", 0, 6, Region::Surface);
    let beast = put(&mut state, "Sewer Rats", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Castle Servants", 1, 8, Region::Surface);
    state.players[0].hand.push(card("Sir Gareth"));
    let ability = |id: u16| Action::ActivateAbility {
        source_id: id,
        ability: Activation::TransformFromHand { hand_idx: 0 },
    };
    let offers = actions(&state, 0);
    assert!(offers.contains(&ability(soldier)));
    assert!(!offers.contains(&ability(beast)) && !offers.contains(&ability(enemy)));
    let mana = state.available_mana(0);
    act(&mut state, 0, ability(soldier));
    assert_eq!(unit(&state, soldier).card, card("Sir Gareth"));
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.available_mana(0), mana, "revealing costs no mana");
}

#[test]
fn sir_gareth_needs_both_air_and_water_thresholds() {
    let mut state = realm();
    put(&mut state, "Castle Servants", 0, 6, Region::Surface);
    state.players[0].hand.push(card("Sir Gareth"));
    for (sq, site) in state.sites.iter_mut().enumerate() {
        if sq % 4 == 3 {
            *site = None;
        }
    }
    assert!(state.thresholds_of(0).water == 0 && state.thresholds_of(0).air > 0);
    assert!(!actions(&state, 0).iter().any(
        |a| matches!(a, Action::ActivateAbility { ability: Activation::TransformFromHand { .. }, .. })
    ));
}

// --- Printed keywords ---

#[test]
fn printed_keywords_of_the_batch() {
    let mut state = realm();
    let mut at = 0u8;
    let mut check = |state: &mut GameState, name: &str, keywords: u32| {
        let id = put(state, name, 0, 5 + at % 14, Region::Surface);
        at += 1;
        let unit = unit(state, id);
        assert!(state.unit_keywords(&unit).has(keywords), "{name}");
    };
    check(&mut state, "Clamor of Harpies", Keywords::AIRBORNE);
    check(&mut state, "Dreadwing", Keywords::AIRBORNE);
    check(&mut state, "Archangel Gabriel", Keywords::AIRBORNE | Keywords::WARD);
    check(&mut state, "Archangel Michael", Keywords::AIRBORNE | Keywords::WARD);
    check(&mut state, "Archangel Raphael", Keywords::AIRBORNE | Keywords::WARD);
    check(&mut state, "Xeraphine Konrul", Keywords::AIRBORNE);
    check(&mut state, "Gloam Toads", Keywords::IMMOBILE);
    check(&mut state, "Frog (Blue)", Keywords::SUBMERGE);
    check(&mut state, "Frog (Green)", Keywords::SUBMERGE);
    check(&mut state, "Frog (Red)", Keywords::SUBMERGE);
    check(&mut state, "Carrion Beetles", Keywords::BURROWING);
}

#[test]
fn workers_track_the_copy_that_actually_died_across_intervening_banishments() {
    let mut state = realm();
    let servants = card("Castle Servants");
    state.players[0].cemetery.extend([card("Zap!"), servants]);
    let victim = put(&mut state, "Castle Servants", 0, 5, Region::Surface);
    kill_unit_id(&mut state, victim);
    settle(&mut state);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Zap!"), servants, servants]);
    for (removed, eligible) in [(0, true), (2, false)] {
        let mut branch = state.clone();
        cast_minion(&mut branch, 0, "Redmane Hyena", 7);
        act(&mut branch, 0, cemetery_pick(0, removed));
        act(&mut branch, 0, Action::ChooseCemeteryCard { card: None });
        cast_minion(&mut branch, 0, "Miracle Workers", 6);
        assert_eq!(branch.has_pending_response(), eligible);
        if eligible {
            assert!(!actions(&branch, 0).contains(&cemetery_pick(0, 0)));
            act(&mut branch, 0, cemetery_pick(0, 1));
            assert_eq!(branch.players[0].cemetery.as_slice(), [servants]);
            assert_eq!(branch.players[0].hand, [servants]);
        }
    }
}

#[test]
fn workers_in_a_swapped_pile_return_the_card_to_its_physical_owner() {
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Mismanaged Mortuary"), 0, 8));
    let victim = put(&mut state, "Castle Servants", 1, 5, Region::Surface);
    kill_unit_id(&mut state, victim);
    settle(&mut state);
    cast_minion(&mut state, 0, "Miracle Workers", 6);
    act(&mut state, 0, cemetery_pick(1, 0));
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.players[1].hand, [card("Castle Servants")]);
}

#[test]
fn end_turn_choice_uses_the_controlled_cemetery_and_banishes_from_that_pile() {
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Mismanaged Mortuary"), 0, 8));
    put(&mut state, "Xeraphine Konrul", 0, 6, Region::Surface);
    state.players[1].cemetery.extend([card("Foot Soldier"), card("Valley"), card("Ogre Goons"), card("Gloam Toads")]);
    act(&mut state, 0, Action::EndTurn);
    for index in [3, 0, 2, 2] {
        act(&mut state, 0, cemetery_pick(1, index));
    }
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Valley")]);
    assert_eq!(state.players[1].hand, [card("Ogre Goons")]);
    assert_eq!(state.players[1].banished, [card("Gloam Toads"), card("Foot Soldier")]);
    assert!(state.players[0].hand.is_empty());
}

#[test]
fn a_single_optional_access_payment_covers_every_card_of_a_minion_trigger() {
    for (name, cost) in [("Carrion Beetles", 1), ("Redmane Hyena", 2)] {
        for pay in [true, false] {
            let mut state = realm();
            state.sites[8] = Some(Site::played(card("Bureau of Occult Control"), 0, 8));
            state.players[1].cemetery.extend([card("Zap!"); 3]);
            let mana = state.available_mana(0);
            cast_minion(&mut state, 0, name, 6);
            act(&mut state, 0, Action::ChoosePayment { pay });
            if pay && cost == 1 {
                act(&mut state, 0, Action::ChoosePlayer { player: 1 });
            }
            if pay && cost == 2 {
                for _ in 0..3 {
                    act(&mut state, 0, cemetery_pick(1, 0));
                }
            }
            assert_eq!(state.available_mana(0), mana - cost - 2 * u16::from(pay));
            assert_eq!(state.players[1].banished.len(), if pay { 3 } else { 0 });
            assert!(!state.has_pending_response());
        }
    }
}
