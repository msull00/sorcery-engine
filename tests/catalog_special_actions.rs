use sorcery_engine::engine::HandChoice;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, Activation};
use sorcery_engine::grid::Region;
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

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn cast_spell(state: &mut GameState, name: &str, target_unit: Option<u16>) {
    state.players[0].hand.insert(0, card(name));
    let caster_id = avatar(state, 0);
    act(state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit });
}

fn ally_pick(id: u16) -> Action {
    Action::ChooseUnit { unit_id: id }
}

fn enemy_pick(id: u16) -> Action {
    Action::ChooseTarget { target_id: Some(id) }
}

fn in_cemetery(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card(name))
}

// --- Blaze of Glory and Duel ---

#[test]
fn blaze_of_glory_fights_each_nearby_enemy_in_the_casters_order_and_the_ally_dies_last() {
    let mut state = realm();
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let third = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 14, Region::Surface);
    cast_spell(&mut state, "Blaze of Glory", None);
    let offered = actions(&state, 0);
    assert!(offered.contains(&ally_pick(ally)) && offered.contains(&ally_pick(avatar(&state, 0))));
    act(&mut state, 0, ally_pick(ally));
    let offered = actions(&state, 0);
    for enemy in [troll, first, second, third] {
        assert!(offered.contains(&enemy_pick(enemy)));
    }
    assert!(!offered.contains(&enemy_pick(far)) && !offered.contains(&enemy_pick(ally)));
    act(&mut state, 0, enemy_pick(troll));
    // The Troll's three damage is lethal to the 1/1 ally, which carries on regardless.
    assert!(alive(&state, ally));
    assert_eq!(unit(&state, ally).damage, 3);
    assert_eq!(unit(&state, troll).damage, 1);
    assert!(!actions(&state, 0).contains(&enemy_pick(troll)), "an enemy is fought once");
    act(&mut state, 0, enemy_pick(first));
    assert!(!alive(&state, first) && alive(&state, ally) && alive(&state, third));
    assert!(state.players[0].cemetery.is_empty(), "the paid spell waits for the last fight");
    act(&mut state, 0, enemy_pick(second));
    assert!(!alive(&state, second));
    assert!(!alive(&state, third), "the last enemy is fought without a choice");
    assert!(!alive(&state, ally), "the ally dies once it is done");
    assert!(alive(&state, far) && alive(&state, troll));
    assert!(in_cemetery(&state, 0, "Blaze of Glory"));
}

#[test]
fn blaze_of_glory_ally_lives_when_the_fights_do_not_kill_it() {
    let mut state = realm();
    let ally = put(&mut state, "Autumn Unicorn", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    cast_spell(&mut state, "Blaze of Glory", None);
    act(&mut state, 0, ally_pick(ally));
    assert!(!alive(&state, enemy));
    assert!(alive(&state, ally));
    assert_eq!(unit(&state, ally).damage, 1);
    assert!(in_cemetery(&state, 0, "Blaze of Glory"));
}

#[test]
fn blaze_of_glory_ends_the_game_for_an_avatar_on_deaths_door_only_after_the_last_fight() {
    let mut state = realm();
    let me = avatar(&state, 0);
    {
        let avatar = unit_mut(&mut state, me);
        avatar.sq = 7;
        avatar.life = 0;
        avatar.deaths_door = true;
        avatar.door_turn = 1;
    }
    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    cast_spell(&mut state, "Blaze of Glory", None);
    assert!(actions(&state, 0).contains(&enemy_pick(troll)), "the Avatar is the only ally");
    act(&mut state, 0, enemy_pick(troll));
    assert_ne!(state.phase, Phase::Over, "the Avatar does not die until it is done");
    act(&mut state, 0, enemy_pick(soldier));
    assert!(!alive(&state, soldier) && !alive(&state, other));
    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.winner, Some(1));
}

#[test]
fn duel_offers_only_enemies_adjacent_to_an_ally_and_fights_one_on_one() {
    let mut state = realm();
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let beside = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let diagonal = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let distant = put(&mut state, "Foot Soldier", 1, 10, Region::Surface);
    state.players[0].hand.insert(0, card("Duel"));
    let caster_id = avatar(&state, 0);
    let cast = |target| Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(target) };
    let offered = actions(&state, 0);
    assert!(offered.contains(&cast(beside)));
    assert!(!offered.contains(&cast(diagonal)) && !offered.contains(&cast(distant)));
    act(&mut state, 0, cast(beside));
    assert!(!alive(&state, beside) && !alive(&state, ally), "both 1/1 units strike each other");
    assert!(alive(&state, diagonal) && alive(&state, distant));
    assert!(in_cemetery(&state, 0, "Duel"));
}

#[test]
fn duel_lets_the_caster_pick_which_adjacent_ally_fights() {
    let mut state = realm();
    let left = put(&mut state, "Autumn Unicorn", 0, 6, Region::Surface);
    let right = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let enemy = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    cast_spell(&mut state, "Duel", Some(enemy));
    let offered = actions(&state, 0);
    assert!(offered.contains(&ally_pick(left)) && offered.contains(&ally_pick(right)));
    act(&mut state, 0, ally_pick(left));
    assert!(!alive(&state, enemy));
    assert_eq!(unit(&state, left).damage, 3);
    assert_eq!(unit(&state, right).damage, 0);
}

#[test]
fn blaze_of_glory_resolves_each_fights_deathrite_before_the_next_and_fights_what_it_summons() {
    let mut state = realm();
    let ally = put(&mut state, "Autumn Unicorn", 0, 7, Region::Surface);
    let twosome = put(&mut state, "Noisome Twosome", 1, 8, Region::Surface);
    let pigs = put(&mut state, "Muddy Pigs", 1, 6, Region::Surface);
    cast_spell(&mut state, "Blaze of Glory", None);
    act(&mut state, 0, ally_pick(ally));
    act(&mut state, 0, enemy_pick(twosome));
    assert!(!alive(&state, twosome));
    let skeleton = state.units.iter().find(|u| u.card == card("Skeleton")).expect("the deathrite resolved").id;
    let offered = actions(&state, 0);
    assert!(offered.contains(&enemy_pick(skeleton)) && offered.contains(&enemy_pick(pigs)));
    act(&mut state, 0, enemy_pick(pigs));
    assert!(!alive(&state, skeleton) && !alive(&state, pigs));
    let power = |name: &str| card(name).def().attack.unwrap();
    let unicorn_damage = power("Noisome Twosome") + power("Muddy Pigs") + power("Skeleton");
    assert!(unicorn_damage >= 4 && !alive(&state, ally), "it took {unicorn_damage} and dies at the end");
    assert!(in_cemetery(&state, 0, "Autumn Unicorn"));
}

// --- Arctic Fox ---

fn fox_action(state: &GameState, cemetery_idx: usize) -> Action {
    Action::ActivateAbility {
        source_id: avatar(state, 0),
        ability: Activation::BanishFromCemetery { owner: 0, index: cemetery_idx },
    }
}

#[test]
fn arctic_fox_is_activated_from_the_cemetery_for_one_mana_and_banishes_itself() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Foot Soldier"));
    state.players[0].cemetery.push(card("Arctic Fox"));
    let troll = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let action = fox_action(&state, 1);
    assert!(actions(&state, 0).contains(&action));
    set_mana(&mut state, 0, 0);
    assert!(!actions(&state, 0).contains(&action), "it costs one mana");
    assert!(apply(&mut state, 0, action).is_err());
    set_mana(&mut state, 0, 1);
    act(&mut state, 0, action);
    assert_eq!(state.available_mana(0), 0);
    assert!(!in_cemetery(&state, 0, "Arctic Fox") && state.players[0].banished.contains(&card("Arctic Fox")));
    assert_eq!(state.players[0].cemetery.len(), 1, "other cards stay");
    // The ally is chosen on resolution: the Avatar or the Troll.
    let offered = actions(&state, 0);
    assert!(offered.contains(&ally_pick(troll)) && offered.contains(&ally_pick(avatar(&state, 0))));
    assert!(!state.units[state.unit_index(troll).unwrap()].stealth);
    act(&mut state, 0, ally_pick(troll));
    assert!(unit(&state, troll).stealth);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::BanishFromCemetery { .. }, .. })));
}

#[test]
fn arctic_fox_pays_the_bureau_at_activation_from_either_cemetery() {
    for owner in [0, 1] {
        let mut state = realm();
        if owner == 1 {
            state.sites[17] = Some(Site::played(card("Mismanaged Mortuary"), 1, 17));
        }
        state.sites[3] = Some(Site::played(card("Bureau of Occult Control"), 1, 3));
        let fox = card("Arctic Fox");
        state.players[usize::from(owner)].cemetery.push(fox);
        let ally = put(&mut state, "Kettletop Leprechaun", 0, 7, Region::Surface);
        let action = Action::activate(
            avatar(&state, 0),
            Activation::BanishFromCemetery { owner, index: 0 },
        );
        set_mana(&mut state, 0, 3);
        assert!(actions(&state, 0).contains(&action));
        act(&mut state, 0, action);
        assert_eq!(state.available_mana(0), 0);
        let seat = &state.players[usize::from(owner)];
        assert!(seat.cemetery.is_empty() && seat.banished.contains(&fox));
        assert!(!unit(&state, ally).stealth);
        act(&mut state, 0, ally_pick(ally));
        assert!(unit(&state, ally).stealth);
    }
}

#[test]
fn arctic_fox_requires_two_extra_mana_only_while_the_bureau_is_active() {
    let mut state = realm();
    state.sites[3] = Some(Site::played(card("Bureau of Occult Control"), 0, 3));
    let fox = card("Arctic Fox");
    state.players[0].cemetery.push(fox);
    let action = fox_action(&state, 0);
    set_mana(&mut state, 0, 2);
    assert!(!actions(&state, 0).contains(&action));
    assert!(apply(&mut state, 0, action).is_err());
    assert_eq!(state.available_mana(0), 2);
    assert_eq!(state.players[0].cemetery.as_slice(), &[fox]);
    assert!(state.players[0].banished.is_empty());
    assert!(state.players[1].cemetery.is_empty());

    state.sites[3].as_mut().unwrap().silenced = true;
    set_mana(&mut state, 0, 1);
    assert!(actions(&state, 0).contains(&action));
    act(&mut state, 0, action);
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn arctic_foxs_grant_stops_the_ally_being_disabled_and_survives_silence() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Arctic Fox"));
    let troll = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    unit_mut(&mut state, troll).disabled = true;
    assert!(unit(&state, troll).is_disabled());
    let me = avatar(&state, 0);
    let activate = fox_action(&state, 0);
    act(&mut state, 0, activate);
    act(&mut state, 0, ally_pick(troll));
    let granted = unit(&state, troll);
    assert!(!granted.is_disabled(), "an already disabled ally is freed");
    assert!(granted.stealth, "and, no longer disabled, gains its Stealth mark");
    unit_mut(&mut state, troll).silenced = true;
    unit_mut(&mut state, troll).disabled = true;
    assert!(!unit(&state, troll).is_disabled(), "the grant is an external ability");
    assert!(!unit(&state, me).stealth);
}

#[test]
fn arctic_fox_grants_an_avatar_only_the_disable_protection() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Arctic Fox"));
    let me = avatar(&state, 0);
    let activate = fox_action(&state, 0);
    act(&mut state, 0, activate);
    assert!(!state.units.iter().any(|u| u.stealth));
    assert!(unit(&state, me).extra_keywords.has(sorcery_engine::cards::Keywords::CANNOT_BE_DISABLED));
    unit_mut(&mut state, me).disabled = true;
    assert!(!unit(&state, me).is_disabled());
}

#[test]
fn arctic_fox_cannot_be_activated_off_turn_or_without_a_fox() {
    let mut state = realm();
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::BanishFromCemetery { .. }, .. })));
    state.players[1].cemetery.push(card("Arctic Fox"));
    state.players[0].cemetery.push(card("Skeleton"));
    let enemy_fox = Action::ActivateAbility {
        source_id: avatar(&state, 0),
        ability: Activation::BanishFromCemetery { owner: 1, index: 0 },
    };
    assert!(apply(&mut state, 0, enemy_fox).is_err(), "only your own cemetery");
    assert!(!actions(&state, 1).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::BanishFromCemetery { .. }, .. })));
}

#[test]
fn shared_hand_activations_validate_the_selected_form_before_spending_anything() {
    let mut state = realm();
    let mortal = put(&mut state, "Castle Servants", 0, 6, Region::Surface);
    let swimmer = put(&mut state, "Sewer Rats", 0, 7, Region::Surface);
    let hand = ["Slimy Mutants", "Sir Gareth", "Bearserker", "Sir Gareth"].map(card);
    state.players[0].hand.extend(hand);
    let mana = state.available_mana(0);
    let transform = |id, hand_idx| Action::activate(id, Activation::TransformFromHand { hand_idx });
    let offers = actions(&state, 0);
    for valid in [transform(swimmer, 0), transform(mortal, 1), transform(mortal, 2)] {
        assert!(offers.contains(&valid));
    }
    for invalid in [
        transform(mortal, 0),
        transform(swimmer, 1),
        transform(mortal, 3),
        transform(mortal, usize::MAX),
    ] {
        assert!(!offers.contains(&invalid));
        assert!(apply(&mut state, 0, invalid).is_err());
        assert_eq!(state.players[0].hand.as_slice(), &hand);
        assert_eq!(state.available_mana(0), mana);
    }
    act(&mut state, 0, transform(mortal, 1));
    assert_eq!(unit(&state, mortal).card, card("Sir Gareth"));
    assert_eq!(state.players[0].hand.as_slice(), &[hand[0], hand[2], hand[3]]);
    assert_eq!(state.available_mana(0), mana);
}

// --- Bearserker ---

fn bearserker_action(source: u16, hand_idx: usize) -> Action {
    Action::ActivateAbility {
        source_id: source,
        ability: Activation::TransformFromHand { hand_idx },
    }
}

#[test]
fn bearserker_transforms_an_untapped_mortal_or_bear_for_the_cost_difference() {
    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let townsfolk = put(&mut state, "Eltham Townsfolk", 0, 7, Region::Surface);
    let knight = put(&mut state, "Penitent Knight", 0, 8, Region::Surface);
    let bears = put(&mut state, "Brown Bears", 0, 9, Region::Surface);
    let worm = put(&mut state, "Sand Worm", 0, 11, Region::Surface);
    let tapped = put(&mut state, "Penitent Knight", 0, 12, Region::Surface);
    unit_mut(&mut state, tapped).tapped = true;
    let enemy = put(&mut state, "Penitent Knight", 1, 13, Region::Surface);
    let offered = actions(&state, 0);
    for id in [townsfolk, knight, bears, tapped, enemy] {
        assert!(offered.contains(&bearserker_action(id, 0)), "{id} is a Mortal or Bear");
    }
    for id in [worm, avatar(&state, 0), avatar(&state, 1)] {
        assert!(!offered.contains(&bearserker_action(id, 0)), "{id} is not a legal target");
    }
    unit_mut(&mut state, townsfolk).damage = 1;
    let mana = state.available_mana(0);
    act(&mut state, 0, bearserker_action(townsfolk, 0));
    assert_eq!(mana - state.available_mana(0), 4, "Bearserker costs 5 and the Townsfolk 1");
    let changed = unit(&state, townsfolk);
    assert_eq!(changed.card, card("Bearserker"));
    assert_eq!(changed.damage, 1, "it is the same game object");
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.units.iter().filter(|u| u.card == card("Bearserker")).count(), 1);
}

#[test]
fn bearserker_transforms_an_enemy_mortal_which_stays_the_enemys() {
    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let enemy = put(&mut state, "Penitent Knight", 1, 13, Region::Surface);
    act(&mut state, 0, bearserker_action(enemy, 0));
    let changed = unit(&state, enemy);
    assert_eq!(changed.card, card("Bearserker"));
    assert_eq!(changed.controller, 1, "a transform doesn't change control");
    assert_eq!(changed.owner, 0, "the card came from player 0's hand");
    assert_eq!(state.players[1].banished, vec![card("Penitent Knight")]);
}

#[test]
fn polar_bears_attack_before_transform_gains_a_strike_on_an_undefended_avatar() {
    let mut base = realm();
    let bears = put(&mut base, "Polar Bears", 0, 19, Region::Surface);
    base.players[0].hand.push(card("Bearserker"));
    set_mana(&mut base, 0, 2);
    let target = avatar(&base, 1);
    let life = unit(&base, target).life;
    let attack = Action::AttackUnit { attacker_id: bears, target_id: target };
    let transform = bearserker_action(bears, 0);
    for (line, loss, mana) in [
        (vec![attack], 3, 2),
        (vec![transform, attack], 4, 0),
        (vec![attack, transform, attack], 7, 0),
    ] {
        let mut position = base.clone();
        for play in line {
            assert!(actions(&position, 0).contains(&play), "unavailable {play:?}");
            act(&mut position, 0, play);
        }
        assert_eq!(life - unit(&position, target).life, loss);
        assert_eq!(position.available_mana(0), mana);
        assert!(unit(&position, bears).tapped);
        assert!(!actions(&position, 0).contains(&attack));
    }
}

#[test]
fn bearserker_readies_tapped_polar_bears_for_two_mana() {
    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let bears = put(&mut state, "Polar Bears", 0, 9, Region::Surface);
    unit_mut(&mut state, bears).tapped = true;
    let mana = state.available_mana(0);
    assert!(actions(&state, 0).contains(&bearserker_action(bears, 0)));
    act(&mut state, 0, bearserker_action(bears, 0));
    assert_eq!(mana - state.available_mana(0), 2);
    assert_eq!(unit(&state, bears).card, card("Bearserker"));
    assert!(!unit(&state, bears).tapped);
}

#[test]
fn bearserker_from_hand_costs_the_difference_for_a_bear_and_full_price_for_a_token_bear() {
    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let bears = put(&mut state, "Brown Bears", 0, 9, Region::Surface);
    let mana = state.available_mana(0);
    act(&mut state, 0, bearserker_action(bears, 0));
    assert_eq!(mana - state.available_mana(0), 1);
    assert_eq!(unit(&state, bears).card, card("Bearserker"));

    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let bruin = put(&mut state, "Bruin", 0, 9, Region::Surface);
    let mana = state.available_mana(0);
    act(&mut state, 0, bearserker_action(bruin, 0));
    assert_eq!(mana - state.available_mana(0), 5, "a token has no cost to subtract");
}

#[test]
fn bearserker_needs_two_water_threshold_and_the_mana() {
    let mut state = realm();
    state.players[0].hand.push(card("Bearserker"));
    let townsfolk = put(&mut state, "Eltham Townsfolk", 0, 7, Region::Surface);
    set_mana(&mut state, 0, 3);
    assert!(!actions(&state, 0).contains(&bearserker_action(townsfolk, 0)), "the difference is four");
    set_mana(&mut state, 0, 4);
    assert!(actions(&state, 0).contains(&bearserker_action(townsfolk, 0)));
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card(if sq == 0 { "Stream" } else { "Valley" }), 0, sq as u8));
    }
    assert!(!actions(&state, 0).contains(&bearserker_action(townsfolk, 0)), "one Water source is not (W)(W)");
    assert!(apply(&mut state, 0, bearserker_action(townsfolk, 0)).is_err());
    assert_eq!(unit(&state, townsfolk).card, card("Eltham Townsfolk"));
}

// --- Lucid Dreamers ---

use sorcery_engine::cards::Keywords;
use sorcery_engine::grid::Loc;

/// Squares 12 and 13 are voids; the Dreamers stand in 12.
fn dream_realm() -> (GameState, u16) {
    let mut state = realm();
    state.sites[12] = None;
    state.sites[13] = None;
    let dreamers = put(&mut state, "Lucid Dreamers", 0, 12, Region::Void);
    state.players[0].hand.push(card("Penitent Knight"));
    (state, dreamers)
}

fn cast_to(sq: u8, region: Region) -> Action {
    Action::CastMinion { hand_idx: 0, sq, region }
}

fn voidwalks(state: &GameState, id: u16) -> bool {
    state.unit_keywords(&unit(state, id)).has(Keywords::VOIDWALK)
}

fn knight_in_void(state: &GameState) -> Option<u16> {
    state.units.iter().find(|u| u.card == card("Penitent Knight") && u.controller == 0).map(|u| u.id)
}

#[test]
fn lucid_dreamers_let_their_controller_cast_minions_to_their_void_and_grant_voidwalk() {
    let (mut state, dreamers) = dream_realm();
    let offered = actions(&state, 0);
    assert!(offered.contains(&cast_to(12, Region::Void)));
    assert!(!offered.contains(&cast_to(13, Region::Void)), "only the Dreamers' own void");
    assert!(voidwalks(&state, dreamers), "Voidwalk is printed");
    act(&mut state, 0, cast_to(12, Region::Void));
    let knight = knight_in_void(&state).expect("the knight survives in the void");
    assert!(voidwalks(&state, knight));
    assert_eq!(unit(&state, knight).region, Region::Void);
    let mut state = state;
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(knight_in_void(&state).is_some());
}

#[test]
fn lucid_dreamers_voidwalk_ends_when_the_minion_leaves_the_void_and_outlives_the_dreamers() {
    let (mut state, dreamers) = dream_realm();
    act(&mut state, 0, cast_to(12, Region::Void));
    let knight = knight_in_void(&state).unwrap();
    unit_mut(&mut state, knight).entered_turn = 1;
    sorcery_engine::effects::kill_unit_id(&mut state, dreamers);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(!alive(&state, dreamers));
    assert!(voidwalks(&state, knight), "the grant does not depend on the Dreamers staying");
    let step_out = Action::MoveUnit { unit_id: knight, dest: Loc { sq: 11, region: Region::Surface } };
    assert!(actions(&state, 0).contains(&step_out));
    act(&mut state, 0, step_out);
    assert_eq!(unit(&state, knight).region, Region::Surface);
    assert!(!voidwalks(&state, knight), "no longer in the void");
    unit_mut(&mut state, knight).tapped = false;
    let step_in = Action::MoveUnit { unit_id: knight, dest: Loc { sq: 12, region: Region::Void } };
    assert!(!actions(&state, 0).contains(&step_in), "the grant is gone for good");
}

#[test]
fn lucid_dreamers_only_serve_an_active_dreamers_in_the_void_and_only_casts() {
    let (mut state, dreamers) = dream_realm();
    unit_mut(&mut state, dreamers).silenced = true;
    assert!(!actions(&state, 0).contains(&cast_to(12, Region::Void)));
    unit_mut(&mut state, dreamers).silenced = false;
    unit_mut(&mut state, dreamers).disabled = true;
    assert!(!actions(&state, 0).contains(&cast_to(12, Region::Void)));
    unit_mut(&mut state, dreamers).disabled = false;
    // The opponent cannot use them.
    let enemy = put(&mut state, "Lucid Dreamers", 1, 13, Region::Void);
    assert!(!actions(&state, 0).contains(&cast_to(13, Region::Void)));
    sorcery_engine::effects::kill_unit_id(&mut state, enemy);
    // A summon that is not a cast gets no Voidwalk and is banished.
    let summoned = put(&mut state, "Penitent Knight", 0, 12, Region::Void);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(!alive(&state, summoned));
}

// --- Pass-plug Serpent ---

fn enemy_turn(state: &mut GameState) {
    state.active_player = 1;
}

fn serpent_prompt(state: &GameState, serpent: u16) -> Vec<Action> {
    actions(state, 1)
        .into_iter()
        .chain(actions(state, 0))
        .filter(|a| matches!(a, Action::ChooseEntity { entity_id: source } if *source == Some(serpent) || source.is_none()))
        .collect()
}

fn no_unburrow_prompt(state: &GameState) -> bool {
    !actions(state, 0).iter().chain(actions(state, 1).iter()).any(|a| matches!(a, Action::ChooseEntity { .. }))
}

#[test]
fn pass_plug_serpent_may_unburrow_at_the_site_an_enemy_enters() {
    let mut state = realm();
    let serpent = put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    enemy_turn(&mut state);
    let step = Action::MoveUnit { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } };
    act(&mut state, 1, step);
    let offered = serpent_prompt(&state, serpent);
    assert!(offered.contains(&Action::ChooseEntity { entity_id: Some(serpent) }), "{offered:?}");
    assert!(offered.contains(&Action::ChooseEntity { entity_id: None }));
    act(&mut state, 0, Action::ChooseEntity { entity_id: Some(serpent) });
    let s = unit(&state, serpent);
    assert_eq!((s.sq, s.region), (8, Region::Surface), "moved underground to the site, then up");
    assert_eq!(unit(&state, enemy).sq, 8);
    assert!(serpent_prompt(&state, serpent).is_empty());
}

#[test]
fn pass_plug_serpent_may_decline_and_stays_underground() {
    let mut state = realm();
    let serpent = put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    enemy_turn(&mut state);
    act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } });
    act(&mut state, 0, Action::ChooseEntity { entity_id: None });
    let s = unit(&state, serpent);
    assert_eq!((s.sq, s.region), (13, Region::Underground));
}

#[test]
fn pass_plug_serpent_ignores_sites_that_are_not_nearby_allied_land_or_not_enemy_entries() {
    // Not nearby: serpent far from the site.
    let mut state = realm();
    put(&mut state, "Pass-plug Serpent", 0, 17, Region::Underground);
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    enemy_turn(&mut state);
    act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } });
    assert!(no_unburrow_prompt(&state));
    // Site not allied: the enemy enters a site the serpent's controller does not own.
    let mut state = realm();
    put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
    state.sites[8].as_mut().unwrap().controller = 1;
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    enemy_turn(&mut state);
    act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } });
    assert!(no_unburrow_prompt(&state));
    // An allied entering its own site does not trigger it.
    let mut state = realm();
    put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
    let ally = put(&mut state, "Foot Soldier", 0, 9, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: ally, dest: Loc { sq: 8, region: Region::Surface } });
    assert!(no_unburrow_prompt(&state));
    // A surface or silenced serpent cannot unburrow.
    let mut state = realm();
    let serpent = put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
    unit_mut(&mut state, serpent).silenced = true;
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    enemy_turn(&mut state);
    act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } });
    assert!(no_unburrow_prompt(&state));
}

#[test]
fn pass_plug_serpent_trigger_pauses_a_longer_walk_and_it_resumes_afterwards() {
    for answer in [Some(true), Some(false)] {
        let mut state = realm();
        let serpent = put(&mut state, "Pass-plug Serpent", 0, 13, Region::Underground);
        let enemy = put(&mut state, "Phantom Steed", 1, 9, Region::Surface);
        enemy_turn(&mut state);
        let far = Loc { sq: 7, region: Region::Surface };
        act(&mut state, 1, Action::MoveUnit { unit_id: enemy, dest: far });
        let prompted = !no_unburrow_prompt(&state);
        assert!(prompted, "the walk crosses the allied site 8");
        let pick = answer.unwrap().then_some(serpent);
        act(&mut state, 0, Action::ChooseEntity { entity_id: pick });
        assert_eq!(unit(&state, enemy).sq, 7, "the walk carried on");
        assert_eq!(unit(&state, serpent).region == Region::Surface, pick.is_some());
    }
}

// --- Bodach Bogeyman ---

fn slot(state: &GameState, id: u16) -> u64 {
    1 << state.unit_index(id).unwrap()
}

fn pick_up(state: &GameState, bodach: u16, ids: &[u16]) -> Action {
    Action::PickUpCargo { unit_id: bodach, artifacts: 0, units: ids.iter().fold(0, |m, &id| m | slot(state, id)) }
}

fn pickups(state: &GameState, bodach: u16) -> Vec<Action> {
    actions(state, 0).into_iter().filter(|a| matches!(a, Action::PickUpCargo { unit_id, .. } if *unit_id == bodach)).collect()
}

#[test]
fn bodach_bogeyman_picks_up_only_adjacent_weaker_enemy_minions() {
    let mut state = realm();
    let bodach = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
    let weak_near = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let weak_far = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let equal = put(&mut state, "Pass-plug Serpent", 1, 17, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 11, Region::Surface);
    let offered = pickups(&state, bodach);
    assert!(offered.contains(&pick_up(&state, bodach, &[weak_near])), "{offered:?}");
    for bad in [weak_far, equal, ally, avatar(&state, 1)] {
        assert!(
            !offered.iter().any(|a| matches!(a, Action::PickUpCargo { units, .. } if units & slot(&state, bad) != 0)),
            "{bad} must not be offered"
        );
    }
    let (far_pick, equal_pick) = (pick_up(&state, bodach, &[weak_far]), pick_up(&state, bodach, &[equal]));
    assert!(apply(&mut state, 0, far_pick).is_err());
    assert!(apply(&mut state, 0, equal_pick).is_err());
}

#[test]
fn bodach_bogeyman_pulls_every_adjacent_pickup_to_its_location_disabled_and_once_per_turn() {
    let mut state = realm();
    let bodach = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
    let a = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let b = put(&mut state, "Foot Soldier", 1, 17, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    let both = pick_up(&state, bodach, &[a, b, here]);
    assert!(pickups(&state, bodach).contains(&both), "any subset, including all at once");
    act(&mut state, 0, both);
    for id in [a, b, here] {
        let u = unit(&state, id);
        assert_eq!((u.sq, u.region), (12, Region::Surface));
        assert_eq!(u.carried_by, Some(bodach));
        assert!(u.is_disabled(), "disabled while carried");
    }
    assert!(pickups(&state, bodach).is_empty(), "one pick up per turn");
}

#[test]
fn troll_bridge_counts_only_enemy_passengers_of_a_friendly_carrier() {
    for count in 1..=2 {
        let mut state = realm();
        state.sites[11] = Some(Site::played(card("Troll Bridge"), 0, 11));
        let carrier = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
        let a = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
        let b = put(&mut state, "Foot Soldier", 1, 17, Region::Surface);
        let take = pick_up(&state, carrier, &[a, b][..count]);
        act(&mut state, 0, take);
        act(&mut state, 0, Action::MoveUnit { unit_id: carrier, dest: Loc { sq: 11, region: Region::Surface } });
        assert_eq!(unit(&state, a).sq, 11);
        if count == 1 {
            assert_eq!(state.action_seat(), 1);
            act(&mut state, 1, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
            assert!(!alive(&state, a));
        } else {
            assert_eq!(unit(&state, b).sq, 11);
            act(&mut state, 0, Action::ChooseMoveAttack { attacker_id: carrier, target: None });
        }
    }
}

#[test]
fn bodach_bogeyman_carries_its_captives_when_it_moves() {
    let mut state = realm();
    let bodach = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
    let a = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let take = pick_up(&state, bodach, &[a]);
    act(&mut state, 0, take);
    act(&mut state, 0, Action::MoveUnit { unit_id: bodach, dest: Loc { sq: 11, region: Region::Surface } });
    assert_eq!(unit(&state, a).sq, 11);
    assert_eq!(unit(&state, a).carried_by, Some(bodach));
    assert!(unit(&state, a).is_disabled());
    let drop = Action::DropCargo { unit_id: bodach, artifacts: 0, units: slot(&state, a) };
    assert!(!actions(&state, 0).contains(&drop), "moving is interacting, so no drop this turn");
}

#[test]
fn bodach_bogeyman_may_drop_its_captives_which_then_act_again() {
    let mut state = realm();
    let bodach = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
    let a = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let take = pick_up(&state, bodach, &[a]);
    act(&mut state, 0, take);
    let drop = Action::DropCargo { unit_id: bodach, artifacts: 0, units: slot(&state, a) };
    assert!(actions(&state, 0).contains(&drop));
    act(&mut state, 0, drop);
    assert_eq!(unit(&state, a).carried_by, None);
    assert_eq!(unit(&state, a).sq, 12, "dropped where the Bogeyman stands");
    assert!(!unit(&state, a).is_disabled(), "released captives act again");
}

#[test]
fn bodach_bogeyman_losing_the_ability_drops_the_captives_and_a_stronger_captive_stays() {
    let mut state = realm();
    let bodach = put(&mut state, "Bodach Bogeyman", 0, 12, Region::Surface);
    let a = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let take = pick_up(&state, bodach, &[a]);
    act(&mut state, 0, take);
    // The weaker check is only at pick up time: a later power gain keeps the captive.
    unit_mut(&mut state, a).power_mod = 5;
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert_eq!(unit(&state, a).carried_by, Some(bodach));
    assert!(unit(&state, a).is_disabled());
    unit_mut(&mut state, bodach).silenced = true;
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert_eq!(unit(&state, a).carried_by, None, "no ability, no captives");
    assert!(!unit(&state, a).is_disabled());
}

// --- Jormungand ---

use sorcery_engine::ecs::geometry::{occupied_squares, occupies};

fn ring() -> u32 {
    (0u8..20)
        .filter(|&sq| sq % 5 == 0 || sq % 5 == 4 || !(5..15).contains(&sq))
        .fold(0, |m, sq| m | 1 << sq)
}

fn jormungand_realm() -> (GameState, Action) {
    let mut state = realm();
    state.players[0].hand.push(card("Jormungand"));
    set_mana(&mut state, 0, 20);
    (state, Action::CastMinion { hand_idx: 0, sq: 0, region: Region::Surface })
}

fn jormungand_id(state: &GameState) -> Option<u16> {
    state.units.iter().find(|u| u.card == card("Jormungand")).map(|u| u.id)
}

#[test]
fn jormungand_is_cast_onto_every_outer_location_and_stays_put() {
    let (mut state, cast) = jormungand_realm();
    let offered = actions(&state, 0);
    assert!(offered.contains(&cast), "{offered:?}");
    assert_eq!(
        offered.iter().filter(|a| matches!(a, Action::CastMinion { .. })).count(),
        1,
        "one footprint, one anchor"
    );
    act(&mut state, 0, cast);
    let id = jormungand_id(&state).expect("on the realm");
    let u = unit(&state, id);
    assert_eq!(occupied_squares(&u), ring());
    for sq in 0u8..20 {
        assert_eq!(occupies(&state, &u, Loc { sq, region: Region::Surface }), ring() & 1 << sq != 0, "sq {sq}");
    }
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::MoveUnit { unit_id, .. } | Action::MoveAndAttack { attacker_id: unit_id, .. } if *unit_id == id)));
}

#[test]
fn jormungand_can_be_cast_when_the_corner_or_other_outer_squares_are_void() {
    for voids in [&[0][..], &[0, 1, 2, 3]] {
        let (mut state, cast) = jormungand_realm();
        for &sq in voids {
            state.sites[sq] = None;
        }
        assert!(actions(&state, 0).contains(&cast), "{voids:?}");
        act(&mut state, 0, cast);
        let id = jormungand_id(&state).expect("safe over a void");
        assert_eq!(occupied_squares(&unit(&state, id)), ring());
    }
}

#[test]
fn jormungand_shares_a_location_with_units_on_the_ring_only_and_survives_void_squares() {
    let (mut state, cast) = jormungand_realm();
    state.sites[2] = Some(Site::played(card("The Void"), 0, 2));
    act(&mut state, 0, cast);
    let id = jormungand_id(&state).expect("occupying a void safely");
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(alive(&state, id));
    let u = unit(&state, id);
    let on_ring = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    let inside = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    assert!(occupies(&state, &u, Loc { sq: unit(&state, on_ring).sq, region: Region::Surface }));
    assert!(!occupies(&state, &u, Loc { sq: unit(&state, inside).sq, region: Region::Surface }));
}

#[test]
fn jormungand_cannot_be_modified_and_is_fought_at_any_ring_square() {
    let (mut state, cast) = jormungand_realm();
    act(&mut state, 0, cast);
    let id = jormungand_id(&state).unwrap();
    let before = state.unit_power(&unit(&state, id));
    unit_mut(&mut state, id).power_mod = 3;
    assert_eq!(state.unit_power(&unit(&state, id)), before, "stat modifications are ignored");
    let soldier = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    unit_mut(&mut state, soldier).power_mod = 3;
    assert!(state.unit_power(&unit(&state, soldier)) > 3, "an ordinary minion takes the modification");
    state.active_player = 1;
    let attack = Action::MoveAndAttack {
        attacker_id: soldier,
        dest: Loc { sq: 9, region: Region::Surface },
        target: sorcery_engine::engine::AttackTarget::Unit(id),
    };
    act(&mut state, 1, attack);
    assert!(!alive(&state, soldier), "a ring square is a location Jormungand occupies, so it can be fought there");
    assert!(unit(&state, id).damage > 0);
}

#[test]
fn activate_from_the_controlled_cemetery_but_banish_to_the_physical_owner() {
    let mut s = realm();
    s.sites[3] = Some(Site::played(card("Mismanaged Mortuary"), 0, 3));
    let ally = put(&mut s, "Bosk Troll", 0, 7, Region::Surface);
    for player in &mut s.players {
        player.cemetery.push(card("Arctic Fox"));
    }
    let wrong = fox_action(&s, 0);
    assert!(!actions(&s, 0).contains(&wrong));
    assert!(apply(&mut s, 0, wrong).is_err());
    let pay = Action::activate(avatar(&s, 0), Activation::BanishFromCemetery { owner: 1, index: 0 });
    act(&mut s, 0, pay);
    act(&mut s, 0, ally_pick(ally));
    assert!(unit(&s, ally).stealth);
    assert_eq!(s.players[1].banished, [card("Arctic Fox")]);
    assert!(s.players[1].cemetery.is_empty());
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Arctic Fox")]);
}
