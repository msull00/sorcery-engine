use sorcery_engine::engine::Restraint;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckSpec, apply_action_with, create_game_in_format,
};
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

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    apply(state, player, action).unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

/// Answer pending prompts with their first offer until `player`'s main phase.
fn advance_to(state: &mut GameState, player: u8) {
    while state.active_player != player || state.phase != Phase::Main {
        let chooser = state.action_player();
        let next = actions(state, chooser)[0];
        act(state, chooser, next);
    }
}

fn shoot(source_id: u16, direction: CardinalDirection) -> Action {
    Action::ActivateAbility { source_id, ability: Activation::Aim(direction) }
}

fn offers_ability(state: &GameState, source: u16) -> bool {
    actions(state, 0).iter().any(|a| matches!(
        a, Action::ActivateAbility { source_id, ability: Activation::Aim(_) } if *source_id == source
    ))
}

fn face(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

// --- Flametongue Newt ---

#[test]
fn newt_shoots_one_damage_east_once_per_turn_without_tapping_or_mana() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    let enemy = put(&mut state, "Ogre Goons", 1, 8);
    let mana = state.available_mana(0);
    let offered = actions(&state, 0);
    for direction in CardinalDirection::ALL {
        assert!(offered.contains(&shoot(newt, direction)), "{direction:?}");
    }
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    assert_eq!(unit(&state, enemy).damage, 1, "the first unit east takes 1 damage");
    assert!(!unit(&state, newt).tapped, "the ability has no tap cost");
    assert_eq!(state.available_mana(0), mana, "the ability is free");
    assert!(!offers_ability(&state, newt), "once on your turn");
    assert!(apply(&mut state, 0, shoot(newt, CardinalDirection::East)).is_err());
    assert_eq!(unit(&state, enemy).damage, 1);
}

#[test]
fn newt_is_ready_again_on_its_controllers_next_turn() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    let enemy = put(&mut state, "Ogre Goons", 1, 8);
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    act(&mut state, 0, Action::EndTurn);
    advance_to(&mut state, 0);
    assert!(offers_ability(&state, newt));
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    assert_eq!(unit(&state, enemy).damage, 1, "damage from the first turn wore off");
}

#[test]
fn newt_is_not_summoning_sick_and_is_only_the_controllers_to_use() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    unit_mut(&mut state, newt).entered_turn = state.turn;
    assert!(offers_ability(&state, newt), "it never taps, so summoning sickness does not apply");
    let enemy_newt = put(&mut state, "Flametongue Newt", 1, 9);
    assert!(apply(&mut state, 0, shoot(enemy_newt, CardinalDirection::West)).is_err());
    assert!(!actions(&state, 0).contains(&shoot(enemy_newt, CardinalDirection::West)));
}

#[test]
fn newt_is_silent_when_silenced_or_disabled() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    unit_mut(&mut state, newt).silenced = true;
    assert!(!offers_ability(&state, newt));
    unit_mut(&mut state, newt).silenced = false;
    unit_mut(&mut state, newt).disabled = true;
    assert!(!offers_ability(&state, newt));
}

#[test]
fn a_projectile_hits_the_first_unit_in_its_path_even_an_ally_and_skips_allies_at_its_square() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    let sharing = put(&mut state, "Ogre Goons", 0, 6);
    let ally = put(&mut state, "Ogre Goons", 0, 7);
    let enemy = put(&mut state, "Ogre Goons", 1, 8);
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    assert_eq!(unit(&state, sharing).damage, 0, "allies at the starting location are ignored");
    assert_eq!(unit(&state, ally).damage, 1, "an ally in the path is the first unit hit");
    assert_eq!(unit(&state, enemy).damage, 0);
}

#[test]
fn tied_targets_at_the_first_impact_are_chosen_by_the_shooters_controller() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    let first = put(&mut state, "Ogre Goons", 1, 7);
    let second = put(&mut state, "Ogre Goons", 1, 7);
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    let offered = actions(&state, 0);
    assert!(offered.contains(&Action::ChooseProjectileHit { unit_id: first }));
    assert!(offered.contains(&Action::ChooseProjectileHit { unit_id: second }));
    act(&mut state, 0, Action::ChooseProjectileHit { unit_id: second });
    assert_eq!(unit(&state, first).damage, 0);
    assert_eq!(unit(&state, second).damage, 1);
}

#[test]
fn a_projectile_that_hits_nothing_is_still_spent() {
    let mut state = realm();
    let newt = put(&mut state, "Flametongue Newt", 0, 6);
    for ability in [
        Activation::FreeCaptive { unit_id: newt, restraint: Restraint::Cocoon },
        Activation::Printed { slot: 0xf4, target_sq: Some(0), target_unit: None },
    ] {
        assert!(apply(&mut state, 0, Action::ActivateAbility { source_id: newt, ability }).is_err());
        assert!(offers_ability(&state, newt));
    }
    act(&mut state, 0, shoot(newt, CardinalDirection::East));
    assert!(!offers_ability(&state, newt));
    assert!(state.pending_projectile_source().is_none());
}

// --- Cherubim ---

#[test]
fn cherubim_enters_warded_and_airborne() {
    let mut state = realm();
    state.players[0].hand.push(card("Cherubim"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let cherubim = state.units.iter().find(|u| u.card == card("Cherubim")).unwrap().id;
    assert!(unit(&state, cherubim).ward);
    assert!(state.unit_keywords(&unit(&state, cherubim)).has(Keywords::AIRBORNE));
}

#[test]
fn cherubim_taps_to_shoot_four_damage() {
    let mut state = realm();
    let cherubim = put(&mut state, "Cherubim", 0, 6);
    let enemy = put(&mut state, "Army of the Dead", 1, 8);
    act(&mut state, 0, shoot(cherubim, CardinalDirection::East));
    assert_eq!(unit(&state, enemy).damage, 4);
    assert!(unit(&state, cherubim).tapped, "Tap is the cost");
    assert!(!offers_ability(&state, cherubim), "a tapped Cherubim cannot shoot again");
}

#[test]
fn cherubim_kills_a_four_life_minion_and_is_not_offered_while_summoning_sick() {
    let mut state = realm();
    let cherubim = put(&mut state, "Cherubim", 0, 6);
    let enemy = put(&mut state, "Bane of Aventis", 1, 8);
    unit_mut(&mut state, cherubim).entered_turn = state.turn;
    assert!(!offers_ability(&state, cherubim), "a minion that entered this turn cannot tap");
    unit_mut(&mut state, cherubim).entered_turn = 1;
    act(&mut state, 0, shoot(cherubim, CardinalDirection::East));
    assert!(!alive(&state, enemy), "4 damage kills a 4 life minion");
    assert!(unit(&state, cherubim).tapped);
}

#[test]
fn cherubim_cannot_shoot_when_silenced_disabled_or_tapped() {
    let mut state = realm();
    let cherubim = put(&mut state, "Cherubim", 0, 6);
    unit_mut(&mut state, cherubim).tapped = true;
    assert!(!offers_ability(&state, cherubim));
    unit_mut(&mut state, cherubim).tapped = false;
    unit_mut(&mut state, cherubim).silenced = true;
    assert!(!offers_ability(&state, cherubim));
    unit_mut(&mut state, cherubim).silenced = false;
    unit_mut(&mut state, cherubim).disabled = true;
    assert!(!offers_ability(&state, cherubim));
}

#[test]
fn cherubim_projectile_stops_at_a_warded_unit_and_the_ward_is_spent() {
    let mut state = realm();
    let cherubim = put(&mut state, "Cherubim", 0, 6);
    let warded = put(&mut state, "Ogre Goons", 1, 7);
    let behind = put(&mut state, "Ogre Goons", 1, 8);
    unit_mut(&mut state, warded).ward = true;
    act(&mut state, 0, shoot(cherubim, CardinalDirection::East));
    assert_eq!(unit(&state, behind).damage, 0, "the first unit stops the projectile");
    assert_eq!(unit(&state, warded).damage, 0, "Ward prevents the damage");
    assert!(!unit(&state, warded).ward);
}

// --- Colicky Dragonettes ---

#[test]
fn colicky_dragonettes_shoot_a_chosen_direction_at_the_end_of_the_turn() {
    let mut state = realm();
    let dragonettes = put(&mut state, "Colicky Dragonettes", 0, 6);
    let east = put(&mut state, "Foot Soldier", 1, 8);
    let west = put(&mut state, "Foot Soldier", 1, 5);
    act(&mut state, 0, Action::EndTurn);
    let offered = actions(&state, 0);
    for direction in CardinalDirection::ALL {
        assert!(offered.contains(&face(direction)), "{direction:?}");
    }
    assert!(state.active_player == 0, "the turn waits for the shot");
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, east), "1 damage kills the first unit east");
    assert!(alive(&state, west));
    assert_eq!(state.active_player, 1, "the turn passes after the shot");
    assert!(alive(&state, dragonettes));
}

#[test]
fn colicky_dragonettes_kill_a_one_life_minion() {
    let mut state = realm();
    put(&mut state, "Colicky Dragonettes", 0, 6);
    let victim = put(&mut state, "Foot Soldier", 1, 7);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, victim));
}

// FAQ, Sparkmage: a unit with Lethal deals Lethal damage with its ability.
#[test]
fn colicky_dragonettes_with_lethal_kill_what_they_shoot() {
    let mut state = realm();
    let dragonettes = put(&mut state, "Colicky Dragonettes", 0, 6);
    let victim = put(&mut state, "Ogre Goons", 1, 7);
    unit_mut(&mut state, dragonettes).temp_keywords = Keywords(Keywords::LETHAL);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, victim));
}

#[test]
fn colicky_dragonettes_hit_an_ally_in_the_path() {
    let mut state = realm();
    put(&mut state, "Colicky Dragonettes", 0, 6);
    let ally = put(&mut state, "Foot Soldier", 0, 7);
    let enemy = put(&mut state, "Foot Soldier", 1, 8);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, ally));
    assert!(alive(&state, enemy));
}

#[test]
fn colicky_dragonettes_shooting_at_nothing_does_not_interact_but_a_hit_does() {
    let mut state = realm();
    let dragonettes = put(&mut state, "Colicky Dragonettes", 0, 6);
    unit_mut(&mut state, dragonettes).stealth = true;
    put(&mut state, "Ogre Goons", 1, 8);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, face(CardinalDirection::North));
    assert!(unit(&state, dragonettes).stealth, "a shot that hits nothing is not an interaction");

    let mut state = realm();
    let dragonettes = put(&mut state, "Colicky Dragonettes", 0, 6);
    unit_mut(&mut state, dragonettes).stealth = true;
    put(&mut state, "Ogre Goons", 1, 8);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!unit(&state, dragonettes).stealth, "a hit interacts with the realm");
}

#[test]
fn colicky_dragonettes_only_trigger_for_the_active_player_and_not_when_silenced() {
    let mut state = realm();
    let dragonettes = put(&mut state, "Colicky Dragonettes", 0, 6);
    unit_mut(&mut state, dragonettes).silenced = true;
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.active_player, 1, "no shot is offered");
    let mut state = realm();
    put(&mut state, "Colicky Dragonettes", 1, 6);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.active_player, 1, "an opponent's Dragonettes do not shoot on my turn end");
    assert!(!actions(&state, 1).contains(&face(CardinalDirection::East)));
}

// --- Bone Spear ---

fn bone_spear_hand(state: &mut GameState) {
    state.players[0].hand.push(card("Bone Spear"));
}

fn spear_casts(state: &GameState) -> Vec<Action> {
    actions(state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::CastMagic { .. }))
        .collect()
}

fn avatar(state: &GameState) -> u16 {
    state.players[0].avatar_unit_id
}

fn spear(state: &GameState, undead: u16) -> Action {
    Action::CastMagic { hand_idx: 0, caster_id: avatar(state), target_sq: None, target_unit: Some(undead) }
}

#[test]
fn bone_spear_is_only_castable_by_sacrificing_an_allied_undead() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    assert!(spear_casts(&state).is_empty(), "no Undead to sacrifice");
    let living = put(&mut state, "Foot Soldier", 0, 6);
    let enemy_undead = put(&mut state, "Bone Jumble", 1, 8);
    assert!(spear_casts(&state).is_empty(), "neither a living ally nor an enemy Undead pays the cost");
    let own = put(&mut state, "Bone Jumble", 0, 12);
    let offered = spear_casts(&state);
    assert!(offered.contains(&spear(&state, own)));
    assert!(!offered.contains(&spear(&state, living)));
    assert!(!offered.contains(&spear(&state, enemy_undead)));
    let illegal = spear(&state, enemy_undead);
    assert!(apply(&mut state, 0, illegal).is_err());
}

#[test]
fn bone_spear_shoots_three_damage_from_the_sacrificed_undeads_location() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 12);
    let near_caster = put(&mut state, "Ogre Goons", 1, 1);
    let target = put(&mut state, "Army of the Dead", 1, 14);
    let mana = state.available_mana(0);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    assert_eq!(state.available_mana(0), mana - 1);
    assert!(alive(&state, jumble), "the sacrificed card stays until the effect resolves");
    assert!(actions(&state, 0).contains(&face(CardinalDirection::East)));
    act(&mut state, 0, face(CardinalDirection::East));
    assert_eq!(unit(&state, target).damage, 3, "the shot leaves the Undead's square, not the caster's");
    assert_eq!(unit(&state, near_caster).damage, 0);
    assert!(!alive(&state, jumble));
    assert!(state.players[0].cemetery.contains(&card("Bone Jumble")));
    assert!(state.players[0].cemetery.contains(&card("Bone Spear")));
    assert!(state.players[0].hand.is_empty());
}

#[test]
fn bone_spear_kills_a_three_life_minion() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 6);
    let victim = put(&mut state, "Ogre Goons", 1, 9);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, victim));
    assert!(state.players[1].cemetery.contains(&card("Ogre Goons")));
}

#[test]
fn bone_spear_ignores_allies_on_the_sacrificed_units_square_and_hits_the_first_unit_beyond() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 6);
    let sharing = put(&mut state, "Army of the Dead", 0, 6);
    let ally = put(&mut state, "Army of the Dead", 0, 7);
    let enemy = put(&mut state, "Army of the Dead", 1, 8);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    act(&mut state, 0, face(CardinalDirection::East));
    assert_eq!(unit(&state, sharing).damage, 0);
    assert_eq!(unit(&state, ally).damage, 3, "the first unit in the path is hit, ally or not");
    assert_eq!(unit(&state, enemy).damage, 0);
}

#[test]
fn bone_spear_sacrifice_beats_ward() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 6);
    unit_mut(&mut state, jumble).ward = true;
    put(&mut state, "Ogre Goons", 1, 8);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(!alive(&state, jumble), "a sacrifice supersedes destruction prevention");
    assert!(state.players[0].cemetery.contains(&card("Bone Jumble")));
}

#[test]
fn bone_spear_still_sacrifices_when_the_shot_misses() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 6);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    act(&mut state, 0, face(CardinalDirection::North));
    assert!(!alive(&state, jumble));
    assert!(state.players[0].cemetery.contains(&card("Bone Spear")));
    assert!(state.pending_projectile_source().is_none());
}

#[test]
fn bone_spear_stops_at_the_earl_without_consuming_ward() {
    let mut state = realm();
    bone_spear_hand(&mut state);
    let jumble = put(&mut state, "Bone Jumble", 0, 6);
    let earl = put(&mut state, "Earl of the Ivory Towers", 1, 8);
    put(&mut state, "Saint of Redemption", 1, 1);
    unit_mut(&mut state, earl).ward = true;
    let beyond = put(&mut state, "Ogre Goons", 1, 9);
    let cast = spear(&state, jumble);
    act(&mut state, 0, cast);
    act(&mut state, 0, face(CardinalDirection::East));
    assert!(unit(&state, earl).ward);
    assert_eq!(unit(&state, earl).damage, 0);
    assert_eq!(unit(&state, beyond).damage, 0);
    assert!(!alive(&state, jumble));
}

#[test]
fn granted_charge_allows_a_new_tap_source_to_aim_without_bypassing_tap_payment() {
    let mut state = realm();
    let id = put(&mut state, "Cherubim", 0, 6);
    let fire = shoot(id, CardinalDirection::East);
    unit_mut(&mut state, id).entered_turn = state.turn;
    unit_mut(&mut state, id).stealth = true;
    assert!(!actions(&state, 0).contains(&fire));
    assert!(apply(&mut state, 0, fire).is_err());
    assert!(unit(&state, id).stealth && !unit(&state, id).tapped);
    unit_mut(&mut state, id).temp_keywords.0 |= Keywords::CHARGE;
    act(&mut state, 0, fire);
    assert!(!unit(&state, id).stealth && unit(&state, id).tapped);
    assert!(!offers_ability(&state, id));
}

#[test]
fn rejected_empty_volley_neither_spends_the_activation_nor_breaks_stealth() {
    let mut state = realm();
    let id = put(&mut state, "Balor of the Evil Eye", 0, 6);
    let fire = shoot(id, CardinalDirection::East);
    unit_mut(&mut state, id).stealth = true;
    assert!(!actions(&state, 0).contains(&fire));
    assert!(apply(&mut state, 0, fire).is_err());
    assert!(unit(&state, id).stealth);
    let target = put(&mut state, "Ogre Goons", 1, 8);
    act(&mut state, 0, fire);
    assert!(!unit(&state, id).stealth && !unit(&state, id).tapped);
    assert_eq!(unit(&state, target).damage, 2);
    assert!(!offers_ability(&state, id));
    act(&mut state, 0, Action::EndTurn);
    advance_to(&mut state, 0);
    assert!(actions(&state, 0).contains(&fire));
}
