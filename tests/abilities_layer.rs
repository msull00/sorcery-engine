use sorcery_engine::abilities_layer::{GrantDuration, cards, grant_abilities, has_source, minion_types};
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format, CemeteryCard, Activation};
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

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn pass_turn(state: &mut GameState) {
    act(state, state.active_player, Action::EndTurn);
    act(state, state.active_player, Action::DrawChoice { deck: DeckChoice::Spellbook });
}


fn ignis_hand(state: &mut GameState) -> usize {
    state.players[0].hand.push(card("Flame Strike"));
    state.players[0].hand.len() - 1
}

fn ignis_action(source_id: u16, hand_idx: usize, target_sq: u8) -> Action {
    Action::ActivateAbility { source_id, ability: Activation::DiscardAt { hand_idx, sq: target_sq } }
}

#[test]
fn a_unit_with_no_grant_has_only_its_own_card() {
    let mut state = realm();
    let id = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let u = unit(&state, id);
    assert_eq!(cards(&state, &u).as_slice(), &[card("Foot Soldier")]);
    assert!(has_source(&state, &u, card("Foot Soldier")));
    assert!(!has_source(&state, &u, card("Ignis Rex")));
}

#[test]
fn a_borrowed_activated_ability_is_offered_and_resolves_for_the_borrower() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let victim = put(&mut state, "Bosk Troll", 1, 2, Region::Surface);
    let hand_idx = ignis_hand(&mut state);
    let action = ignis_action(soldier, hand_idx, 2);
    assert!(!actions(&state, 0).contains(&action), "no grant, no ability");
    grant_abilities(&mut state, soldier, card("Ignis Rex"), GrantDuration::ThisTurn);
    assert!(actions(&state, 0).contains(&action), "the borrowed Ignis Rex ability is offered");
    assert!(!actions(&state, 1).contains(&action));
    act(&mut state, 0, action);
    assert!(state.unit_index(victim).is_none(), "3 damage kills the Bosk Troll");
    assert_eq!(unit(&state, soldier).card, card("Foot Soldier"), "the borrower keeps its own card");
    assert_eq!(unit(&state, soldier).physical_card(), card("Foot Soldier"));
    assert!(
        !actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == soldier)),
        "once on your turn: the borrowed ability is spent"
    );
}

#[test]
fn a_this_turn_grant_ends_with_the_turn() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 2, Region::Surface);
    let hand_idx = ignis_hand(&mut state);
    grant_abilities(&mut state, soldier, card("Ignis Rex"), GrantDuration::ThisTurn);
    pass_turn(&mut state);
    pass_turn(&mut state);
    let hand_idx = hand_idx.min(state.players[0].hand.len() - 1);
    assert!(!actions(&state, 0).contains(&ignis_action(soldier, hand_idx, 2)));
    assert_eq!(cards(&state, &unit(&state, soldier)).len(), 1);
}

#[test]
fn a_mask_lasts_until_the_unit_is_damaged() {
    let mut state = realm();
    let soldier = put(&mut state, "Bosk Troll", 0, 1, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 2, Region::Surface);
    let hand_idx = ignis_hand(&mut state);
    grant_abilities(&mut state, soldier, card("Ignis Rex"), GrantDuration::Mask);
    pass_turn(&mut state);
    pass_turn(&mut state);
    let hand_idx = hand_idx.min(state.players[0].hand.len() - 1);
    assert!(cards(&state, &unit(&state, soldier)).contains(&card("Ignis Rex")), "a mask outlasts the turn");
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, soldier, 1);
    assert_eq!(cards(&state, &unit(&state, soldier)).len(), 1, "damage takes the mask off");
    assert!(!actions(&state, 0).contains(&ignis_action(soldier, hand_idx, 2)));
}

#[test]
fn a_new_mask_replaces_the_old_one_but_a_this_turn_grant_stays() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    grant_abilities(&mut state, soldier, card("Ignis Rex"), GrantDuration::Mask);
    grant_abilities(&mut state, soldier, card("Wyvern"), GrantDuration::ThisTurn);
    grant_abilities(&mut state, soldier, card("Cherubim"), GrantDuration::Mask);
    let list = cards(&state, &unit(&state, soldier));
    assert_eq!(list.as_slice(), &[card("Foot Soldier"), card("Wyvern"), card("Cherubim")]);
}

#[test]
fn borrowed_keywords_apply_unless_the_unit_is_silenced() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    assert!(!state.unit_keywords(&unit(&state, soldier)).has(Keywords::AIRBORNE));
    grant_abilities(&mut state, soldier, card("Wyvern"), GrantDuration::Mask);
    assert!(state.unit_keywords(&unit(&state, soldier)).has(Keywords::AIRBORNE));
    unit_mut(&mut state, soldier).silenced = true;
    assert!(!state.unit_keywords(&unit(&state, soldier)).has(Keywords::AIRBORNE), "silence removes borrowed abilities too");
}

#[test]
fn a_borrowed_start_of_turn_ability_fires_for_the_borrower() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    grant_abilities(&mut state, soldier, card("Màzuj Ifrit"), GrantDuration::Mask);
    let life = unit(&state, avatar(&state, 0)).life;
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert_eq!(unit(&state, avatar(&state, 0)).life, life - 2, "Màzuj Ifrit: lose 2 life at the start of your turn");
}

#[test]
fn a_borrowed_end_of_turn_ability_fires_for_the_borrower() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    grant_abilities(&mut state, soldier, card("Redbreast Robin"), GrantDuration::Mask);
    act(&mut state, 0, Action::EndTurn);
    assert!(state.unit_index(enemy).is_none(), "Redbreast Robin: 1 damage to other units here");
    assert!(state.unit_index(soldier).is_some());
}

#[test]
fn a_borrowed_deathrite_fires_when_the_borrower_dies() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    grant_abilities(&mut state, soldier, card("Muddy Pigs"), GrantDuration::ThisTurn);
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).life = 10;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, soldier, 5);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(soldier).is_none());
    assert_eq!(unit(&state, avatar(&state, 0)).life, 13, "Muddy Pigs: gain 3 life");
}

// --- The Pallid Bust ---

fn bust_realm() -> (GameState, u16) {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    state.players[0].hand.push(card("The Pallid Bust"));
    (state, soldier)
}

fn cast_bust(state: &mut GameState, soldier: u16) {
    act(state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: soldier });
}

fn pick_dead(state: &mut GameState, owner: u8, name: &str) {
    let index = state.players[usize::from(owner)].cemetery.iter().position(|&c| c == card(name)).unwrap();
    act(state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) });
}

#[test]
fn the_pallid_bust_banishes_a_chosen_dead_minion_from_either_cemetery() {
    use sorcery_engine::cards::Keywords;
    let (mut state, soldier) = bust_realm();
    state.players[0].cemetery = vec![card("Muddy Pigs"), card("Arc Lightning")].into();
    state.players[1].cemetery = vec![card("Wyvern")].into();
    cast_bust(&mut state, soldier);
    assert!(state.has_pending_response(), "Genesis asks which dead minion to banish");
    let offered = actions(&state, 0);
    assert_eq!(offered.len(), 2, "each dead minion in either cemetery, and no spells");
    assert!(actions(&state, 1).is_empty());
    assert!(offered.iter().all(|a| matches!(a, Action::ChooseCemeteryCard { .. })));
    let reference = put(&mut state, "Wyvern", 1, 12, Region::Surface);
    let dragon = unit(&state, reference).minion_types();
    let before = unit(&state, soldier);
    assert!(!state.unit_keywords(&before).has(Keywords::AIRBORNE));
    pick_dead(&mut state, 1, "Wyvern");
    assert!(!state.has_pending_response());
    assert!(state.players[1].cemetery.is_empty() && state.players[1].banished.contains(&card("Wyvern")));
    let after = unit(&state, soldier);
    assert!(state.unit_keywords(&after).has(Keywords::AIRBORNE), "bearer has the banished minion's abilities");
    assert!(minion_types(&state, &after) & dragon == dragon, "and its printed types");
    assert!(has_source(&state, &after, card("Wyvern")));
    assert_eq!(after.card, card("Foot Soldier"), "the bearer is still itself");
}

#[test]
fn the_pallid_bust_bearer_has_the_banished_minions_deathrite() {
    let (mut state, soldier) = bust_realm();
    state.players[0].cemetery = vec![card("Muddy Pigs")].into();
    cast_bust(&mut state, soldier);
    pick_dead(&mut state, 0, "Muddy Pigs");
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).life = 10;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, soldier, 5);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(soldier).is_none());
    assert_eq!(unit(&state, av).life, 13, "Muddy Pigs: heal 3 when the bearer dies");
}

#[test]
fn the_pallid_bust_borrowing_stops_when_the_bust_is_dropped_and_skips_avatar_bearers() {
    use sorcery_engine::cards::Keywords;
    let (mut state, soldier) = bust_realm();
    state.players[1].cemetery = vec![card("Wyvern")].into();
    cast_bust(&mut state, soldier);
    pick_dead(&mut state, 1, "Wyvern");
    let bust = state.artifacts.iter().find(|a| a.card == card("The Pallid Bust")).unwrap().id;
    pass_turn(&mut state);
    pass_turn(&mut state);
    act(&mut state, 0, Action::Drop { unit_id: soldier, artifact_id: bust });
    assert!(!state.unit_keywords(&unit(&state, soldier)).has(Keywords::AIRBORNE), "no bearer, no abilities");
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = unit(&state, soldier).sq;
    act(&mut state, 0, Action::PickUp { unit_id: av, artifact_id: bust });
    assert!(!state.unit_keywords(&unit(&state, av)).has(Keywords::AIRBORNE), "only a minion bearer borrows");
    pass_turn(&mut state);
    pass_turn(&mut state);
    act(&mut state, 0, Action::Drop { unit_id: av, artifact_id: bust });
    pass_turn(&mut state);
    pass_turn(&mut state);
    act(&mut state, 0, Action::PickUp { unit_id: soldier, artifact_id: bust });
    assert!(state.unit_keywords(&unit(&state, soldier)).has(Keywords::AIRBORNE), "the Bust remembers its banished minion");
}

#[test]
fn the_pallid_bust_with_no_dead_minion_banishes_nothing() {
    let (mut state, soldier) = bust_realm();
    state.players[0].cemetery = vec![card("Arc Lightning")].into();
    cast_bust(&mut state, soldier);
    assert!(!state.has_pending_response());
    assert_eq!(cards(&state, &unit(&state, soldier)).len(), 1);
}

#[test]
fn the_pallid_bust_pays_the_bureau_tax_to_access_a_cemetery_and_may_decline() {
    let (mut state, soldier) = bust_realm();
    state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 0, 5));
    state.players[1].cemetery = vec![card("Wyvern")].into();
    set_mana(&mut state, 0, 6);
    cast_bust(&mut state, soldier);
    let mana = state.available_mana(0);
    let offered = actions(&state, 0);
    assert_eq!(offered.len(), 2, "the dead minion and a decline");
    let decline = Action::ChooseCemeteryCard { card: None };
    assert!(offered.contains(&decline));
    act(&mut state, 0, decline);
    assert_eq!(state.available_mana(0), mana, "declining pays nothing");
    assert_eq!(state.players[1].cemetery.len(), 1);
    assert!(!state.has_pending_response());
    assert_eq!(cards(&state, &unit(&state, soldier)).len(), 1);

    let (mut state, soldier) = bust_realm();
    state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 0, 5));
    state.players[1].cemetery = vec![card("Wyvern")].into();
    set_mana(&mut state, 0, 6);
    cast_bust(&mut state, soldier);
    let mana = state.available_mana(0);
    pick_dead(&mut state, 1, "Wyvern");
    assert_eq!(state.available_mana(0), mana - 2, "the Bureau charges (2) to access the cemetery");
    assert!(has_source(&state, &unit(&state, soldier), card("Wyvern")));

    let (mut state, soldier) = bust_realm();
    state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 0, 5));
    state.players[1].cemetery = vec![card("Wyvern")].into();
    set_mana(&mut state, 0, 4);
    cast_bust(&mut state, soldier);
    assert!(!state.has_pending_response(), "with (2) short there is nothing to choose");
}

// --- Dragonlord ---

fn dragonlord_action(state: &GameState) -> Action {
    Action::ActivateAbility {
        source_id: avatar(state, 0),
        ability: Activation::BorrowSetAside,
    }
}

fn dragonlord_realm(dragon: &str) -> GameState {
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Dragonlord");
    assert!(sorcery_engine::catalog::borrowed_abilities::set_aside_dragon(&mut state, 0, card(dragon)));
    state
}

#[test]
fn the_dragonlord_must_set_aside_a_unique_dragon() {
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Dragonlord");
    for name in ["Wyvern", "Foot Soldier", "Arc Lightning"] {
        assert!(!sorcery_engine::catalog::borrowed_abilities::set_aside_dragon(&mut state, 0, card(name)), "{name}");
    }
    assert!(sorcery_engine::catalog::borrowed_abilities::set_aside_dragon(&mut state, 0, card("Ignis Rex")));
}

#[test]
fn the_dragonlord_pays_three_to_borrow_its_dragons_abilities_for_the_turn() {
    let mut state = dragonlord_realm("Ignis Rex");
    let victim = put(&mut state, "Bosk Troll", 1, 1, Region::Surface);
    let hand_idx = ignis_hand(&mut state);
    let av = avatar(&state, 0);
    let ignis = ignis_action(av, hand_idx, 1);
    assert!(!actions(&state, 0).contains(&ignis), "nothing borrowed yet");
    let borrow = dragonlord_action(&state);
    assert!(actions(&state, 0).contains(&borrow));
    assert!(!actions(&state, 1).contains(&borrow));
    let mana = state.available_mana(0);
    act(&mut state, 0, borrow);
    assert_eq!(state.available_mana(0), mana - 3);
    assert!(!actions(&state, 0).contains(&borrow), "once on your turn");
    assert!(actions(&state, 0).contains(&ignis), "the Avatar can now use Ignis Rex's ability");
    act(&mut state, 0, ignis);
    assert!(state.unit_index(victim).is_none(), "Ignis Rex deals 3 damage to units at the adjacent location");
    assert_eq!(unit(&state, av).card, card("Dragonlord"));
    pass_turn(&mut state);
    pass_turn(&mut state);
    state.players[0].hand.push(card("Flame Strike"));
    let hand_idx = state.players[0].hand.len() - 1;
    assert!(!actions(&state, 0).contains(&ignis_action(av, hand_idx, 1)), "the abilities last this turn only");
    assert!(actions(&state, 0).contains(&borrow), "and the Dragonlord can pay again next turn");
}

#[test]
fn the_dragonlord_needs_the_dragons_threshold_and_three_mana() {
    let mut state = dragonlord_realm("Ignis Rex");
    let borrow = dragonlord_action(&state);
    set_mana(&mut state, 0, 2);
    assert!(!actions(&state, 0).contains(&borrow), "three mana");
    set_mana(&mut state, 0, 20);
    for sq in 1..19 {
        state.sites[sq] = None;
    }
    assert!(!actions(&state, 0).contains(&borrow), "Ignis Rex needs fire and the Valley gives none");
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Dragonlord");
    assert!(!actions(&state, 0).contains(&dragonlord_action(&state)), "no set-aside Dragon");
}

#[test]
fn the_dragonlord_borrows_keywords_but_an_avatar_cannot_gain_stealth_or_regions() {
    use sorcery_engine::cards::Keywords;
    let mut state = dragonlord_realm("Draco Corvus");
    let av = avatar(&state, 0);
    assert!(!state.unit_keywords(&unit(&state, av)).has(Keywords::AIRBORNE));
    let borrow = dragonlord_action(&state);
    act(&mut state, 0, borrow);
    let kw = state.unit_keywords(&unit(&state, av));
    assert!(kw.has(Keywords::AIRBORNE), "Draco Corvus is Airborne");
    assert!(!kw.has(Keywords::STEALTH), "Avatars cannot gain Stealth");
    let mut state = dragonlord_realm("Vatn Draconis");
    let borrow = dragonlord_action(&state);
    act(&mut state, 0, borrow);
    assert!(!state.unit_keywords(&unit(&state, avatar(&state, 0))).has(Keywords::SUBMERGE), "Avatars cannot enter other regions");
}

// --- Imposter ---

fn imposter_realm(collection: &[&str]) -> GameState {
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Imposter");
    state.players[0].collection = collection.iter().map(|n| card(n)).collect();
    state
}

fn mask_action(state: &GameState, slot: usize) -> Action {
    Action::ActivateAbility {
        source_id: avatar(state, 0),
        ability: Activation::BanishForAbilities { index: slot },
    }
}

fn avatar_draw(state: &GameState) -> Action {
    Action::ActivateAbility {
        source_id: avatar(state, 0),
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    }
}

#[test]
fn imposter_banishes_an_avatar_from_its_collection_for_three_and_gains_its_abilities() {
    let mut state = imposter_realm(&["Sorcerer", "Sorcerer", "Foot Soldier", "Witch"]);
    let offered = actions(&state, 0);
    assert!(offered.contains(&mask_action(&state, 0)));
    assert!(!offered.contains(&mask_action(&state, 1)), "a duplicate Avatar is one choice");
    assert!(!offered.contains(&mask_action(&state, 2)), "only Avatars");
    assert!(offered.contains(&mask_action(&state, 3)));
    assert!(!actions(&state, 1).contains(&mask_action(&state, 0)));
    let draw = avatar_draw(&state);
    assert!(!offered.contains(&draw));
    let mana = state.available_mana(0);
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    assert_eq!(state.available_mana(0), mana - 3);
    assert_eq!(state.players[0].banished.last(), Some(&card("Sorcerer")));
    assert_eq!(state.players[0].collection.len(), 3);
    assert!(actions(&state, 0).contains(&draw), "Sorcerer: Tap to draw a spell");
    let hand = state.players[0].hand.len();
    act(&mut state, 0, draw);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert_eq!(unit(&state, avatar(&state, 0)).card, card("Imposter"));
    assert!(unit(&state, avatar(&state, 0)).tapped);
}

#[test]
fn imposter_loses_the_mask_when_damaged_or_when_it_puts_on_a_new_one() {
    let mut state = imposter_realm(&["Sorcerer", "Witch", "Magician"]);
    let av = avatar(&state, 0);
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    assert!(has_source(&state, &unit(&state, av), card("Sorcerer")));
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    let list = cards(&state, &unit(&state, av));
    assert!(has_source(&state, &unit(&state, av), card("Witch")) && !has_source(&state, &unit(&state, av), card("Sorcerer")), "{list:?}");
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, av, 1);
    assert_eq!(cards(&state, &unit(&state, av)).len(), 1, "damage takes the mask off");
    assert_eq!(unit(&state, av).life, 19);
    assert!(actions(&state, 0).contains(&mask_action(&state, 0)), "and Imposter can mask again");
}

#[test]
fn imposter_needs_three_mana_the_bureau_tax_and_an_avatar_in_its_collection() {
    let mut state = imposter_realm(&["Sorcerer"]);
    set_mana(&mut state, 0, 2);
    assert!(!actions(&state, 0).contains(&mask_action(&state, 0)));
    set_mana(&mut state, 0, 4);
    state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 0, 5));
    assert!(!actions(&state, 0).contains(&mask_action(&state, 0)), "the Bureau adds (2) to access the collection");
    set_mana(&mut state, 0, 5);
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    assert_eq!(state.available_mana(0), 0);
    let state = imposter_realm(&["Foot Soldier"]);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::BanishForAbilities { .. }, .. })));
}

// --- Realm-Eater ---

fn eater_realm() -> GameState {
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Realm-Eater");
    unit_mut(&mut state, av).sq = 12;
    state.sites[12].as_mut().unwrap().controller = 1;
    state
}

fn digest_action(state: &GameState) -> Action {
    Action::ActivateAbility {
        source_id: avatar(state, 0),
        ability: Activation::DigestSite,
    }
}

fn can_move(state: &GameState, id: u16) -> bool {
    actions(state, 0).iter().any(|a| match a {
        Action::MoveUnit { unit_id, .. } | Action::MoveByPath { unit_id, .. } => *unit_id == id,
        _ => false,
    })
}

#[test]
fn realm_eater_destroys_an_undefended_site_it_strikes_and_becomes_immobile() {
    use sorcery_engine::cards::Keywords;
    let mut state = eater_realm();
    let av = avatar(&state, 0);
    assert!(can_move(&state, av));
    let life = unit(&state, avatar(&state, 1)).life;
    act(&mut state, 0, Action::AttackSite { attacker_id: av, sq: 12 });
    assert_eq!(unit(&state, avatar(&state, 1)).life, life - 1, "the strike still hurts the site's controller");
    assert!(state.sites[12].unwrap().is_rubble, "the site is destroyed");
    assert!(state.players[0].cemetery.len() + state.players[1].cemetery.len() > 0, "and goes to a cemetery");
    assert!(state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE));
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(!can_move(&state, av), "immobile until it digests");
}

#[test]
fn realm_eater_digests_a_site_by_tapping_and_walks_again() {
    use sorcery_engine::cards::Keywords;
    let mut state = eater_realm();
    let av = avatar(&state, 0);
    assert!(!actions(&state, 0).contains(&digest_action(&state)), "nothing to digest yet");
    act(&mut state, 0, Action::AttackSite { attacker_id: av, sq: 12 });
    pass_turn(&mut state);
    pass_turn(&mut state);
    let digest = digest_action(&state);
    assert!(actions(&state, 0).contains(&digest));
    assert!(!actions(&state, 1).contains(&digest));
    act(&mut state, 0, digest);
    assert!(unit(&state, av).tapped, "Tap → digest");
    assert!(!state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE));
    assert!(!actions(&state, 0).contains(&digest), "one digest per site eaten");
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(can_move(&state, av));
}

#[test]
fn realm_eater_does_not_eat_a_site_it_only_fights_defenders_at() {
    let mut state = eater_realm();
    let av = avatar(&state, 0);
    put(&mut state, "Bosk Troll", 1, 12, Region::Surface);
    act(&mut state, 0, Action::AttackSite { attacker_id: av, sq: 12 });
    assert!(state.has_pending_response(), "the defender gets to answer first");
    assert!(!state.sites[12].unwrap().is_rubble, "a defended site is not struck");
}

#[test]
fn an_imposter_wearing_realm_eater_eats_sites_and_stays_immobile_after_losing_the_mask() {
    use sorcery_engine::cards::Keywords;
    let mut state = imposter_realm(&["Realm-Eater"]);
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = 12;
    state.sites[12].as_mut().unwrap().controller = 1;
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    act(&mut state, 0, Action::AttackSite { attacker_id: av, sq: 12 });
    assert!(state.sites[12].unwrap().is_rubble);
    assert!(state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE));
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, av, 1);
    assert_eq!(cards(&state, &unit(&state, av)).len(), 1, "the mask is gone");
    assert!(state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE), "the immobility is not");
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(!actions(&state, 0).contains(&digest_action(&state)), "and the digest ability went with the mask");
}

#[test]
fn realm_eater_ignores_the_immobility_while_it_cannot_be_modified_and_is_stuck_afterwards() {
    use sorcery_engine::cards::Keywords;
    let mut state = eater_realm();
    let av = avatar(&state, 0);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Tabula Rasa", 0, 12, Region::Surface, Some(av));
    act(&mut state, 0, Action::AttackSite { attacker_id: av, sq: 12 });
    assert!(state.sites[12].unwrap().is_rubble);
    assert!(!state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE), "Tabula Rasa blocks the effect");
    state.artifacts.clear();
    assert!(state.unit_keywords(&unit(&state, av)).has(Keywords::IMMOBILE), "it was only ignored, not removed");
}

// --- Bladedancer ---

fn blade_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).card = card("Bladedancer");
    unit_mut(&mut state, av).sq = 7;
    let first = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    (state, av, first, second)
}

fn strike(state: &mut GameState, attacker: u16, target: u16) {
    act(state, 0, Action::AttackUnit { attacker_id: attacker, target_id: target });
    if actions(state, 1).contains(&Action::Defend { units: 0 }) {
        act(state, 1, Action::Defend { units: 0 });
    }
}

fn is_decline(action: &Action) -> bool {
    matches!(action, Action::ChooseEntity { entity_id: None })
}

fn step_to(state: &GameState, unit: u16, sq: u8) -> Action {
    actions(state, 0)
        .into_iter()
        .find(|a| matches!(a, Action::MoveByPath { unit_id, path, .. } if *unit_id == unit && path.destination() == Some(Loc { sq, region: Region::Surface })))
        .unwrap_or_else(|| panic!("no step to {sq}"))
}

#[test]
fn bladedancer_steps_after_her_first_attack_and_attacks_a_unit_there() {
    let (mut state, av, first, second) = blade_realm();
    strike(&mut state, av, first);
    assert!(state.unit_index(first).is_none(), "the first attack finishes before the step is offered");
    assert!(state.has_pending_response());
    assert!(actions(&state, 1).is_empty(), "only Bladedancer's controller chooses");
    let offered = actions(&state, 0);
    assert!(offered.iter().any(is_decline));
    assert!(offered.iter().all(|a| is_decline(a) || matches!(a, Action::MoveByPath { unit_id, .. } if *unit_id == av)));
    let step = step_to(&state, av, 8);
    act(&mut state, 0, step);
    assert_eq!(unit(&state, av).sq, 8);
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert!(offered.contains(&Action::AttackUnit { attacker_id: av, target_id: second }));
    assert!(offered.iter().any(is_decline));
    let mut hosted = sorcery_engine::session::Session::from_study_state(state.clone());
    let viewer = 0u8.try_into().unwrap();
    assert!(hosted.decision(1u8.try_into().unwrap()).is_none());
    let request = hosted.decision(viewer).unwrap();
    let visible = &request.observation().visible_choices;
    assert_eq!(visible.as_slice(), offered.as_slice());
    let slot = visible.iter().position(|action| matches!(action, Action::AttackUnit { target_id, .. } if *target_id == second)).unwrap();
    hosted.submit(viewer, &request, sorcery_engine::session::Choice::Visible(slot)).unwrap();
    assert!(hosted.state().unit_index(second).is_none());
    strike(&mut state, av, second);
    assert!(state.unit_index(second).is_none(), "a real second attack: the Foot Soldier dies");
    assert!(!state.has_pending_response(), "once per turn");
    assert!(unit(&state, av).tapped);
}

#[test]
fn bladedancer_may_decline_the_step_or_the_attack() {
    let (mut state, av, first, second) = blade_realm();
    strike(&mut state, av, first);
    act(&mut state, 0, Action::ChooseEntity { entity_id: None });
    assert!(!state.has_pending_response());
    assert_eq!(unit(&state, av).sq, 7);
    assert_eq!(unit(&state, second).sq, 8);
    assert_eq!(unit(&state, second).damage, 0, "declining the step skips the follow-up attack");

    let (mut state, av, first, second2) = blade_realm();
    strike(&mut state, av, first);
    let step = step_to(&state, av, 8);
    act(&mut state, 0, step);
    act(&mut state, 0, Action::ChooseEntity { entity_id: None });
    assert!(!state.has_pending_response());
    assert!(state.unit_index(second2).is_some(), "declining the attack leaves the unit alone");
}

#[test]
fn bladedancer_needs_a_unit_at_the_new_location_to_attack_and_only_follows_her_first_attack() {
    let (mut state, av, first, second) = blade_realm();
    strike(&mut state, av, first);
    let step = step_to(&state, av, 6);
    act(&mut state, 0, step);
    assert_eq!(unit(&state, av).sq, 6);
    assert!(!state.has_pending_response(), "nothing to attack at the empty location");
    assert!(state.unit_index(second).is_some());

    let mut state = realm();
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = 7;
    let enemy = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    strike(&mut state, av, enemy);
    assert!(!state.has_pending_response(), "only Bladedancer steps after attacking");
}

#[test]
fn an_imposter_wearing_bladedancer_steps_and_attacks_too() {
    let mut state = imposter_realm(&["Bladedancer"]);
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = 7;
    let first = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    unit_mut(&mut state, first).power_mod = -1;
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    strike(&mut state, av, first);
    assert!(state.has_pending_response());
    assert!(actions(&state, 0).iter().any(is_decline));
}


// --- Saintweald ---

fn saintweald_realm(sq: u8) -> GameState {
    let mut state = realm();
    state.sites[usize::from(sq)] = Some(Site::played(card("Saintweald"), 0, sq));
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).life = 10;
    unit_mut(&mut state, av).sq = sq;
    state
}

fn cast_minion(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    act(state, player, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state.units.iter().find(|u| u.card == card(name) && u.sq == sq && u.controller == player).map(|u| u.id).unwrap()
}

#[test]
fn saintweald_fires_a_deathrite_as_a_genesis_when_the_minion_enters() {
    let mut state = saintweald_realm(7);
    let pigs = cast_minion(&mut state, 0, "Muddy Pigs", 7);
    assert!(state.unit_index(pigs).is_some(), "the minion stays; only its ability fired");
    assert_eq!(unit(&state, avatar(&state, 0)).life, 13, "Muddy Pigs: Deathrite heal 3 on entering");
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, pigs, 5);
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(unit(&state, avatar(&state, 0)).life, 16, "and it still fires when the minion dies");
}

#[test]
fn a_minion_cast_elsewhere_gets_no_extra_genesis() {
    let mut state = saintweald_realm(7);
    let pigs = cast_minion(&mut state, 0, "Muddy Pigs", 8);
    assert!(state.unit_index(pigs).is_some());
    assert_eq!(unit(&state, avatar(&state, 0)).life, 10);
}

#[test]
fn saintweald_does_nothing_for_a_minion_without_a_deathrite() {
    let mut state = saintweald_realm(7);
    let before = unit(&state, avatar(&state, 0)).life;
    let troll = cast_minion(&mut state, 0, "Bosk Troll", 7);
    assert!(state.unit_index(troll).is_some());
    assert_eq!(unit(&state, avatar(&state, 0)).life, before);
}

// --- Lord of Lies ---

fn lies_realm() -> (GameState, u16) {
    let mut state = realm();
    let lord = put(&mut state, "Lord of Lies", 0, 7, Region::Surface);
    (state, lord)
}

fn lies(lord: u16) -> Action {
    Action::ActivateAbility {
        source_id: lord,
        ability: Activation::StartFight,
    }
}

fn pick(id: u16) -> Action {
    Action::ChooseTarget { target_id: Some(id) }
}

const DECLINE_LIES: Action = Action::ChooseTarget { target_id: None };

#[test]
fn lord_of_lies_makes_two_units_at_a_nearby_location_fight() {
    let (mut state, lord) = lies_realm();
    let a = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let b = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let far = put(&mut state, "Bosk Troll", 1, 18, Region::Surface);
    assert!(actions(&state, 0).contains(&lies(lord)));
    assert!(!actions(&state, 1).contains(&lies(lord)));
    act(&mut state, 0, lies(lord));
    assert!(state.has_pending_response());
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(a)) && offered.contains(&pick(b)));
    assert!(!offered.contains(&pick(far)), "not at a nearby location");
    assert!(offered.contains(&DECLINE_LIES));
    assert!(actions(&state, 1).is_empty());
    act(&mut state, 0, pick(a));
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(b)));
    assert!(!offered.contains(&pick(a)), "the second target is a different unit");
    assert!(!offered.contains(&pick(far)), "and shares the first one's location");
    act(&mut state, 0, pick(b));
    assert!(state.unit_index(a).is_none() && state.unit_index(b).is_none(), "3 damage each kills both 3/3s");
    assert!(state.units.iter().any(|u| u.id == far && u.damage == 0), "the bystander is untouched");
}

#[test]
fn lord_of_lies_can_use_it_once_per_turn_and_may_decline() {
    let (mut state, lord) = lies_realm();
    let a = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let _b = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    act(&mut state, 0, lies(lord));
    act(&mut state, 0, DECLINE_LIES);
    assert!(!state.has_pending_response());
    assert!(actions(&state, 0).contains(&lies(lord)), "declining does not use it up");
    act(&mut state, 0, lies(lord));
    act(&mut state, 0, pick(a));
    act(&mut state, 0, DECLINE_LIES);
    assert!(actions(&state, 0).contains(&lies(lord)), "declining the second pick does not either");
    act(&mut state, 0, lies(lord));
    act(&mut state, 0, pick(a));
    let b = state.units.iter().rev().find(|u| u.controller == 1 && u.id != a && !u.is_avatar).unwrap().id;
    act(&mut state, 0, pick(b));
    assert!(!actions(&state, 0).contains(&lies(lord)), "once on your turn");
}

#[test]
fn lord_of_lies_can_pit_a_unit_against_its_own_side_and_needs_a_pair() {
    let (mut state, lord) = lies_realm();
    assert!(!actions(&state, 0).contains(&lies(lord)), "nobody to fight");
    let mine = put(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    assert!(!actions(&state, 0).contains(&lies(lord)), "one unit is not a pair");
    let theirs = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    act(&mut state, 0, lies(lord));
    act(&mut state, 0, pick(mine));
    act(&mut state, 0, pick(theirs));
    assert!(state.unit_index(mine).is_none() && state.unit_index(theirs).is_none(), "both struck and died");
}

#[test]
fn lord_of_lies_excludes_itself_from_both_choices_and_cannot_act_when_silenced() {
    let (mut state, lord) = lies_realm();
    let a = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    assert!(!actions(&state, 0).contains(&lies(lord)));
    let b = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    unit_mut(&mut state, lord).silenced = true;
    assert!(!actions(&state, 0).contains(&lies(lord)));
    unit_mut(&mut state, lord).silenced = false;

    act(&mut state, 0, lies(lord));
    assert!(!actions(&state, 0).contains(&pick(lord)));
    act(&mut state, 0, pick(a));
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(b)));
    assert!(!offered.contains(&pick(lord)));
}

// --- Vivien the Enchantress ---

#[test]
fn vivien_has_the_printed_abilities_of_every_avatar_and_spellcaster_in_the_realm() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm();
    let vivien = put(&mut state, "Vivien the Enchantress", 0, 1, Region::Surface);
    let base = unit(&state, vivien);
    assert!(!state.unit_keywords(&base).has(Keywords::SPELLCASTER));
    let witch = put(&mut state, "Sea Witch", 1, 18, Region::Surface);
    let borrowed = cards(&state, &unit(&state, vivien));
    assert!(borrowed.contains(&card("Sea Witch")), "an enemy Spellcaster far away counts");
    assert!(borrowed.contains(&card("Sorcerer")), "so do both Avatars");
    let kw = state.unit_keywords(&unit(&state, vivien));
    assert!(kw.has(Keywords::SPELLCASTER) && kw.has(Keywords::SUBMERGE));
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, witch, 99);
    sorcery_engine::engine::check_state_based(&mut state);
    let kw = state.unit_keywords(&unit(&state, vivien));
    assert!(!kw.has(Keywords::SPELLCASTER), "it follows the realm: no Sea Witch, no Spellcaster");
}

#[test]
fn vivien_ignores_other_vivien_and_non_spellcasters_and_silence_turns_it_off() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm();
    let vivien = put(&mut state, "Vivien the Enchantress", 0, 1, Region::Surface);
    put(&mut state, "Vivien the Enchantress", 1, 2, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 3, Region::Surface);
    let list = cards(&state, &unit(&state, vivien));
    assert!(!list.contains(&card("Bosk Troll")));
    assert_eq!(list.iter().filter(|c| **c == card("Vivien the Enchantress")).count(), 1, "only her own card");
    put(&mut state, "Sea Witch", 1, 4, Region::Surface);
    unit_mut(&mut state, vivien).silenced = true;
    assert!(!state.unit_keywords(&unit(&state, vivien)).has(Keywords::SPELLCASTER));
}

#[test]
fn vivien_has_each_casters_genesis_as_she_enters() {
    // (casters in the realm, spells drawn)
    for (casters, drawn) in [
        (&[][..], 0),
        (&["Apprentice Wizard"][..], 1),
        (&["Grandmaster Wizard"][..], 3),
        (&["Grandmaster Wizard", "Apprentice Wizard"][..], 4),
        (&["Mage Slayer"][..], 0),
        // 1 for each caster, not for each name.
        (&["Apprentice Wizard", "Apprentice Wizard"][..], 2),
        (&["Apprentice Wizard", "Grandmaster Wizard", "Apprentice Wizard"][..], 5),
    ] {
        let mut state = realm();
        for (at, name) in casters.iter().enumerate() {
            put(&mut state, name, at as u8 % 2, 11 + at as u8, Region::Surface);
        }
        state.players[0].spellbook.clear();
        for _ in 0..6 {
            state.players[0].spellbook.push(card("Zap!"));
        }
        state.players[0].hand.clear();
        cast_minion(&mut state, 0, "Vivien the Enchantress", 7);
        assert_eq!(state.players[0].hand.len(), drawn, "{casters:?}");
        assert!(!state.has_pending_response(), "{casters:?}");
    }
}

// FAQ: a printed Spellcaster on another minion gives it to her.
#[test]
fn vivien_casts_the_cards_that_morgana_and_runeling_give_her() {
    for (caster, drawn) in [("Morgana le Fay", 3), ("Runeling", 1)] {
        let mut state = realm();
        state.gain_mana(0, 9);
        let source = put(&mut state, caster, 0, 12, Region::Surface);
        state.players[0].spellbook.clear();
        state.players[0].spellbook.extend([card("Toolbox"); 5]);
        let vivien = cast_minion(&mut state, 0, "Vivien the Enchantress", 7);
        assert_eq!(state.players[0].spellbook.len(), 5 - drawn, "{caster}");
        let hers = |state: &GameState| actions(state, 0).into_iter().find(|action| matches!(action,
            Action::CastSpell { source: sorcery_engine::engine::CastSource::Private(_), caster_id, .. } if *caster_id == vivien));
        let cast = hers(&state).expect("she can cast her own card");
        // Without another Spellcaster she isn't one.
        let mut alone = state.clone();
        sorcery_engine::effects::banish_minion(&mut alone, source, false);
        assert!(hers(&alone).is_none(), "{caster}");
        act(&mut state, 0, cast);
        assert_eq!(state.artifacts.iter().filter(|a| a.card == card("Toolbox")).count(), 1);
    }
}

#[test]
fn vivien_taps_to_play_or_draw_a_site_like_an_avatar() {
    let mut state = realm();
    let vivien = put(&mut state, "Vivien the Enchantress", 0, 1, Region::Surface);
    state.players[0].atlas.push(card("Valley"));
    state.players[0].hand.push(card("Spire"));
    state.sites[7] = None;
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    let own_site = |action: &Action| matches!(action,
        Action::ActivateAbility { source_id, ability: Activation::Printed { slot: u8::MAX, .. } } if *source_id == vivien);
    let ability = actions(&state, 0).into_iter().find(own_site).expect("she has the Avatars' site ability");

    let mut draws = state.clone();
    act(&mut draws, 0, ability);
    assert!(unit(&draws, vivien).tapped);
    act(&mut draws, 0, Action::AvatarDrawSite);
    assert_eq!(draws.players[0].hand.last(), Some(&card("Valley")));
    assert!(actions(&draws, 0).contains(&Action::AvatarDrawSite), "the Avatar can still use its own");
    assert!(!actions(&draws, 0).iter().any(own_site), "she is tapped");

    act(&mut state, 0, ability);
    let play = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::AvatarPlaySite { hand_idx: at, .. } if *at == hand_idx)).unwrap();
    let Action::AvatarPlaySite { sq, .. } = play else { unreachable!() };
    act(&mut state, 0, play);
    assert_eq!(state.sites[usize::from(sq)].unwrap().card, card("Spire"));
    assert!(!avatar_unit_tapped(&state), "only Vivien tapped");

    let mut fresh = realm();
    fresh.players[0].atlas.push(card("Valley"));
    let vivien = put(&mut fresh, "Vivien the Enchantress", 0, 1, Region::Surface);
    unit_mut(&mut fresh, vivien).entered_turn = fresh.turn;
    assert!(!actions(&fresh, 0).iter().any(|action| matches!(action,
        Action::ActivateAbility { source_id, .. } if *source_id == vivien)), "summoning sickness stops tap abilities");
    for name in ["Sparkmage", "Avatar of Fire"] {
        for (entered, offered) in [(true, false), (false, true)] {
            let mut state = realm();
            let av = avatar(&state, 0);
            unit_mut(&mut state, av).card = card(name);
            unit_mut(&mut state, av).tapped = true;
            let vivien = put(&mut state, "Vivien the Enchantress", 0, 1, Region::Surface);
            unit_mut(&mut state, vivien).entered_turn = if entered { state.turn } else { 0 };
            let found = actions(&state, 0).iter().any(|action| matches!(action,
                Action::ActivateAbility { source_id, ability: Activation::Printed { slot: 0, .. } } if *source_id == vivien));
            assert_eq!(found, offered, "{name}, entered this turn: {entered}");
        }
    }
}

fn avatar_unit_tapped(state: &GameState) -> bool {
    state.avatar_of(0).unwrap().tapped
}

// --- Passive Avatar rules routed through the layer ---

#[test]
fn a_borrowed_templar_discount_applies_to_the_first_knight_each_turn() {
    let mut state = realm();
    state.players[0].hand.push(card("Penitent Knight"));
    set_mana(&mut state, 0, 2);
    let cast = Action::CastMinion { hand_idx: (state.players[0].hand.len() - 1) as u8, sq: 7, region: Region::Surface };
    let av = avatar(&state, 0);
    assert!(!actions(&state, 0).contains(&cast), "a 3-cost Knight is out of reach with 2 mana");
    grant_abilities(&mut state, av, card("Templar"), GrantDuration::ThisTurn);
    assert!(actions(&state, 0).contains(&cast), "Templar's discount is borrowed");
}

#[test]
fn a_borrowed_battlemage_draws_after_killing_an_enemy_by_attack() {
    let run = |borrow: bool| {
        let mut state = realm();
        let av = avatar(&state, 0);
        unit_mut(&mut state, av).sq = 7;
        let victim = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
        unit_mut(&mut state, victim).power_mod = -1;
        if borrow {
            grant_abilities(&mut state, av, card("Battlemage"), GrantDuration::ThisTurn);
        }
        let hand = state.players[0].hand.len();
        strike(&mut state, av, victim);
        if borrow {
            act(&mut state, 0, Action::ChooseKillDraw { source_id: av, victim_id: victim, draw: true });
        }
        assert!(state.unit_index(victim).is_none());
        state.players[0].hand.len() - hand
    };
    assert_eq!(run(false), 0, "Sorcerer has no kill trigger");
    assert_eq!(run(true), 1, "a borrowed Battlemage draws a spell");
}

#[test]
fn cemetery_inheritance_requires_an_evil_ally_and_keeps_the_grant_on_the_new_instance() {
    let mut state = realm();
    let card_id = card("Grigori Rasputin");
    state.players[0].cemetery.push(card_id);
    let ally = put(&mut state, "Vile Imp", 0, 19, Region::Surface);
    let innocent = put(&mut state, "Foot Soldier", 0, 19, Region::Surface);
    let caster_id = avatar(&state, 0);
    let cast = |ally| Action::CastByBanishment {
        cemetery_idx: 0, caster_id, origin: None, ally, dest: Loc { sq: 19, region: Region::Surface },
    };
    assert!(!actions(&state, 0).contains(&cast(innocent)));
    assert!(apply(&mut state, 0, cast(innocent)).is_err());
    set_mana(&mut state, 0, 1);
    assert!(!actions(&state, 0).contains(&cast(ally)));
    assert!(apply(&mut state, 0, cast(ally)).is_err());
    assert!(state.unit_index(ally).is_some());
    assert_eq!(state.players[0].cemetery.as_slice(), [card_id]);
    set_mana(&mut state, 0, 2);
    assert!(actions(&state, 0).contains(&cast(ally)));
    act(&mut state, 0, cast(ally));
    if state.has_pending_response() {
        let choice = actions(&state, 0).into_iter().next().unwrap();
        act(&mut state, 0, choice);
    }
    assert_eq!(state.available_mana(0), 0);
    assert!(state.unit_index(ally).is_none());
    let row = state.units.iter().find(|u|u.card==card_id).unwrap();
    assert_eq!(row.sq, 19);
    assert!(cards(&state,row).contains(&card("Vile Imp")));
    assert_eq!(state.unit_power(row),2+i16::from(card("Vile Imp").def().attack.unwrap()));
    let other = put(&mut state,"Grigori Rasputin",0,7,Region::Surface);
    assert!(!cards(&state,&unit(&state,other)).contains(&card("Vile Imp")));
}

#[test]
fn a_silenced_or_disabled_rasputin_keeps_the_power_he_added() {
    for (foe, sq) in [("Sister Stefánia", 14), ("Hillock Basilisk", 19)] {
        let mut state = realm();
        state.players[0].cemetery.push(card("Grigori Rasputin"));
        let ally = put(&mut state, "Vile Imp", 0, 19, Region::Surface);
        set_mana(&mut state, 0, 2);
        let cast = Action::CastByBanishment {
            cemetery_idx: 0, caster_id: avatar(&state, 0), origin: None, ally,
            dest: Loc { sq: 19, region: Region::Surface },
        };
        act(&mut state, 0, cast);
        if state.has_pending_response() {
            let choice = actions(&state, 0).into_iter().next().unwrap();
            act(&mut state, 0, choice);
        }
        let row = *state.units.iter().find(|u| u.card == card("Grigori Rasputin")).unwrap();
        let before = state.unit_power(&row);
        sorcery_engine::effects::summon_token_at(&mut state, foe, 1, sq, Region::Surface).unwrap();
        let row = unit(&state, row.id);
        assert!(row.silenced || row.is_disabled(), "{foe}");
        assert_eq!(state.unit_power(&row), before, "{foe}");
    }
}

#[test]
fn imposter_keeps_a_mask_through_prevention_and_damage_to_another_unit() {
    use sorcery_engine::effects::deal_damage_to_unit_id;
    let mut s = imposter_realm(&["Sorcerer", "Witch"]);
    let id = avatar(&s, 0);
    let other = avatar(&s, 1);
    let mask = mask_action(&s, 0);
    act(&mut s, 0, mask);
    unit_mut(&mut s, id).ward = true;
    deal_damage_to_unit_id(&mut s, id, 1);
    assert!(!unit(&s, id).ward);
    assert_eq!(unit(&s, id).life, 20);
    deal_damage_to_unit_id(&mut s, other, 1);
    assert!(has_source(&s, &unit(&s, id), card("Sorcerer")));
    deal_damage_to_unit_id(&mut s, id, 1);
    assert!(!has_source(&s, &unit(&s, id), card("Sorcerer")));
}

#[test]
fn dragonlord_borrow_expires_while_an_unrelated_mask_survives() {
    let mut s = dragonlord_realm("Ignis Rex");
    let av = avatar(&s, 0);
    let other = avatar(&s, 1);
    grant_abilities(&mut s, other, card("Sorcerer"), GrantDuration::Mask);
    let borrow = dragonlord_action(&s);
    act(&mut s, 0, borrow);
    assert!(has_source(&s, &unit(&s, av), card("Ignis Rex")));
    pass_turn(&mut s);
    assert!(!has_source(&s, &unit(&s, av), card("Ignis Rex")));
    assert!(has_source(&s, &unit(&s, other), card("Sorcerer")));
}

#[test]
fn inheritance_cast_follows_swapped_pile_without_changing_the_owner() {
    let mut s = realm();
    let rasputin = card("Grigori Rasputin");
    s.players[1].cemetery.push(rasputin);
    let ally = put(&mut s, "Vile Imp", 0, 19, Region::Surface);
    let a = Action::CastByBanishment {
        cemetery_idx: 0, caster_id: avatar(&s, 0), origin: None, ally,
        dest: Loc { sq: 19, region: Region::Surface },
    };
    assert!(!s.actions(0).contains(&a));
    s.sites[18] = Some(Site::played(card("Mismanaged Mortuary"), 1, 18));
    assert!(s.actions(0).contains(&a));
    assert_eq!(sorcery_engine::engine::offered_spell(&s, 0, a), Some(rasputin));
    s.apply(0, a).unwrap();
    let u = s.units.iter().find(|u| u.card == rasputin).unwrap();
    assert_eq!((u.owner, u.controller), (1, 0));
    assert!(s.players[1].cemetery.is_empty());
}

#[test]
fn hostile_fight_checks_each_target_before_either_unit_strikes() {
    for (first, second) in [(true, false), (false, true), (true, true)] {
        let (mut state, lord) = lies_realm();
        let a = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
        let b = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
        unit_mut(&mut state, a).ward = first;
        unit_mut(&mut state, b).ward = second;
        act(&mut state, 0, lies(lord));
        act(&mut state, 0, pick(a));
        assert_eq!(unit(&state, a).ward, first);
        act(&mut state, 0, pick(b));
        for id in [a, b] {
            assert!(!unit(&state, id).ward);
            assert_eq!(unit(&state, id).damage, 0);
        }
        assert!(!actions(&state, 0).contains(&lies(lord)));
    }
}

// --- Borrowed passive abilities ---

fn wear(name: &str) -> (GameState, u16) {
    let mut state = imposter_realm(&[name]);
    let av = avatar(&state, 0);
    let mask = mask_action(&state, 0);
    act(&mut state, 0, mask);
    (state, av)
}

#[test]
fn an_imposter_wearing_avatar_of_earth_grows_with_each_nearby_earth_site() {
    let mut state = imposter_realm(&["Avatar of Earth"]);
    let av = avatar(&state, 0);
    let sq = unit(&state, av).sq;
    for site in state.sites.iter_mut() {
        *site = None;
    }
    state.sites[usize::from(sq)] = Some(Site::played(card("Valley"), 0, sq));
    state.sites[usize::from(sq) + 1] = Some(Site::played(card("Aqueduct"), 0, sq + 1));
    let before = state.unit_power(&unit(&state, av));
    sorcery_engine::abilities_layer::grant_abilities(
        &mut state, av, card("Avatar of Earth"), sorcery_engine::abilities_layer::GrantDuration::Mask,
    );
    assert_eq!(state.unit_power(&unit(&state, av)), before + 2);
}

#[test]
fn an_imposter_wearing_ironclad_takes_two_less_damage() {
    let (mut state, av) = wear("Ironclad");
    let life = unit(&state, av).life;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, av, 3);
    assert_eq!(unit(&state, av).life, life - 1);
}

#[test]
fn an_imposter_wearing_elementalist_has_one_more_of_each_element() {
    let state = imposter_realm(&["Elementalist"]);
    let before = state.thresholds_of(0);
    let (state, _) = wear("Elementalist");
    let after = state.thresholds_of(0);
    assert_eq!(
        (after.air, after.earth, after.fire, after.water),
        (before.air + 1, before.earth + 1, before.fire + 1, before.water + 1)
    );
}

#[test]
fn the_dragonlord_borrows_movement_and_immunity() {
    let mut state = dragonlord_realm("Adtonitum");
    let av = avatar(&state, 0);
    let before = state.movement_range(&unit(&state, av));
    let borrow = dragonlord_action(&state);
    act(&mut state, 0, borrow);
    assert_eq!(state.movement_range(&unit(&state, av)), before + 1);
    pass_turn(&mut state);
    assert_eq!(state.movement_range(&unit(&state, av)), before, "only this turn");
}

#[test]
fn an_imposter_wearing_enchantress_may_animate_an_aura_when_it_casts() {
    let (mut state, _) = wear("Enchantress");
    let id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        mesmerism: None,
        id,
        card: card("Jihad"),
        owner: 0,
        controller: 0,
        sq_mask: 0b1100011,
        entered_turn: 1,
        entered_at: 1,
        border: None,
        animation: None,
        copied_from: None,
    });
    state.players[0].hand.push(card("War Horse"));
    let cast = actions(&state, 0).into_iter().find(|action| matches!(action, Action::CastMinion { .. }));
    act(&mut state, 0, cast.expect("a minion cast"));
    let animate = Action::AnimateAura { aura_id: Some(id) };
    assert!(actions(&state, 0).contains(&animate));
    act(&mut state, 0, animate);
    // Jihad costs 2 and is an allied fire minion in its own area, so it has 3 power.
    assert_eq!(state.unit_power(&unit(&state, id)), 3);
}

#[test]
fn an_imposter_wearing_animist_casts_magics_as_spirits() {
    let (mut state, av) = wear("Animist");
    state.players[0].hand.push(card("Firebolts"));
    let spirit = actions(&state, 0).into_iter().find(|action| matches!(
        action,
        Action::CastSpell { caster_id, target: sorcery_engine::engine::CastTarget::Spirit { .. }, .. } if *caster_id == av
    ));
    let before = state.units.len();
    act(&mut state, 0, spirit.expect("a Spirit cast"));
    assert_eq!(state.units.len(), before + 1);
}

#[test]
fn an_imposter_wearing_geomancer_fills_a_void_after_an_earth_site() {
    let (mut state, av) = wear("Geomancer");
    unit_mut(&mut state, av).sq = 0;
    state.sites[1] = None;
    state.sites[5] = None;
    state.players[0].hand = vec![card("Valley")].into_iter().collect();
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
    assert!(state.sites[5].is_some_and(|site| site.is_rubble));
}

#[test]
fn an_imposter_that_flips_as_the_druid_loses() {
    let (mut state, av) = wear("Druid");
    act(&mut state, 0, Action::activate(av, Activation::SummonCompanion));
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}
