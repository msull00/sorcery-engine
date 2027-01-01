//! Rulings found by comparing games with a second engine. One test for each correction.

use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{conjure_artifact_for, summon_token_at};
use sorcery_engine::engine::{
    Action, Activation, AttackTarget, CardinalDirection, DeckChoice, DeckSpec, HandChoice, apply_action_with,
    check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::movement::MovePath;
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

fn site(state: &mut GameState, name: &str, sq: u8) {
    let owner = state.sites[usize::from(sq)].map_or(0, |site| site.controller);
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

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

fn void(sq: u8) -> Loc {
    Loc { sq, region: Region::Void }
}

/// Player 0's unit moves to `sq` and then attacks `target` there.
fn move_and_attack(state: &mut GameState, attacker_id: u16, sq: u8, target: u16) {
    act(state, 0, Action::MoveUnit { unit_id: attacker_id, dest: surface(sq) });
    act(state, 0, Action::ChooseMoveAttack { attacker_id, target: Some(AttackTarget::Unit(target)) });
}

fn printed(source_id: u16, target_sq: Option<u8>, target: u16) -> Action {
    Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq, target_unit: Some(target) },
    }
}

// Each void square is its own location, so a step between two of them enters the void again.
#[test]
fn phase_assassin_gains_stealth_whenever_it_enters_a_void_location() {
    let mut state = realm();
    state.sites[11] = None;
    state.sites[12] = None;
    let assassin = put(&mut state, "Phase Assassin", 0, 11, Region::Void);
    assert!(unit(&state, assassin).stealth, "summoned into the void");
    unit_mut(&mut state, assassin).stealth = false;
    act(&mut state, 0, Action::MoveUnit { unit_id: assassin, dest: void(12) });
    assert!(unit(&state, assassin).stealth, "from one void square to another");
}

#[test]
fn varistus_kills_enemies_where_he_is_summoned_into_the_void() {
    let mut state = realm();
    state.sites[12] = None;
    let enemy = put(&mut state, "Phase Assassin", 1, 12, Region::Void);
    put(&mut state, "Varistus the Evictor", 0, 12, Region::Void);
    check_state_based(&mut state);
    assert!(state.unit_index(enemy).is_none());
}

// A minion is at rest whether or not it is tapped, and is not at rest while it moves.
#[test]
fn stone_gaze_gorgons_disable_tapped_minions_and_spare_one_that_is_moving() {
    let mut state = realm();
    let resting = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    unit_mut(&mut state, resting).tapped = true;
    let mover = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    put(&mut state, "Stone-gaze Gorgons", 1, 6, Region::Surface);
    check_state_based(&mut state);
    assert!(unit(&state, resting).is_disabled());
    assert!(!unit(&state, mover).is_disabled());
    act(&mut state, 0, Action::MoveUnit { unit_id: mover, dest: surface(11) });
    assert!(!unit(&state, mover).is_disabled(), "it may still attack from where it stopped");
    let stay = actions(&state, 0).into_iter()
        .find(|action| matches!(action, Action::ChooseMoveAttack { target: None, .. }))
        .expect("a mover may decline to attack");
    act(&mut state, 0, stay);
    assert!(unit(&state, mover).is_disabled(), "at rest again");
}

// Coy Nixie's controller picks between equally close steps, and the enemy steps there itself.
#[test]
fn coy_nixie_controller_picks_the_step_and_the_enemy_enters_the_site() {
    let mut state = realm();
    site(&mut state, "Troll Bridge", 7);
    state.sites[7].as_mut().unwrap().controller = 0;
    let nixie = put(&mut state, "Coy Nixie", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Bosk Troll", 1, 12, Region::Surface);
    let offers = actions(&state, 0);
    assert!(!offers.contains(&printed(nixie, None, enemy)));
    assert!(offers.contains(&printed(nixie, Some(11), enemy)));
    act(&mut state, 0, printed(nixie, Some(7), enemy));
    assert_eq!(unit(&state, enemy).sq, 7);
    assert!(unit(&state, enemy).tapped);
    act(&mut state, 1, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert!(state.unit_index(enemy).is_none(), "Troll Bridge deals its damage");
}

// An Avatar is an ally, and a thrown unit enters the site where it lands.
#[test]
fn siege_giant_throws_its_avatar_and_the_landing_enters_the_site() {
    let mut state = realm();
    site(&mut state, "Troll Bridge", 13);
    let giant = put(&mut state, "Siege Giant", 0, 7, Region::Surface);
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).sq = 7;
    let life = unit(&state, avatar).life;
    act(&mut state, 0, Action::ActivateAbility {
        source_id: giant,
        ability: Activation::ThrowUnit { unit_id: avatar, sq: 13 },
    });
    assert_eq!(unit(&state, avatar).sq, 13);
    if state.has_pending_response() {
        act(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    }
    assert_eq!(unit(&state, avatar).life, life - 3, "Troll Bridge deals its damage");
}

// Units that deal the killing damage together share the credit.
#[test]
fn each_of_two_stygian_archers_raises_a_skeleton_from_a_shared_kill() {
    let mut state = realm();
    let first = put(&mut state, "Stygian Archers", 1, 12, Region::Surface);
    let second = put(&mut state, "Stygian Archers", 1, 12, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    move_and_attack(&mut state, attacker, 12, first);
    let defender = 1 << state.unit_index(second).unwrap();
    act(&mut state, 1, Action::Defend { units: defender });
    for _ in 0..8 {
        if !state.has_pending_response() {
            break;
        }
        let player = state.action_player();
        let action = *actions(&state, player).last().unwrap();
        act(&mut state, player, action);
    }
    assert!(state.unit_index(attacker).is_none());
    let skeletons = state.units.iter().filter(|unit| unit.card == card("Skeleton") && unit.sq == 12).count();
    assert_eq!(skeletons, 2);
}

// The Start Phase untaps its controller's cards.
#[test]
fn tombstone_wardens_turns_back_untapped() {
    let mut state = realm();
    conjure_artifact_for(&mut state, "Tombstone Wardens", 0, 2, Region::Surface, None);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    let warden = state.units.iter().find(|unit| unit.card == card("Tombstone Wardens")).unwrap().id;
    unit_mut(&mut state, warden).tapped = true;
    act(&mut state, 1, Action::EndTurn);
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert!(!state.artifacts.iter().find(|item| item.card == card("Tombstone Wardens")).unwrap().tapped);
}

// A pulled unit enters the site, and that interrupts Riptide before its draw.
#[test]
fn riptide_pulling_an_enemy_onto_troll_bridge_triggers_it_before_the_draw() {
    let mut state = realm();
    site(&mut state, "Troll Bridge", 1);
    state.players[0].hand.push(card("Riptide"));
    let enemy = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(1), target_unit: None });
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(enemy), at: None });
    act(&mut state, 1, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert!(state.unit_index(enemy).is_none());
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), 1);
    assert!(state.players[0].cemetery.contains(&card("Riptide")));
}

// Imposter gains the masked Avatar's abilities, Deathspeaker's cemetery copy included.
#[test]
fn imposter_masked_as_deathspeaker_casts_a_copy_of_a_dead_minion() {
    use sorcery_engine::engine::CastSource;
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).card = card("Imposter");
    state.players[0].collection.push(card("Deathspeaker"));
    state.players[1].cemetery.push(card("Scent Hounds"));
    let copies = |state: &GameState| {
        actions(state, 0).iter().any(|action| {
            matches!(action, Action::CastSpell { source: CastSource::BanishForCopy { .. }, .. })
        })
    };
    assert!(!copies(&state));
    act(&mut state, 0, Action::ActivateAbility {
        source_id: avatar,
        ability: Activation::BanishForAbilities { index: 0 },
    });
    assert!(copies(&state));
}

#[test]
fn enemy_bottomless_pit_kills_the_army_before_it_leaves_a_skeleton() {
    for player in [1, 0] {
        let mut state = realm();
        state.active_player = player;
        state.sites[5] = Some(Site::played(card("Bottomless Pit"), 1 - player, 5));
        let army = put(&mut state, "Army of the Dead", player, 6, Region::Surface);
        act(&mut state, player, Action::MoveUnit { unit_id: army, dest: surface(5) });
        assert!(state.unit_index(army).is_none());
        assert!(!state.units.iter().any(|u| u.card == card("Skeleton")));
    }
}

#[test]
fn the_army_leaves_one_skeleton_when_gilded_aegis_saves_it_from_the_pit() {
    let mut state = realm();
    state.sites[5] = Some(Site::played(card("Bottomless Pit"), 1, 5));
    let army = put(&mut state, "Army of the Dead", 0, 6, Region::Surface);
    conjure_artifact_for(&mut state, "Gilded Aegis", 0, 6, Region::Surface, Some(army));
    act(&mut state, 0, Action::MoveUnit { unit_id: army, dest: surface(5) });
    assert_eq!(unit(&state, army).sq, 5);
    assert!(state.players[0].banished.contains(&card("Gilded Aegis")));
    let skeletons: Vec<_> = state.units.iter().filter(|u| u.card == card("Skeleton")).collect();
    assert_eq!(skeletons.len(), 1);
    assert_eq!((skeletons[0].controller, skeletons[0].sq, skeletons[0].region), (0, 6, Region::Surface));
}

// A summoned minion enters, so Giant Shark swims to the Skeleton that Watery Grave makes.
#[test]
fn giant_shark_fights_the_skeleton_from_watery_grave() {
    let mut state = realm();
    for (sq, name) in [(2, "Watery Grave"), (3, "Spring River"), (4, "Spring River"), (8, "Spring River")] {
        site(&mut state, name, sq);
    }
    let shark = put(&mut state, "Giant Shark", 1, 4, Region::Surface);
    let drowner = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    unit_mut(&mut state, drowner).region = Region::Underwater;
    // The next action settles the drowning.
    act(&mut state, 1, Action::EndTurn);
    assert!(state.unit_index(drowner).is_none());
    for _ in 0..4 {
        let player = state.action_player();
        let Some(route) = actions(&state, player).into_iter().find(|a| matches!(a, Action::Pursue { .. })) else { break };
        act(&mut state, player, route);
    }
    assert!(!state.units.iter().any(|unit| unit.card == card("Skeleton")), "the Shark fought it");
    assert_eq!(unit(&state, shark).sq, 8);
}

// "Moves freely" makes the step away free. The minion still taps, and may take its own step too.
#[test]
fn updraft_ridge_gives_an_airborne_minion_a_free_step_and_still_taps_it() {
    let mut state = realm();
    site(&mut state, "Updraft Ridge", 2);
    let flyer = put(&mut state, "Sacred Scarabs", 0, 2, Region::Surface);
    assert!(state.unit_keywords(unit(&state, flyer)).has(Keywords::AIRBORNE));
    let walker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let two = |id| Action::MoveByPath {
        unit_id: id,
        path: MovePath::from_steps(&[surface(7), surface(12)]).unwrap(),
        attack: None,
    };
    let offers = actions(&state, 0);
    assert!(!offers.contains(&two(walker)));
    act(&mut state, 0, two(flyer));
    assert_eq!(unit(&state, flyer).sq, 12);
    assert!(unit(&state, flyer).tapped);
}

#[test]
fn updraft_ridge_free_step_also_helps_a_defender() {
    let mut state = realm();
    site(&mut state, "Updraft Ridge", 12);
    let flyer = put(&mut state, "Sacred Scarabs", 1, 12, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 1, 14, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 0, 9, Region::Surface);
    move_and_attack(&mut state, attacker, 14, target);
    assert!(actions(&state, 1).contains(&Action::ChooseDefender { unit_id: flyer }));
}

// "May be cast to any site without enemies" adds to the usual sites.
#[test]
fn saracen_raiders_may_still_be_cast_to_an_own_site_with_an_enemy() {
    for name in ["Saracen Raiders", "Saracen Scout"] {
        let mut state = realm();
        for sq in [1, 2] {
            site(&mut state, "Arid Desert", sq);
        }
        put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
        put(&mut state, "Foot Soldier", 1, 16, Region::Surface);
        state.players[0].hand.push(card(name));
        let to = |sq| Action::CastMinion { hand_idx: 0, sq, region: Region::Surface };
        let offers = actions(&state, 0);
        assert!(offers.contains(&to(6)), "{name}: own site with an enemy");
        assert!(offers.contains(&to(15)), "{name}: enemy site without enemies");
        assert!(!offers.contains(&to(16)), "{name}: enemy site with an enemy");
    }
}

#[test]
fn stygian_archers_shot_still_raises_one_skeleton() {
    let mut state = realm();
    let archers = put(&mut state, "Stygian Archers", 0, 5, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    act(&mut state, 0, Action::ShootRanged { unit_id: archers, direction: CardinalDirection::East });
    assert_eq!(state.units.iter().filter(|unit| unit.card == card("Skeleton")).count(), 1);
}

// "If Redcap Powries haven't attacked by the end of your turn, they die."
#[test]
fn redcap_powries_that_moved_and_then_attacked_live() {
    let mut state = realm();
    site(&mut state, "Arid Desert", 8);
    state.sites[8].as_mut().unwrap().controller = 1;
    let powries = put(&mut state, "Redcap Powries", 0, 7, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: powries, dest: surface(8) });
    act(&mut state, 0, Action::ChooseMoveAttack { attacker_id: powries, target: Some(AttackTarget::Site) });
    if actions(&state, 1).contains(&Action::Defend { units: 0 }) {
        act(&mut state, 1, Action::Defend { units: 0 });
    }
    act(&mut state, 0, Action::EndTurn);
    assert!(state.unit_index(powries).is_some());
}

// "After her first attack each turn, Bladedancer may take a step. When she does, she may attack a unit there."
#[test]
fn bladedancer_that_moved_and_then_attacked_steps_afterwards() {
    let mut state = realm();
    let avatar = state.units.iter().find(|u| u.is_avatar && u.controller == 0).unwrap().id;
    unit_mut(&mut state, avatar).card = card("Bladedancer");
    unit_mut(&mut state, avatar).sq = 6;
    let first = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    move_and_attack(&mut state, avatar, 7, first);
    if actions(&state, 1).contains(&Action::Defend { units: 0 }) {
        act(&mut state, 1, Action::Defend { units: 0 });
    }
    assert!(state.unit_index(first).is_none());
    let steps = actions(&state, 0);
    assert!(
        steps.iter().any(|a| matches!(a, Action::MoveByPath { unit_id, path, .. }
            if *unit_id == avatar && path.destination() == Some(surface(8)))),
        "{steps:?}"
    );
}

/// Move a unit and decline to attack, which leaves every unit at rest.
fn move_only(state: &mut GameState, unit_id: u16, sq: u8) {
    act(state, 0, Action::MoveUnit { unit_id, dest: surface(sq) });
    while let Some(stay) = actions(state, 0).into_iter()
        .find(|action| matches!(action, Action::ChooseMoveAttack { target: None, .. }))
    {
        act(state, 0, stay);
    }
}

// Codex, Minions Disabled While "At Rest": of 2 minions that would disable each other, the one that
// isn't at rest wins, for as long as the other stays at rest. If both are at rest, the older wins.
#[test]
fn only_one_of_two_gorgons_or_basilisks_disables_the_other() {
    for (name, from) in [("Stone-gaze Gorgons", 5), ("Hillock Basilisk", 8)] {
        let to = if from == 5 { 6 } else { 7 };
        let mut state = realm();
        let first = put(&mut state, name, 0, 7, Region::Surface);
        let second = put(&mut state, name, 0, from, Region::Surface);
        let walker = put(&mut state, "Foot Soldier", 0, 17, Region::Surface);
        let mut old = state.clone();

        // The second one steps up to the first and wins, although it's younger.
        move_only(&mut state, walker, 18);
        assert!(!unit(&state, first).is_disabled() && !unit(&state, second).is_disabled(), "{name}: too far apart");
        move_only(&mut state, second, to);
        assert!(unit(&state, first).is_disabled(), "{name}");
        assert!(!unit(&state, second).is_disabled(), "{name}");

        // Side by side with both at rest, the older one wins.
        unit_mut(&mut old, second).sq = to;
        move_only(&mut old, walker, 18);
        assert!(!unit(&old, first).is_disabled(), "{name}");
        assert!(unit(&old, second).is_disabled(), "{name}");
    }
}

/// Every element, for any threshold these tests need.
fn all_elements(state: &mut GameState) {
    for (sq, name) in [(3, "Observatory"), (4, "Observatory"), (5, "Active Volcano"), (6, "Active Volcano"), (8, "Pond"), (9, "Pond")] {
        site(state, name, sq);
    }
}

// "The first minion that enters here gains Stealth." The minion enters before its Genesis summons anyone.
#[test]
fn dark_alley_hides_the_summoner_and_not_the_tokens_its_genesis_makes() {
    for (summoner, token) in [("Novice Necromancer", "Skeleton"), ("Sir Morien", "Foot Soldier")] {
        let mut state = realm();
        all_elements(&mut state);
        site(&mut state, "Dark Alley", 1);
        state.players[0].hand = vec![card(summoner)];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        let hidden = |name| state.units.iter().filter(|u| u.card == card(name)).map(|u| u.stealth).collect::<Vec<_>>();
        assert_eq!(hidden(summoner), [true], "{summoner}");
        assert!(!hidden(token).is_empty() && hidden(token).iter().all(|&stealth| !stealth), "{token}");
    }
}

// The Den kills the first minion to enter and leaves. Its owner orders it with the Necromancer's
// Genesis. If the Genesis comes first, the Skeleton's entry interrupts it and the Skeleton dies.
#[test]
fn old_mortimers_den_kills_the_token_that_interrupts_its_summoner() {
    let mut start = realm();
    all_elements(&mut start);
    site(&mut start, "Old Mortimer's Den", 1);
    start.players[0].hand = vec![card("Novice Necromancer")];
    act(&mut start, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let has = |state: &GameState, name| state.units.iter().any(|u| u.card == card(name));
    for genesis_first in [true, false] {
        let mut state = start.clone();
        let order = actions(&state, 0).into_iter()
            .find(|a| matches!(a, Action::OrderGenesis { .. }) == genesis_first).unwrap();
        act(&mut state, 0, order);
        settle_entry(&mut state);
        assert_eq!(has(&state, "Novice Necromancer"), genesis_first);
        assert!(!has(&state, "Skeleton"));
        assert!(state.sites[1].unwrap().is_rubble);
        assert_eq!(state.players[0].hand, [card("Old Mortimer's Den")]);
    }
}

// A Guardian Angel's Genesis can fly her out of the Alley, but she entered it first.
#[test]
fn dark_alley_hides_a_minion_whose_genesis_moves_it_on() {
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Dark Alley", 1);
    put(&mut state, "Eltham Townsfolk", 0, 2, Region::Surface);
    state.players[0].hand = vec![card("Guardian Angel")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let angel = state.units.iter().find(|u| u.card == card("Guardian Angel")).unwrap();
    assert_eq!((angel.sq, angel.stealth), (2, true));
    // The Stealth is spent.
    let next = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: next, dest: surface(1) });
    assert!(!unit(&state, next).stealth);
}

// The Army is already in the Alley when leaving the Briar Patch hurts it and it leaves a Skeleton there.
#[test]
fn dark_alley_hides_a_minion_that_walks_in_before_the_token_it_leaves() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Briar Patch"), 1, 2));
    site(&mut state, "Dark Alley", 1);
    let army = put(&mut state, "Army of the Dead", 0, 2, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: army, dest: surface(1) });
    assert!(unit(&state, army).stealth);
    let skeletons: Vec<bool> = state.units.iter().filter(|u| u.card == card("Skeleton") && u.sq == 1).map(|u| u.stealth).collect();
    assert_eq!(skeletons, [false]);
}

// Codex, New Events Interrupt The Storyline: the pull triggers the Shark, so its fight comes before Riptide's draw.
#[test]
fn giant_shark_answers_a_riptide_before_the_draw() {
    let mut state = realm();
    all_elements(&mut state);
    let shark = put(&mut state, "Giant Shark", 1, 9, Region::Surface);
    let pulled = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Riptide")];
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(8), target_unit: None });
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(pulled), at: None });
    assert!(state.unit_index(pulled).is_none(), "the fight is over");
    assert_eq!(unit(&state, shark).sq, 8);
    assert!(!state.players[0].cemetery.contains(&card("Riptide")), "the draw is still to come");
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert!(state.players[0].cemetery.contains(&card("Riptide")));
    assert_eq!(state.players[0].hand.len(), 1);
}

// With 2 shortest routes, the Shark's controller chooses one before the draw too.
#[test]
fn giant_shark_chooses_its_route_before_riptide_draws() {
    let mut state = realm();
    for sq in [1, 2, 6, 7] {
        site(&mut state, "Pond", sq);
    }
    let shark = put(&mut state, "Giant Shark", 1, 1, Region::Surface);
    let pulled = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    state.players[0].hand = vec![card("Riptide")];
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(7), target_unit: None });
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(pulled), at: None });
    assert_eq!(state.action_player(), 1);
    let route = actions(&state, 1).into_iter().find(|a| matches!(a, Action::Pursue { .. })).expect("a choice of routes");
    act(&mut state, 1, route);
    assert_eq!(unit(&state, shark).sq, 7);
    assert!(state.unit_index(pulled).is_none());
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert!(state.players[0].cemetery.contains(&card("Riptide")));
}

// Landmass and Overflow let you play a site, and the site's own text says where it may go.
#[test]
fn landmass_plays_sites_where_their_own_text_allows() {
    use sorcery_engine::engine::Placement;
    for name in ["Cornerstone", "Mirage", "Heirloom Lost"] {
        let mut state = realm();
        all_elements(&mut state);
        for sq in [15, 14, 13] {
            state.sites[sq] = None;
        }
        // An Elite or Unique site of the opponent's.
        site(&mut state, "Dark Tower", 18);
        site(&mut state, "The Colour Out of Space", 17);
        let elite = |s: &Site| matches!(s.card.def().rarity, sorcery_engine::cards::Rarity::Elite | sorcery_engine::cards::Rarity::Unique);
        let water = card(name).def().is_water_site;
        state.players[0].atlas.clear();
        state.players[0].atlas.push(card(name));
        state.players[0].hand = vec![card(if water { "Overflow" } else { "Landmass" })];
        let caster_id = state.players[0].avatar_unit_id;
        act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
        let offered: Vec<u8> = actions(&state, 0).into_iter().filter_map(|a| match a {
            Action::ChoosePlacement { placement: Some(Placement::Hand { sq, .. }) } => Some(sq),
            _ => None,
        }).collect();
        // Square 15 is an empty corner that touches none of player 0's sites.
        let expected = |sq: u8| match name {
            "Cornerstone" => sq == 15,
            "Mirage" => sq < 10,
            _ => state.sites[usize::from(sq)].as_ref().is_some_and(elite),
        };
        let want: Vec<u8> = (0..20).filter(|&sq| expected(sq)).collect();
        assert!(!want.is_empty() && want.iter().all(|sq| offered.contains(sq)), "{name}: {offered:?} should include {want:?}");
        let sq = want[0];
        let before = state.sites[usize::from(sq)];
        act(&mut state, 0, Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx: 0, sq }) });
        assert_eq!(state.sites[usize::from(sq)].unwrap().card, card(name));
        match name {
            "Mirage" => assert_eq!(state.players[0].hand, [before.unwrap().card]),
            "Heirloom Lost" => {
                let old = before.unwrap();
                assert_eq!(state.sites[usize::from(sq)].unwrap().controller, old.controller);
                assert!(state.players[usize::from(old.owner)].banished.contains(&old.card));
            }
            _ => {}
        }
    }
}

// Codex, Rubble: "In all other ways, Rubble is treated the same as any other site."
#[test]
fn ruler_of_thul_strengthens_allies_on_rubble() {
    let mut state = realm();
    put(&mut state, "Ruler of Thul", 0, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let inland = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let power = |state: &GameState, id| state.effective_stats(unit(state, id)).0;
    assert_eq!(power(&state, ally), power(&state, inland) + 1);
    let mut rubble = Site::played(card("Rubble"), 0, 2);
    rubble.is_rubble = true;
    state.sites[2] = Some(rubble);
    check_state_based(&mut state);
    assert_eq!(power(&state, ally), power(&state, inland) + 1);
}

/// Answer every order prompt with its first offer.
fn settle_orders(state: &mut GameState) {
    for _ in 0..20 {
        let player = state.action_player();
        let Some(order) = actions(state, player).into_iter()
            .find(|a| matches!(a, Action::OrderSummonSite { .. } | Action::OrderGenesis { .. })) else { return };
        act(state, player, order);
    }
}

// Minions summoned together each meet the site they enter, whatever the other sites do.
#[test]
fn dark_alley_and_old_mortimers_den_act_when_another_site_hurts_an_entrant() {
    for name in ["Old Mortimer's Den", "Dark Alley"] {
        let mut state = realm();
        for sq in [11, 13] {
            site(&mut state, "Observatory", sq);
        }
        for (sq, element) in [(3, "Observatory"), (4, "Observatory"), (5, "Pond"), (9, "Pond"), (10, "Active Volcano")] {
            site(&mut state, element, sq);
        }
        state.sites[2] = Some(Site::played(card("Briar Patch"), 1, 2));
        site(&mut state, name, 6);
        state.players[0].hand = vec![card("Master Necromancer")];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
        settle_orders(&mut state);
        let at = |sq: u8| state.units.iter().filter(|u| u.card == card("Skeleton") && u.sq == sq).map(|u| u.stealth).collect::<Vec<_>>();
        assert!(at(2).is_empty(), "the Briar Patch kills its Skeleton");
        assert_eq!(at(8), [false]);
        if name == "Dark Alley" {
            assert_eq!(at(6), [true]);
        } else {
            assert!(at(6).is_empty() && state.sites[6].unwrap().is_rubble, "the Den kills its Skeleton and leaves");
        }
    }
}

// A Mountain Giant enters all 4 of its locations.
#[test]
fn an_oversized_minion_enters_a_den_or_alley_under_any_part_of_it() {
    for name in ["Old Mortimer's Den", "Dark Alley"] {
        for den in [1, 2, 6, 7] {
            let mut state = realm();
            site(&mut state, name, den);
            state.players[0].hand = vec![card("Mountain Giant")];
            let cast = actions(&state, 0).into_iter()
                .find(|a| matches!(a, Action::CastMinion { sq: 1 | 2 | 6 | 7, .. })).expect("a place for the Giant");
            act(&mut state, 0, cast);
            settle_orders(&mut state);
            let giant = state.units.iter().find(|u| u.card == card("Mountain Giant"));
            match giant {
                Some(giant) if name == "Dark Alley" => assert!(giant.stealth, "Alley at {den}, Giant at {}", giant.sq),
                None if name != "Dark Alley" => {}
                _ => panic!("{name} at {den}: {:?}", giant.map(|u| u.sq)),
            }
        }
    }
}

// Codex, Ward: "If a warded site or unit would be ... destroyed, the Ward breaks instead." Rubble is a site.
#[test]
fn destroying_warded_rubble_breaks_its_ward() {
    let warded_rubble = |state: &mut GameState, sq: u8| {
        let mut rubble = Site::played(card("Rubble"), 0, sq);
        rubble.is_rubble = true;
        rubble.ward = true;
        state.sites[usize::from(sq)] = Some(rubble);
    };
    let mut state = realm();
    warded_rubble(&mut state, 7);
    let asmodeus = put(&mut state, "Asmodeus", 0, 7, Region::Surface);
    unit_mut(&mut state, asmodeus).stealth = true;
    let ability = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == asmodeus)).unwrap();
    act(&mut state, 0, ability);
    assert!(state.sites[7].is_some_and(|site| site.is_rubble && !site.ward), "Asmodeus");

    let mut state = realm();
    all_elements(&mut state);
    warded_rubble(&mut state, 2);
    let target = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    state.players[0].hand = vec![card("Raze")];
    let cast = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::CastMagic { target_unit: Some(id), .. } if *id == target)).expect("a target for Raze");
    act(&mut state, 0, cast);
    assert!(state.sites[2].is_some_and(|site| site.is_rubble && !site.ward), "Raze");

    // The Roots "destroy everything".
    let mut state = realm();
    all_elements(&mut state);
    warded_rubble(&mut state, 7);
    site(&mut state, "Roots of Yggdrasil", 2);
    let target = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    state.players[0].hand = vec![card("Raze")];
    let cast = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::CastMagic { target_unit: Some(id), .. } if *id == target)).expect("a target for Raze");
    act(&mut state, 0, cast);
    assert!(state.sites[2].is_some_and(|site| site.is_rubble), "the Roots are gone");
    assert!(state.sites[7].is_some_and(|site| site.is_rubble && !site.ward), "Roots of Yggdrasil");
}

/// Summon each player's dead minion with a Boneyard on square 7, player 1's first.
fn boneyard(state: &mut GameState, theirs: &str, ours: &str) {
    state.sites[7] = None;
    state.players[0].hand = vec![card("Boneyard")];
    state.players[1].cemetery.push(card(theirs));
    state.players[0].cemetery.push(card(ours));
    act(state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 7 });
    for player in [1, 0] {
        let choice = actions(state, player).into_iter()
            .find(|a| matches!(a, Action::ChoosePlacement { placement: Some(_) })).expect("a dead minion to summon");
        act(state, player, choice);
    }
}

// Codex, Simultaneous Triggers: every trigger resolves, so a Genesis still happens when sites act too.
#[test]
fn a_genesis_resolves_beside_a_site_that_acts_on_the_entry() {
    // The Giant covers a Dark Alley wherever it lands on the Boneyard.
    let mut state = realm();
    for sq in [1, 2, 3, 6, 8, 11, 12, 13] {
        site(&mut state, "Dark Alley", sq);
    }
    boneyard(&mut state, "Master Necromancer", "Mountain Giant");
    settle_orders(&mut state);
    assert_eq!(state.units.iter().filter(|u| u.card == card("Skeleton")).count(), 4);

    // Raise Dead on an enemy's Briar Patch.
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Briar Patch", 12);
    state.players[0].hand = vec![card("Raise Dead")];
    state.players[0].cemetery.push(card("Master Necromancer"));
    let caster_id = state.players[0].avatar_unit_id;
    let cast = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::CastMagic { caster_id: id, .. } if *id == caster_id)).expect("Raise Dead");
    act(&mut state, 0, cast);
    act(&mut state, 0, Action::RaiseMinion { dest: surface(12) });
    settle_orders(&mut state);
    let necromancer = state.units.iter().find(|u| u.card == card("Master Necromancer")).unwrap();
    assert_eq!((necromancer.sq, necromancer.damage), (12, 1));
    assert_eq!(state.units.iter().filter(|u| u.card == card("Skeleton")).count(), 4);
}

/// Codex, Automaton: "Automatons are artifacts that are minions."
#[test]
fn raise_dead_can_summon_an_automaton() {
    let mut state = realm();
    all_elements(&mut state);
    state.players[0].hand = vec![card("Raise Dead")];
    state.players[0].cemetery.push(card("Undertaker Engine"));
    let caster_id = state.players[0].avatar_unit_id;
    let cast = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::CastMagic { caster_id: id, .. } if *id == caster_id)).expect("Raise Dead");
    act(&mut state, 0, cast);
    act(&mut state, 0, Action::RaiseMinion { dest: surface(12) });
    settle_orders(&mut state);
    assert!(state.units.iter().any(|u| u.card == card("Undertaker Engine") && u.sq == 12));
}

// The Inquisition's Genesis has its own code, and takes part all the same.
#[test]
fn the_inquisition_still_reveals_a_hand_beside_a_site_that_acts() {
    let mut state = realm();
    for sq in [1, 2, 3, 6, 8, 11, 12, 13] {
        site(&mut state, "Dark Alley", sq);
    }
    state.players[0].hand.clear();
    boneyard(&mut state, "The Inquisition", "Mountain Giant");
    state.players[0].hand.push(card("Zap!"));
    settle_orders(&mut state);
    assert_eq!(state.action_player(), 1);
    let reveal = Action::BanishRevealed { index: 0 };
    act(&mut state, 1, reveal);
    assert!(state.players[0].hand.is_empty());
}

/// Take every order prompt and Shark route, first offer each time.
fn settle_entry(state: &mut GameState) {
    for _ in 0..20 {
        let player = state.action_player();
        let Some(next) = actions(state, player).into_iter().find(|a| matches!(a,
            Action::OrderSummonSite { .. } | Action::OrderSummonAura { .. }
            | Action::OrderGenesis { .. } | Action::Pursue { .. })) else { return };
        act(state, player, next);
    }
}

// FAQ, Giant Shark: "enters" includes minions that are summoned. Other sites that act don't change that.
#[test]
fn giant_shark_hunts_an_entrant_whatever_other_sites_do() {
    // A Mountain Giant on squares 1, 2, 6 and 7, partly on its owner's Dark Alley and partly on water.
    let mut state = realm();
    for sq in [0, 1] {
        site(&mut state, "Pond", sq);
    }
    site(&mut state, "Dark Alley", 2);
    let shark = put(&mut state, "Giant Shark", 1, 0, Region::Surface);
    state.players[0].hand = vec![card("Mountain Giant")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    settle_entry(&mut state);
    let giant = state.units.iter().find(|u| u.card == card("Mountain Giant")).unwrap();
    assert_eq!(giant.damage, 5, "the Shark fought it");
    assert!(state.unit_index(shark).is_none());

    // Master Necromancer's Skeletons at a Pond, beside an enemy's Briar Patch.
    let mut state = realm();
    for (sq, name) in [(3, "Observatory"), (4, "Observatory"), (9, "Active Volcano"), (5, "Pond"), (6, "Pond")] {
        site(&mut state, name, sq);
    }
    state.sites[2] = Some(Site::played(card("Briar Patch"), 1, 2));
    let shark = put(&mut state, "Giant Shark", 1, 5, Region::Surface);
    state.players[0].hand = vec![card("Master Necromancer")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
    settle_entry(&mut state);
    assert_eq!(unit(&state, shark).sq, 6);
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6));
}

// The other cards that watch for an entry act in the same window: here a Mountain Giant, summoned
// beside them, covers Dark Alleys.
#[test]
fn cards_that_watch_for_an_entry_still_act_beside_a_dark_alley() {
    let alleys = |state: &mut GameState| {
        for sq in [1, 2, 3, 6, 8, 11, 12, 13] {
            site(state, "Dark Alley", sq);
        }
    };
    let mut state = realm();
    alleys(&mut state);
    boneyard(&mut state, "Peace Offering", "Mountain Giant");
    settle_entry(&mut state);
    assert_eq!(state.action_player(), 1);
    assert!(actions(&state, 1).iter().any(|a| matches!(a, Action::ChooseEntity { .. })), "may give it away");

    // An aura over the Boneyard.
    for (name, minion) in [("Evil Presence", "Cloud Spirit"), ("Rest in Peace", "Ghoul")] {
        let mut state = realm();
        all_elements(&mut state);
        state.players[0].hand = vec![card(name)];
        act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
        alleys(&mut state);
        // Evil Presence helps only its own controller's Spirits, so player 0 returns the Spirit.
        boneyard(&mut state, "Mountain Giant", minion);
        settle_entry(&mut state);
        let entrant = state.units.iter().find(|u| u.card == card(minion));
        if name == "Evil Presence" {
            assert!(state.unit_keywords(entrant.unwrap()).has(Keywords::CHARGE));
            assert_eq!(state.players[0].hand, [card(name)]);
        } else {
            assert!(entrant.is_none(), "burrowed, and it can't live there");
        }
    }

    // Sites beside Master Necromancer, whose Skeletons enter together, 1 onto an enemy's Briar Patch.
    for name in ["Sold-out Cemetery", "Shrike Orchard"] {
        let mut state = realm();
        for (sq, element) in [(3, "Observatory"), (4, "Observatory"), (9, "Active Volcano"), (5, "Pond"), (0, "Pond")] {
            site(&mut state, element, sq);
        }
        state.sites[2] = Some(Site::played(card("Briar Patch"), 1, 2));
        site(&mut state, name, 6);
        put(&mut state, "Ghoul", 0, 6, Region::Surface);
        let beast = put(&mut state, "Frog (Red)", 1, 11, Region::Surface);
        state.players[0].hand = vec![card("Master Necromancer")];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
        settle_entry(&mut state);
        let offers = actions(&state, 0);
        if name == "Shrike Orchard" {
            assert!(offers.contains(&Action::ChooseEntity { entity_id: Some(beast) }), "{offers:?}");
        } else {
            assert!(offers.iter().any(|a| matches!(a, Action::ChooseUnitStep { .. })), "{offers:?}");
        }
    }
    // Mariner's Curse over the Pond that 1 of those Skeletons enters.
    let mut state = realm();
    for (sq, element) in [(3, "Observatory"), (4, "Observatory"), (9, "Active Volcano"), (0, "Pond"), (6, "Pond"), (11, "Pond")] {
        site(&mut state, element, sq);
    }
    state.sites[2] = Some(Site::played(card("Briar Patch"), 1, 2));
    state.players[0].hand = vec![card("Mariner's Curse")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 6 });
    state.gain_mana(0, 10);
    state.players[0].hand.push(card("Master Necromancer"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
    settle_entry(&mut state);
    assert_eq!(state.players[0].hand, [card("Mariner's Curse")]);
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6 && u.region == Region::Surface));
}

// Codex, Simultaneous Triggers and Source is No Longer in the Realm: the other player's trigger comes
// first, and a Genesis whose minion has died is ignored. The first case is the Codex's own example, without its Bottomless Pit.
#[test]
fn an_opponents_trigger_comes_before_the_genesis() {
    // Player 0 casts Apprentice Wizard into water under player 1's Mariner's Curse.
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Pond", 1);
    state.active_player = 1;
    for sq in [16, 17, 18] {
        state.sites[sq] = Some(Site::played(card("Pond"), 1, sq as u8));
    }
    state.gain_mana(1, 20);
    state.players[1].hand = vec![card("Mariner's Curse")];
    let curse = actions(&state, 1).into_iter().find(|a| matches!(a, Action::CastAura { anchor_sq: 1, .. })).expect("the Curse");
    act(&mut state, 1, curse);
    state.active_player = 0;
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card("Apprentice Wizard")];
    state.players[0].spellbook.push(card("Foot Soldier"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    settle_entry(&mut state);
    assert_eq!(state.players[1].hand, [card("Mariner's Curse")]);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Apprentice Wizard")]);
    assert!(state.players[0].hand.is_empty(), "no draw");

    // An opponent's Giant Shark, 1 step away and then with 2 routes to choose from.
    for ponds in [&[1, 2][..], &[1, 2, 6, 7]] {
        let mut state = realm();
        all_elements(&mut state);
        for &sq in ponds {
            site(&mut state, "Pond", sq);
        }
        let shark = put(&mut state, "Giant Shark", 1, *ponds.last().unwrap(), Region::Surface);
        state.players[0].hand = vec![card("Apprentice Wizard")];
        state.players[0].spellbook.push(card("Foot Soldier"));
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        assert_eq!(state.action_player() == 1, ponds.len() > 2, "the Shark's owner picks a route");
        settle_entry(&mut state);
        assert_eq!(unit(&state, shark).sq, 1);
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Apprentice Wizard")]);
        assert!(state.players[0].hand.is_empty(), "no draw");
        assert_eq!(state.action_player(), 0);
        assert!(actions(&state, 0).contains(&Action::EndTurn));
    }

    // It also fights before the active player's Old Mortimer's Den acts.
    let mut state = realm();
    for sq in [0, 1] {
        site(&mut state, "Pond", sq);
    }
    site(&mut state, "Old Mortimer's Den", 2);
    let shark = put(&mut state, "Giant Shark", 1, 0, Region::Surface);
    state.players[0].hand = vec![card("Mountain Giant")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    settle_entry(&mut state);
    assert!(state.unit_index(shark).is_none(), "the Giant struck it");
    assert!(!state.units.iter().any(|u| u.card == card("Mountain Giant")));
}

/// Player 1's Mariner's Curse on every square of the 2 by 2 block whose anchor is `anchor_sq`.
fn enemy_curse(state: &mut GameState, anchor_sq: u8) {
    state.active_player = 1;
    for sq in [16, 17, 18] {
        state.sites[sq] = Some(Site::played(card("Pond"), 1, sq as u8));
    }
    state.gain_mana(1, 20);
    state.players[1].hand = vec![card("Mariner's Curse")];
    act(state, 1, Action::CastAura { hand_idx: 0, anchor_sq });
    state.active_player = 0;
}

// Rulebook, page 31, and Codex, Source is No Longer in the Realm: only an event's own source can cancel it.
// The entrant drowns first, and the site it entered still acts.
#[test]
fn a_site_still_acts_when_an_opponents_card_killed_the_entrant() {
    for name in ["Old Mortimer's Den", "Shrike Orchard", "Sold-out Cemetery"] {
        let mut state = realm();
        all_elements(&mut state);
        site(&mut state, name, 1);
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card("Flood")];
        act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 1 });
        enemy_curse(&mut state, 1);
        let ghoul = put(&mut state, "Ghoul", 0, 1, Region::Surface);
        let beast = put(&mut state, "Frog (Red)", 1, 2, Region::Surface);
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card("Ghoul")];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        if name == "Shrike Orchard" {
            // Its target is declared while both the Ghoul and Curse are
            // still in the realm. The Curse then resolves first.
            let target = Action::ChooseEntity { entity_id: Some(beast) };
            assert_eq!(actions(&state, 0), [target]);
            assert!(state.players[0].cemetery.is_empty());
            assert!(state.players[1].hand.is_empty());
            act(&mut state, 0, target);
        }
        assert_eq!(state.players[1].hand, [card("Mariner's Curse")]);
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Ghoul")], "{name}");
        let offers = actions(&state, 0);
        match name {
            "Shrike Orchard" => assert!(state.unit_index(beast).is_none()),
            "Sold-out Cemetery" =>
                assert!(offers.iter().all(|a| matches!(a, Action::ChooseUnitStep { unit_id, .. } if *unit_id == ghoul)), "{offers:?}"),
            _ => {
                assert!(state.sites[1].unwrap().is_rubble);
                assert_eq!(state.players[0].hand, [card(name)]);
            }
        }
    }
}

// Codex, New Events Interrupt The Storyline: a Shark's fight interrupts an entry, and the entry's own
// remaining events follow in the same action.
#[test]
fn a_shark_that_interrupts_an_entry_loses_nothing_that_follows() {
    // Loot Goblin survives behind a Ward, and still finds its treasure.
    let mut state = realm();
    all_elements(&mut state);
    for sq in [1, 2, 6, 7] {
        site(&mut state, "Pond", sq);
    }
    put(&mut state, "Giant Shark", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Loot Goblin")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let goblin = state.units.iter().find(|u| u.card == card("Loot Goblin")).unwrap().id;
    unit_mut(&mut state, goblin).ward = true;
    settle_entry(&mut state);
    assert!(actions(&state, 1).iter().any(|a| matches!(a, Action::ChooseSquare { sq: Some(_) })), "places the treasure");

    // Army of the Dead leaves a Skeleton behind and goes on to attack.
    let mut state = realm();
    for sq in [0, 1, 2] {
        site(&mut state, "Pond", sq);
    }
    put(&mut state, "Giant Shark", 1, 0, Region::Surface);
    let army = put(&mut state, "Army of the Dead", 0, 1, Region::Surface);
    let boars = put(&mut state, "Wild Boars", 1, 2, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: army, dest: surface(2) });
    for _ in 0..10 {
        let player = state.action_player();
        let offers = actions(&state, player);
        if let Some(attack) = offers.iter().find(|a| matches!(a, Action::ChooseMoveAttack { target: Some(AttackTarget::Unit(id)), .. } if *id == boars)) {
            act(&mut state, player, *attack);
            break;
        }
        let next = offers.into_iter().find(|a| matches!(a,
            Action::OrderSummonSite { .. } | Action::Pursue { .. })).expect("an order or the attack");
        act(&mut state, player, next);
    }
    assert!(state.unit_index(boars).is_none(), "the Army attacked them");

    // A False Idol sees the tap even when the bearer dies during the hunt.
    let mut state = realm();
    for sq in [1, 2, 6, 7] {
        site(&mut state, "Pond", sq);
    }
    let sharks = [0, 1].map(|_| put(&mut state, "Giant Shark", 1, 7, Region::Surface));
    let army = put(&mut state, "Army of the Dead", 0, 2, Region::Surface);
    conjure_artifact_for(&mut state, "False Idol", 0, 2, Region::Surface, Some(army));
    state.players[1].spellbook.push(card("Foot Soldier"));
    // The engine compares the board after each action, so 1 has to come first.
    let soldier = put(&mut state, "Foot Soldier", 0, 4, Region::Surface);
    act(&mut state, 0, Action::MoveUnit { unit_id: soldier, dest: surface(9) });
    // The Giant Shark FAQ includes allies. Each moving hunter interrupts
    // the other. Only a warded hunter survives to strike the Army for 5.
    for (ward, wounds) in [(false, 0), (true, 0), (true, 3)] {
        let mut branch = state.clone();
        unit_mut(&mut branch, sharks[1]).ward = ward;
        unit_mut(&mut branch, army).damage = wounds;
        act(&mut branch, 0, Action::MoveUnit { unit_id: army, dest: surface(1) });
        // RB26.10 p. 31. The opponent orders both hunts before specifying a route.
        for unit_id in sharks {
            assert!(actions(&branch, 1).contains(&Action::ChooseUnit { unit_id }));
        }
        act(&mut branch, 1, Action::ChooseUnit { unit_id: sharks[1] });
        assert!(actions(&branch, 1).iter().any(|a| matches!(a, Action::Pursue { source_id, .. } if *source_id == sharks[1])));
        for _ in 0..10 {
            let player = branch.action_player();
            let Some(next) = actions(&branch, player).into_iter().find(|a| matches!(a,
                Action::OrderSummonSite { .. } | Action::Pursue { .. })) else { break };
            act(&mut branch, player, next);
        }
        assert!(sharks.iter().all(|&id| branch.unit_index(id).is_none()));
        assert!(!branch.has_pending_response(), "no choice between absent hunters");
        if wounds == 3 {
            assert!(branch.unit_index(army).is_none());
        } else {
            assert_eq!(unit(&branch, army).damage, if ward { 5 } else { 0 });
        }
        assert_eq!(branch.players[1].hand, [card("Foot Soldier")]);
    }
}

// Shackled Demon is "Disabled until an adjacent Spellcaster taps to release him", which is no Genesis.
// A disabled minion doesn't strike, so a Shark that fights him as he enters takes no damage.
#[test]
fn shackled_demon_is_disabled_before_a_shark_fights_him() {
    let mut state = realm();
    all_elements(&mut state);
    for sq in [1, 2] {
        site(&mut state, "Pond", sq);
    }
    let shark = put(&mut state, "Giant Shark", 1, 2, Region::Surface);
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card("Shackled Demon")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    assert_eq!((unit(&state, shark).sq, unit(&state, shark).damage), (1, 0));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Shackled Demon")]);

    // 1 tap by an adjacent Spellcaster still releases him.
    let mut state = realm();
    all_elements(&mut state);
    let wizard = put(&mut state, "Apprentice Wizard", 0, 6, Region::Surface);
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card("Shackled Demon")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let demon = state.units.iter().find(|u| u.card == card("Shackled Demon")).unwrap().id;
    assert!(unit(&state, demon).is_disabled());
    let release = actions(&state, 0).into_iter()
        .find(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == wizard)).unwrap();
    act(&mut state, 0, release);
    assert!(!unit(&state, demon).is_disabled());
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == wizard)));
}

// Codex, The Storyline: a site's trigger is on the storyline once the minion has entered, so a Genesis
// that then moves the minion doesn't save it.
#[test]
fn a_minion_that_rolls_on_still_meets_the_site_it_entered() {
    for (name, dies) in [("Bottomless Pit", true), ("Dark Alley", false)] {
        let mut start = realm();
        all_elements(&mut start);
        site(&mut start, name, 1);
        for sq in [6, 11] {
            site(&mut start, "Observatory", sq);
        }
        start.players[0].hand = vec![card("Hotwheel")];
        act(&mut start, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        for genesis_first in [true, false] {
            let mut state = start.clone();
            if let Some(order) = actions(&state, 0).into_iter()
                .filter(|a| matches!(a, Action::OrderGenesis { .. } | Action::OrderSummonSite { .. }))
                .find(|a| matches!(a, Action::OrderGenesis { .. }) == genesis_first)
            {
                act(&mut state, 0, order);
            }
            settle_entry(&mut state);
            let wheel = state.units.iter().find(|u| u.card == card("Hotwheel")).map(|u| (u.sq, u.stealth));
            assert_eq!(wheel, (!dies).then_some((11, true)), "{name}, Genesis first: {genesis_first}");
        }
    }
}

// Codex, Simultaneous Triggers: the aura's controller orders its triggers. The first one returns the Curse to
// hand, so they choose which minion it submerges.
#[test]
fn mariners_curse_controller_picks_which_entrant_it_submerges() {
    let mut start = realm();
    all_elements(&mut start);
    for sq in [2, 6] {
        site(&mut start, "Pond", sq);
    }
    enemy_curse(&mut start, 1);
    start.gain_mana(0, 20);
    start.players[0].hand = vec![card("Master Necromancer")];
    act(&mut start, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
    let offers = actions(&start, 1);
    assert_eq!(offers.len(), 2, "{offers:?}");
    let aura_id = start.auras.iter().find(|a| a.card == card("Mariner's Curse")).unwrap().id;
    for (sq, other) in [(2, 6), (6, 2)] {
        let mut state = start.clone();
        let unit_id = state.units.iter().find(|u| u.card == card("Skeleton") && u.sq == sq).unwrap().id;
        let first = Action::OrderSummonAura { unit_id, aura_id };
        assert!(offers.contains(&first));
        act(&mut state, 1, first);
        settle_entry(&mut state);
        let skeleton = |sq| state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == sq);
        assert!(!skeleton(sq), "submerged, and it can't live there");
        assert!(skeleton(other));
        assert_eq!(state.players[1].hand, [card("Mariner's Curse")]);
    }
}

// "Stealth, Ward, and Lance are changed to be triggered abilities when entering the realm, in the same timing
// window as Genesis abilities." So the opponent's triggers come first, and the active player's own come later.
#[test]
fn a_ward_or_lance_arrives_after_an_opponents_trigger() {
    let cast = |name: &str, shark_owner: u8| {
        let mut state = realm();
        all_elements(&mut state);
        for sq in [1, 2] {
            site(&mut state, "Pond", sq);
        }
        let shark = put(&mut state, "Giant Shark", shark_owner, 2, Region::Surface);
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card(name)];
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        settle_entry(&mut state);
        let minion = state.units.iter().find(|u| u.card == card(name)).copied();
        (unit(&state, shark).damage, minion.map(|u| u.damage))
    };
    // The opponent's Shark fights a Knight that has no Lance yet, and a Stag that has no Ward yet.
    assert_eq!(cast("Blue Knight", 1), (3, None));
    assert_eq!(cast("Sacred Stag", 1), (4, Some(5)), "its Deathrite waits for an answer");
    // Against the player's own Shark, their marks come first.
    assert_eq!(cast("Blue Knight", 0).0, 4);
    assert_eq!(cast("Sacred Stag", 0), (4, Some(0)));
}

// City of Traitors: "your opponent can cast minions to this site Stealthed." The thief's own Stealth is a trigger.
#[test]
fn a_thief_keeps_its_own_stealth_at_the_city_of_traitors() {
    for raised in [false, true] {
        let mut state = realm();
        all_elements(&mut state);
        site(&mut state, "Active Volcano", 10);
        state.sites[1] = Some(Site::played(card("City of Traitors"), 1, 1));
        site(&mut state, "Pond", 2);
        state.sites[1].as_mut().unwrap().flooded_at = Some(1);
        check_state_based(&mut state);
        // The Shark is weakened, so that the thief lives.
        let shark = put(&mut state, "Giant Shark", 1, 2, Region::Surface);
        unit_mut(&mut state, shark).power_mod = -4;
        state.gain_mana(0, 20);
        if raised {
            state.players[0].cemetery.push(card("Sneak Thief"));
            state.players[0].hand = vec![card("Raise Dead")];
            let caster_id = state.players[0].avatar_unit_id;
            act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
            act(&mut state, 0, Action::RaiseMinion { dest: surface(1) });
        } else {
            state.players[0].hand = vec![card("Sneak Thief")];
            act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        }
        settle_entry(&mut state);
        let thief = state.units.iter().find(|u| u.card == card("Sneak Thief")).unwrap();
        assert!(thief.damage > 0 && thief.stealth, "raised: {raised}, {} damage", thief.damage);
    }
}

// Codex, Enter and Simultaneous Triggers: a card watches an entry as it happens. A Genesis that floods the
// site afterwards doesn't make the minion enter the water.
#[test]
fn a_shark_ignores_a_minion_that_floods_the_land_it_entered() {
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Pond", 7);
    let shark = put(&mut state, "Giant Shark", 1, 7, Region::Surface);
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card("Great Old One")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface });
    act(&mut state, 0, Action::EndTurn);
    assert_eq!((unit(&state, shark).sq, unit(&state, shark).damage), (7, 0));

    // A Frog summoned to a new Croaking Swamp does enter the water, and the Shark fights it at once.
    let mut state = realm();
    site(&mut state, "Pond", 0);
    state.sites[1] = None;
    let shark = put(&mut state, "Giant Shark", 1, 0, Region::Surface);
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Croaking Swamp")];
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
    act(&mut state, 0, Action::ChooseSiteGenesisToken { source_sq: 1, region: Some(Region::Surface) });
    settle_entry(&mut state);
    assert_eq!(unit(&state, shark).sq, 1);
    assert!(!state.units.iter().any(|u| u.card.def().name.starts_with("Frog")));
}

// Rest in Peace: "Whenever a Spirit or Undead minion occupies affected land sites, burrow it." It needn't enter.
#[test]
fn rest_in_peace_burrows_an_undead_whose_water_site_becomes_land() {
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Pond", 7);
    let wight = put(&mut state, "Barrow Wight", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Rest in Peace")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
    assert_eq!(unit(&state, wight).region, Region::Surface);
    site(&mut state, "Valley", 7);
    let avatar = state.players[0].avatar_unit_id;
    move_only(&mut state, avatar, 1);
    assert_eq!(unit(&state, wight).region, Region::Underground);
}

// Each Skeleton enters the Den before Rest in Peace buries it, so the Den acts and returns to hand.
#[test]
fn rest_in_peace_waits_until_a_skeleton_has_entered_its_site() {
    let mut state = realm();
    all_elements(&mut state);
    state.gain_mana(0, 20);
    site(&mut state, "Old Mortimer's Den", 1);
    state.players[0].hand = vec![card("Rest in Peace"), card("Master Necromancer")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 1 });
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface });
    settle_orders(&mut state);
    assert!(state.players[0].hand.contains(&card("Old Mortimer's Den")), "{:?}", state.sites[1]);
}

// Land Deed FAQ: "You control the Rubble and your avatar will lose life if the Rubble takes damage, but the
// Rubble still doesn't provide mana." Mirror Realm FAQ, on controlled Rubble: "it can be attacked normally, you
// can play sites adjacent to it, it can be replaced by a site normally". Codex, Rubble: "controlled by no one".
#[test]
fn rubble_that_a_player_controls_plays_as_that_players_site() {
    let neutral = |state: &mut GameState, owner: u8, sq: u8| {
        state.sites[usize::from(sq)] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), owner, sq) });
    };
    let deed = |state: &mut GameState, bearer: u16| {
        let sq = unit(state, bearer).sq;
        conjure_artifact_for(state, "Land Deed", 0, sq, Region::Surface, Some(bearer));
        check_state_based(state);
    };

    // The Deed gives control, and only while it's there.
    let mut state = realm();
    neutral(&mut state, 1, 12);
    let bearer = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let (mana, affinity) = (state.available_mana(0), state.thresholds_of(0));
    assert!(state.site_owner_mask(0) & (1 << 12) == 0);
    deed(&mut state, bearer);
    assert!(state.site_owner_mask(0) & (1 << 12) != 0);
    assert_eq!((state.available_mana(0), state.thresholds_of(0)), (mana, affinity));
    assert!(state.site_owner_mask(1) & (1 << 12) == 0);
    state.artifacts.clear();
    check_state_based(&mut state);
    let rubble = state.sites[12].unwrap();
    assert!(rubble.is_rubble && state.site_owner_mask(0) & (1 << 12) == 0);

    // An enemy attacks it, and its controller loses the life.
    let mut state = realm();
    neutral(&mut state, 1, 5);
    let bearer = put(&mut state, "Foot Soldier", 1, 5, Region::Surface);
    unit_mut(&mut state, bearer).stealth = true;
    let raider = put(&mut state, "Raal Dromedary", 0, 6, Region::Surface);
    let raid = |state: &GameState| {
        let mut state = state.clone();
        act(&mut state, 0, Action::MoveUnit { unit_id: raider, dest: surface(5) });
        let attack = Action::ChooseMoveAttack { attacker_id: raider, target: Some(AttackTarget::Site) };
        actions(&state, 0).contains(&attack).then(|| {
            act(&mut state, 0, attack);
            if actions(&state, 1).contains(&Action::Defend { units: 0 }) {
                act(&mut state, 1, Action::Defend { units: 0 });
            }
            state.avatar_of(1).unwrap().life
        })
    };
    assert_eq!(raid(&state), None);
    let life = state.avatar_of(1).unwrap().life;
    deed(&mut state, bearer);
    assert_eq!(raid(&state), Some(life - 2));

    // The Worm keeps what it took, and its player builds next to it.
    let mut state = realm();
    neutral(&mut state, 1, 12);
    state.sites[13] = None;
    state.sites[8].as_mut().unwrap().controller = 1;
    assert!(state.legal_site_mask(0) & (1 << 13) == 0);
    put(&mut state, "Conqueror Worm", 0, 12, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    let site = state.sites[12].unwrap();
    assert!(!site.is_rubble && site.controller == 0 && state.site_owner_mask(0) & (1 << 12) != 0);
    // Square 13 is next to no other site of player 0's, and anyone may build on Rubble.
    assert!(state.legal_site_mask(0) & (1 << 13) != 0);
    assert!(state.legal_site_mask(1) & (1 << 12) != 0);

    // King Arthur: "Players can't control cards owned by other players."
    let mut state = realm();
    neutral(&mut state, 1, 12);
    let bearer = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    deed(&mut state, bearer);
    let arthur = put(&mut state, "King Arthur", 0, 2, Region::Surface);
    check_state_based(&mut state);
    assert!(state.sites[12].unwrap().is_rubble);
    let index = state.unit_index(arthur).unwrap();
    state.units.remove(index);
    check_state_based(&mut state);
    assert!(state.site_owner_mask(0) & (1 << 12) != 0);

    // A Mirror Realm that copied Rubble costs its controller life too.
    let mut state = realm();
    state.sites[12] = Some(Site { copy_card: Some(card("Mirror Realm")), ..Site::played(card("Rubble"), 1, 12) });
    let raider = put(&mut state, "Raal Dromedary", 0, 7, Region::Surface);
    let life = state.avatar_of(1).unwrap().life;
    act(&mut state, 0, Action::MoveUnit { unit_id: raider, dest: surface(12) });
    act(&mut state, 0, Action::ChooseMoveAttack { attacker_id: raider, target: Some(AttackTarget::Site) });
    if actions(&state, 1).contains(&Action::Defend { units: 0 }) {
        act(&mut state, 1, Action::Defend { units: 0 });
    }
    assert_eq!(state.avatar_of(1).unwrap().life, life - 2);
}

// Codex, Rubble: "In all other ways, Rubble is treated the same as any other site." Roots of Yggdrasil FAQ, on
// destroyed Rubble: "Nothing (it turns into more Rubble, and thus doesn't change)."
#[test]
fn cards_treat_controlled_rubble_as_a_site() {
    let claimed = |state: &mut GameState, controller: u8, sq: u8| {
        let mut rubble = Site::played(card("Rubble"), controller, sq);
        rubble.owner = 1 - controller;
        state.sites[usize::from(sq)] = Some(rubble);
    };
    let with = |name: &str| {
        let mut state = realm();
        all_elements(&mut state);
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card(name)];
        state
    };
    let cast_with = |state: &mut GameState, id: u16| {
        let cast = actions(state, 0).into_iter()
            .find(|a| matches!(a, Action::CastMagic { target_unit: Some(unit), .. } if *unit == id)).expect("an ally to choose");
        act(state, 0, cast);
    };

    // The strike of Ground Slam and Desecrate costs the Rubble's controller life.
    for (name, ally, power) in [("Ground Slam", "Raal Dromedary", 2), ("Desecrate", "Skeleton", 1)] {
        let mut state = with(name);
        claimed(&mut state, 1, 12);
        let ally = put(&mut state, ally, 0, 12, Region::Surface);
        let life = state.avatar_of(1).unwrap().life;
        cast_with(&mut state, ally);
        assert_eq!(state.avatar_of(1).unwrap().life, life - power, "{name}");
    }

    // Consecrate Wards it and may transform it.
    let mut state = with("Consecrate");
    claimed(&mut state, 0, 7);
    state.players[0].collection.push(card("Consecrated Ground"));
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    cast_with(&mut state, ally);
    act(&mut state, 0, Action::ChooseCard { card: Some(card("Consecrated Ground")) });
    let ground = state.sites[7].unwrap();
    assert!(ground.card == card("Consecrated Ground") && ground.ward && ground.controller == 0);

    // Consecrate FAQ: "If that site had no controller, no one will control the Consecrated Ground." When a Land
    // Deed that gave control leaves, the Ground is still a site: nobody builds on it, and Raze destroys it.
    let mut state = with("Consecrate");
    state.players[0].hand.push(card("Raze"));
    state.sites[7] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), 1, 7) });
    state.players[0].collection.push(card("Consecrated Ground"));
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    conjure_artifact_for(&mut state, "Land Deed", 0, 7, Region::Surface, Some(ally));
    check_state_based(&mut state);
    cast_with(&mut state, ally);
    act(&mut state, 0, Action::ChooseCard { card: Some(card("Consecrated Ground")) });
    state.artifacts.clear();
    check_state_based(&mut state);
    let ground = state.sites[7].as_mut().unwrap();
    assert!(ground.card == card("Consecrated Ground"));
    ground.ward = false;
    for player in [0, 1] {
        assert!(state.site_owner_mask(player) & (1 << 7) == 0 && state.legal_site_mask(player) & (1 << 7) == 0);
    }
    cast_with(&mut state, ally);
    assert_eq!(state.sites[7].unwrap().card, card("Rubble"));

    // The Great Drowning of Men floods the resulting Rubble. Corruptor Freak loses its Stealth when it deals damage.
    let mut state = with("The Great Drowning of Men");
    for sq in [3, 4, 5, 6] {
        site(&mut state, "Pond", sq);
    }
    claimed(&mut state, 1, 12);
    let soldier = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 12 });
    let freak = put(&mut state, "Corruptor Freak", 0, 7, Region::Surface);
    unit_mut(&mut state, freak).stealth = true;
    claimed(&mut state, 1, 7);
    let life = state.avatar_of(1).unwrap().life;
    act(&mut state, 0, Action::EndTurn);
    assert!(!unit(&state, freak).stealth);
    assert_eq!(state.avatar_of(1).unwrap().life, life - 2);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    act(&mut state, 1, Action::EndTurn);
    assert!(state.sites[12].unwrap().flooded_at.is_some() && state.unit_index(soldier).is_none());

    // Destroyed Rubble is replaced by new Rubble, which nobody controls and which isn't flooded.
    let mut state = with("Raze");
    claimed(&mut state, 1, 2);
    state.sites[2].as_mut().unwrap().flooded_at = Some(1);
    let target = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let mut roots = state.clone();
    cast_with(&mut state, target);
    // Roots of Yggdrasil destroys all sites, Rubble included.
    site(&mut roots, "Roots of Yggdrasil", 4);
    let on_roots = put(&mut roots, "Foot Soldier", 0, 4, Region::Surface);
    cast_with(&mut roots, on_roots);
    for state in [state, roots] {
        assert!(state.site_owner_mask(1) & (1 << 2) == 0);
        let rubble = state.sites[2].unwrap();
        assert!(rubble.card == card("Rubble") && rubble.is_rubble && rubble.flooded_at.is_none());
    }

    // Vindictive Nation answers an opponent who destroys its controller's Rubble.
    for (controller, loss) in [(1, 7), (0, 0)] {
        let mut state = with("Raze");
        claimed(&mut state, controller, 2);
        state.sites[7] = Some(Site::played(card("Vindictive Nation"), 1, 7));
        let target = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
        let life = state.avatar_of(0).unwrap().life;
        cast_with(&mut state, target);
        assert_eq!(state.avatar_of(0).unwrap().life, life - loss);
    }
}

// Consecrate and Desecrate FAQs. The new Ground keeps the site's lack of a controller.
#[test]
fn transforming_neutral_rubble_keeps_it_uncontrolled_without_banishing_a_token() {
    for (spell, ally, form) in [
        ("Consecrate", "Foot Soldier", "Consecrated Ground"),
        ("Desecrate", "Skeleton", "Desecrated Ground"),
    ] {
        let mut state = realm();
        all_elements(&mut state);
        state.sites[7] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), 1, 7) });
        let id = put(&mut state, ally, 0, 7, Region::Surface);
        state.players[0].hand.push(card(spell));
        state.players[0].collection.push(card(form));
        let cast = actions(&state, 0).into_iter().find(|action| {
            matches!(action, Action::CastMagic { target_unit: Some(unit), .. } if *unit == id)
        }).unwrap();
        act(&mut state, 0, cast);
        assert_eq!(state.sites[7].unwrap().ward, spell == "Consecrate");
        let mut skipped = state.clone();
        act(&mut skipped, 0, Action::ChooseCard { card: None });
        assert_eq!(skipped.sites[7].unwrap().card, card("Rubble"));
        assert_eq!(skipped.players[0].collection, [card(form)]);
        act(&mut state, 0, Action::ChooseCard { card: Some(card(form)) });
        let site = state.sites[7].unwrap();
        assert_eq!(site.card, card(form));
        assert_eq!(site.ward, spell == "Consecrate");
        let evil = put(&mut state, "Skeleton", 1, 7, Region::Surface);
        assert_eq!(state.unit_power(unit(&state, evil)), if spell == "Consecrate" { 0 } else { 2 });
        sorcery_engine::ecs::query::validate_world(sorcery_engine::ecs::query::View::new(&state)).unwrap();
        assert!(state.players[0].collection.is_empty());
        for player in [0, 1] {
            assert_eq!(state.site_owner_mask(player) & (1 << 7), 0);
            assert_eq!(state.legal_site_mask(player) & (1 << 7), 0);
            assert_eq!(state.avatar_of(player).unwrap().life, 20);
            assert!(state.players[usize::from(player)].banished.is_empty());
        }
    }
}

// Codex, Storyline. An ability already on the storyline survives its source being silenced.
#[test]
fn dark_alley_hides_its_first_entrant_even_when_its_genesis_silences_the_site() {
    for name in ["Full-tilt Goliaths", "Sinterfee"] {
        let mut state = realm();
        all_elements(&mut state);
        site(&mut state, "Dark Alley", 1);
        state.players[0].hand.push(card(name));
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
        let id = state.units.iter().find(|u| u.card == card(name)).unwrap().id;
        if actions(&state, 0).contains(&Action::OrderGenesis { unit_id: id }) {
            act(&mut state, 0, Action::OrderGenesis { unit_id: id });
        }
        if name == "Sinterfee" {
            act(&mut state, 0, Action::ChooseSquare { sq: Some(1) });
        }
        assert!(state.site_is_silenced(1), "{name}");
        assert!(unit(&state, id).stealth, "{name}");
        assert!(state.sites[1].unwrap().first_entry_spent);
    }
}

// Codex, Simultaneous Triggers. A site waits for the Wizard's entire Genesis.
#[test]
fn one_shot_wizard_aims_and_resolves_its_shot_before_the_pit_acts() {
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Bottomless Pit", 1);
    let enemy = put(&mut state, "Bosk Troll", 1, 2, Region::Surface);
    state.players[0].hand.push(card("One-shot Wizard"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let id = state.units.iter().find(|u| u.card == card("One-shot Wizard")).unwrap().id;
    act(&mut state, 0, Action::OrderGenesis { unit_id: id });
    act(&mut state, 0, Action::ChooseEntity { entity_id: Some(id) });
    assert!(state.unit_index(id).is_some(), "aim before the Pit acts");
    act(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::East });
    assert_eq!(unit(&state, enemy).damage, 1);
    assert!(state.unit_index(id).is_none());
    assert!(!state.has_pending_response());
}

// Codex, Source is No Longer in the Realm. The Curse is the source, not the entrant.
#[test]
fn mariners_curse_returns_after_another_site_kills_the_entrant() {
    let mut state = realm();
    all_elements(&mut state);
    site(&mut state, "Pond", 1);
    site(&mut state, "Old Mortimer's Den", 2);
    site(&mut state, "Valley", 5);
    site(&mut state, "Valley", 6);
    state.players[0].hand = vec![card("Mariner's Curse"), card("Mountain Giant")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 1 });
    state.gain_mana(0, 20);
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    let id = state.units.iter().find(|u| u.card == card("Mountain Giant")).unwrap().id;
    act(&mut state, 0, Action::OrderSummonSite { unit_id: id, sq: 2, granted: false });
    settle_entry(&mut state);
    assert!(state.unit_index(id).is_none());
    assert!(state.players[0].hand.contains(&card("Old Mortimer's Den")));
    assert!(state.players[0].hand.contains(&card("Mariner's Curse")));
}

// Kairos FAQ. A new token stays in the realm and cannot stand in for its archived original.
#[test]
fn a_locust_copy_cannot_inherit_the_archived_locusts_identity() {
    let mut state = realm();
    all_elements(&mut state);
    let original = put(&mut state, "Locusts of Illyria", 0, 7, Region::Surface);
    state.players[0].hand = vec![card("Kairos the Archivist")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface });
    let kairos = state.units.iter().find(|u| u.card == card("Kairos the Archivist")).unwrap().id;
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, Action::ChooseDestination { dest: surface(12) });
    let copy = state.units.iter().find(|u| u.card == card("Locusts of Illyria") && u.id != original).unwrap().id;
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    sorcery_engine::effects::kill_unit_id(&mut state, original);
    check_state_based(&mut state);
    sorcery_engine::effects::kill_unit_id(&mut state, kairos);
    check_state_based(&mut state);
    sorcery_engine::ecs::query::validate_world(sorcery_engine::ecs::query::View::new(&state)).unwrap();
    assert_eq!(unit(&state, original).sq, 7);
    assert_eq!(unit(&state, copy).sq, 12);
    assert!(!state.players[0].cemetery.contains(&card("Locusts of Illyria")));
}
