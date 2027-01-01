use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, check_state_based,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn realm() -> GameState {
    realm_with_avatar("Avatar of Earth")
}

fn realm_with_avatar(avatar: &str) -> GameState {
    let deck = || DeckSpec {
        avatar: card(avatar),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Bosk Troll"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        let owner = if sq < 10 { 0 } else { 1 };
        state.sites[sq as usize] = Some(Site::played(card("Valley"), owner, sq));
    }
    for (player, sq) in [(0usize, 0u8), (1, 19)] {
        let idx = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[idx].sq = sq;
    }
    check_state_based(&mut state);
    state
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    let offers = expand_actions_with(state, player, registry);
    assert!(offers.contains(&action), "{action:?} not in {offers:?}");
    apply_action_with::<true, _>(state, player, action, registry, &mut Vec::new()).unwrap();
}

fn offered(state: &GameState, registry: &StaticScriptRegistry, player: u8, action: &Action) -> bool {
    expand_actions_with(state, player, registry).contains(action)
}

fn mv(unit_id: u16, sq: u8) -> Action {
    Action::MoveUnit {
        unit_id,
        dest: surface(sq),
    }
}

fn idx(state: &GameState, id: u16) -> usize {
    state.unit_index(id).unwrap()
}

fn pass_turn(state: &mut GameState, registry: &StaticScriptRegistry) {
    act(state, registry, state.active_player, Action::EndTurn);
    act(
        state,
        registry,
        state.active_player,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
}

// ---------------------------------------------------------------------------
// Mountain Pass
// ---------------------------------------------------------------------------

#[test]
fn mountain_pass_avatar_alone_does_not_bar_ground_entry() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[19] = Some(Site::played(card("Mountain Pass"), 1, 19));
    let attacker = summon_token_at(&mut state, "Bosk Troll", 0, 18, Region::Surface).unwrap();
    state.turn = 6;
    assert!(offered(&state, &registry, 0, &mv(attacker, 19)));
    summon_token_at(&mut state, "Bosk Troll", 1, 19, Region::Surface).unwrap();
    assert!(!offered(&state, &registry, 0, &mv(attacker, 19)));
}

#[test]
fn mountain_pass_blocks_only_ground_entry_onto_an_occupied_pass() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Mountain Pass"), 0, 2));
    let first = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
    let flyer = summon_token_at(&mut state, "Sacred Scarabs", 0, 7, Region::Surface).unwrap();
    state.turn = 6;

    // An empty Pass admits a ground minion; the entrant then bars the next one.
    assert!(offered(&state, &registry, 0, &mv(first, 2)));
    assert!(offered(&state, &registry, 0, &mv(flyer, 2)));
    act(&mut state, &registry, 0, mv(first, 2));
    assert!(!offered(&state, &registry, 0, &mv(second, 2)));
    assert!(
        apply_action_with::<false, _>(&mut state, 0, mv(second, 2), &registry, &mut Vec::new())
            .is_err()
    );
    assert_eq!(state.units[idx(&state, second)].sq, 3);

    // Airborne minions still enter the occupied Pass.
    assert!(offered(&state, &registry, 0, &mv(flyer, 2)));
}

#[test]
fn mountain_pass_does_not_stop_summoning_voidwalking_or_avatar_presence() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Mountain Pass"), 0, 2));
    state.sites[3] = None;
    summon_token_at(&mut state, "Skeleton", 1, 2, Region::Surface).unwrap();
    let walker = summon_token_at(&mut state, "Vril Revenant", 0, 3, Region::Void).unwrap();
    state.turn = 6;
    // Entering from the void is not moving on the ground.
    assert!(offered(&state, &registry, 0, &mv(walker, 2)));

    // Summoning onto the occupied Pass is allowed.
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Bosk Troll")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    );
    assert_eq!(
        state
            .units
            .iter()
            .filter(|u| u.sq == 2 && u.region == Region::Surface && !u.is_avatar)
            .count(),
        2
    );
}

#[test]
fn mountain_pass_avatar_atop_does_not_count_as_a_minion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Mountain Pass"), 0, 1));
    let avatar = state.players[0].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 1;
    let walker = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    assert!(offered(&state, &registry, 0, &mv(walker, 1)));
}

#[test]
fn mountain_pass_adjacent_minions_cannot_defend_a_pass_the_attacker_already_occupies() {
    let registry = StaticScriptRegistry::build();
    for (site, defended) in [("Mountain Pass", false), ("Valley", true)] {
        let mut state = realm();
        state.sites[12] = Some(Site::played(card(site), 1, 12));
        let attacker = summon_token_at(&mut state, "Bladderblimp", 0, 7, Region::Surface).unwrap();
        summon_token_at(&mut state, "Bosk Troll", 1, 13, Region::Surface).unwrap();
        state.turn = 6;
        let life = state.avatar_of(1).unwrap().life;
        act(&mut state, &registry, 0, mv(attacker, 12));
        act(
            &mut state,
            &registry,
            0,
            Action::ChooseMoveAttack {
                attacker_id: attacker,
                target: Some(sorcery_engine::engine::AttackTarget::Site),
            },
        );
        assert_eq!(state.is_combat_pending(), defended, "{site}");
        if !defended {
            assert_eq!(state.avatar_of(1).unwrap().life, life - 3);
        }
    }
}

// ---------------------------------------------------------------------------
// Dread Thicket
// ---------------------------------------------------------------------------

fn thicket_attack(
    state: &mut GameState,
    registry: &StaticScriptRegistry,
    attacker: u16,
) -> bool {
    act(state, registry, 0, mv(attacker, 3));
    act(
        state,
        registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: attacker,
            target: Some(sorcery_engine::engine::AttackTarget::Site),
        },
    );
    state.is_combat_pending()
}

fn thicket_realm() -> GameState {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Dread Thicket"), 0, 2));
    state.sites[3] = Some(Site::played(card("Valley"), 1, 3));
    summon_token_at(&mut state, "Bosk Troll", 1, 4, Region::Surface).unwrap();
    state
}

#[test]
fn dread_thicket_leaves_the_second_attack_out_of_it_defendable() {
    let registry = StaticScriptRegistry::build();
    let mut state = thicket_realm();
    let first = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    let life = state.avatar_of(1).unwrap().life;
    assert!(!thicket_attack(&mut state, &registry, first));
    assert_eq!(state.avatar_of(1).unwrap().life, life - 3);
    // The second attack out of the Thicket in the same turn can be defended.
    assert!(thicket_attack(&mut state, &registry, second));
    // An attack that did not start at the Thicket was never covered.
    let mut other = thicket_realm();
    let walker = summon_token_at(&mut other, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    other.turn = 6;
    act(&mut other, &registry, 0, mv(walker, 3));
    act(
        &mut other,
        &registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: walker,
            target: Some(sorcery_engine::engine::AttackTarget::Site),
        },
    );
    assert!(other.is_combat_pending());
}

#[test]
fn dread_thicket_resets_each_turn_and_needs_to_be_unsilenced() {
    let registry = StaticScriptRegistry::build();
    let mut state = thicket_realm();
    let first = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    assert!(!thicket_attack(&mut state, &registry, first));
    pass_turn(&mut state, &registry);
    pass_turn(&mut state, &registry);
    assert_eq!(state.active_player, 0);
    assert!(!thicket_attack(&mut state, &registry, second));

    let mut silenced = thicket_realm();
    silenced.sites[2].as_mut().unwrap().silenced = true;
    let attacker = summon_token_at(&mut silenced, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    silenced.turn = 6;
    assert!(thicket_attack(&mut silenced, &registry, attacker));
}

#[test]
fn dread_thicket_only_covers_attacks_made_after_exactly_one_step_away() {
    let registry = StaticScriptRegistry::build();
    let mut state = thicket_realm();
    state.sites[4] = Some(Site::played(card("Valley"), 1, 4));
    summon_token_at(&mut state, "Bosk Troll", 1, 9, Region::Surface).unwrap();
    let runner = summon_token_at(&mut state, "Snallygaster", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    // Two steps out of the Thicket: the attack that follows can be defended.
    let way = expand_actions_with(&state, 0, &registry).into_iter().find(|action| {
        matches!(action, Action::MoveByPath { unit_id, path, .. } if *unit_id == runner && path.steps().eq([surface(3), surface(4)]))
    });
    act(&mut state, &registry, 0, way.expect("the Thicket makes the route a choice"));
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: runner,
            target: Some(sorcery_engine::engine::AttackTarget::Site),
        },
    );
    assert!(state.is_combat_pending());
}

// ---------------------------------------------------------------------------
// Hillside Chapel
// ---------------------------------------------------------------------------

fn play_chapel(state: &mut GameState, registry: &StaticScriptRegistry) {
    state.sites[2] = None;
    state.players[0].hand.push(card("Hillside Chapel"));
    let hand_idx = state.players[0].hand.len() - 1;
    act(state, registry, 0, Action::AvatarPlaySite { hand_idx, sq: 2 });
}

#[test]
fn hillside_chapel_wards_an_already_tapped_ally_and_charges_one() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.gain_mana(0, 3);
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    let slot = idx(&state, ally);
    state.units[slot].tapped = true;
    let before = state.available_mana(0);
    play_chapel(&mut state, &registry);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(ally) });
    let unit = &state.units[idx(&state, ally)];
    assert!(unit.tapped && unit.ward);
    assert_eq!(state.available_mana(0), before - 1);
}

#[test]
fn hillside_chapel_offers_only_nearby_allied_minions_and_can_decline() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.gain_mana(0, 3);
    let near = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Bosk Troll", 0, 9, Region::Surface).unwrap();
    let avatar = state.players[0].avatar_unit_id;
    let before = state.available_mana(0);
    play_chapel(&mut state, &registry);
    let offers = expand_actions_with(&state, 0, &registry);
    for (id, expected) in [(near, true), (enemy, false), (far, false), (avatar, false)] {
        assert_eq!(
            offers.contains(&Action::ChooseEntity { entity_id: Some(id) }),
            expected,
            "{id}"
        );
    }
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: None });
    let unit = &state.units[idx(&state, near)];
    assert!(!unit.tapped && !unit.ward);
    assert_eq!(state.available_mana(0), before);
}

#[test]
fn hillside_chapel_taps_but_cannot_ward_an_evil_minion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.gain_mana(0, 3);
    let skeleton = summon_token_at(&mut state, "Skeleton", 0, 1, Region::Surface).unwrap();
    play_chapel(&mut state, &registry);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseEntity { entity_id: Some(skeleton) },
    );
    let unit = &state.units[idx(&state, skeleton)];
    assert!(unit.tapped && !unit.ward);
}

// ---------------------------------------------------------------------------
// Aaj-kegon Ghost Crabs
// ---------------------------------------------------------------------------

fn power(state: &GameState, id: u16) -> i16 {
    state.unit_attack(&state.units[idx(state, id)])
}

#[test]
fn ghost_crabs_count_only_voids_in_their_own_row() {
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    // Voids in rows 0, 2 and 3 never count; row 1 holds the crabs.
    for sq in [1, 2, 12, 13, 18] {
        state.sites[sq] = None;
    }
    state.sites[5] = None;
    let crabs = summon_token_at(&mut state, "Aaj-kegon Ghost Crabs", 0, 6, Region::Surface).unwrap();
    assert_eq!(power(&state, crabs), 1);
    state.sites[9] = None;
    assert_eq!(power(&state, crabs), 2);
    state.sites[3] = None;
    state.sites[14] = None;
    assert_eq!(power(&state, crabs), 2);
    state.sites[9] = Some(Site::played(card("Valley"), 0, 9));
    assert_eq!(power(&state, crabs), 1);
}

#[test]
fn ghost_crabs_lose_power_when_silenced_and_keep_printed_keywords_otherwise() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    state.sites[8] = None;
    state.sites[9] = None;
    let crabs = summon_token_at(&mut state, "Aaj-kegon Ghost Crabs", 0, 6, Region::Surface).unwrap();
    assert_eq!(power(&state, crabs), 2);
    let keywords = state.unit_keywords(&state.units[idx(&state, crabs)]);
    assert!(keywords.has(Keywords::SUBMERGE) && keywords.has(Keywords::VOIDWALK));
    let slot = idx(&state, crabs);
    state.units[slot].silenced = true;
    assert_eq!(power(&state, crabs), 0);
    let keywords = state.unit_keywords(&state.units[idx(&state, crabs)]);
    assert!(!keywords.has(Keywords::SUBMERGE) && !keywords.has(Keywords::VOIDWALK));
}

#[test]
fn ghost_crabs_step_into_the_void_and_submerge_with_their_keywords() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    state.sites[7] = None;
    state.sites[9] = None;
    let crabs = summon_token_at(&mut state, "Aaj-kegon Ghost Crabs", 0, 6, Region::Surface).unwrap();
    state.turn = 6;
    let void_step = Action::MoveUnit { unit_id: crabs, dest: Loc { sq: 7, region: Region::Void } };
    assert!(offered(&state, &registry, 0, &void_step));
    let dive = Action::MoveUnit {
        unit_id: crabs,
        dest: Loc {
            sq: 6,
            region: Region::Underwater,
        },
    };
    assert!(offered(&state, &registry, 0, &dive));
    act(&mut state, &registry, 0, dive);
    assert_eq!(state.units[idx(&state, crabs)].region, Region::Underwater);
    assert_eq!(power(&state, crabs), 2);
}

// ---------------------------------------------------------------------------
// Bladderblimp
// ---------------------------------------------------------------------------

#[test]
fn bladderblimp_in_a_corner_counts_silenced_sites_but_not_voids_or_wrapped_squares() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    // Nearby squares of the corner 0 are 0, 1, 5 and 6; the far corner 19 and the edges stay out.
    state.sites[1] = None;
    state.sites[5].as_mut().unwrap().silenced = true;
    state.sites[6].as_mut().unwrap().controller = 1;
    state.sites[4].as_mut().unwrap().controller = 1;
    state.sites[15].as_mut().unwrap().controller = 0;
    let blimp = summon_token_at(&mut state, "Bladderblimp", 0, 0, Region::Surface).unwrap();
    for player in 0..2 {
        let avatar = state.players[player].avatar_unit_id;
        let slot = idx(&state, avatar);
        state.units[slot].life = 10;
    }
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, blimp, 10);
    sorcery_engine::engine::check_state_based_with::<false, _>(
        &mut state,
        &registry,
        &mut Vec::new(),
    );
    assert!(state.unit_index(blimp).is_none());
    // Player 0: the site at 0 and the silenced one at 5; player 1: the site at 6.
    assert_eq!(state.avatar_of(0).unwrap().life, 8);
    assert_eq!(state.avatar_of(1).unwrap().life, 9);
}

// ---------------------------------------------------------------------------
// Death Knight
// ---------------------------------------------------------------------------

#[test]
fn death_knight_buffs_only_nearby_undead_allies_and_not_while_silenced_or_disabled() {
    let mut state = realm();
    let knight = summon_token_at(&mut state, "Death Knight", 0, 6, Region::Surface).unwrap();
    let wight = summon_token_at(&mut state, "Barrow Wight", 0, 7, Region::Surface).unwrap();
    let far_wight = summon_token_at(&mut state, "Barrow Wight", 0, 9, Region::Surface).unwrap();
    let troll = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    assert_eq!(power(&state, wight), 3);
    assert_eq!(power(&state, far_wight), 2);
    assert_eq!(power(&state, troll), 3);
    assert_eq!(power(&state, knight), 3);

    let slot = idx(&state, knight);
    state.units[slot].silenced = true;
    assert_eq!(power(&state, wight), 2);
    state.units[slot].silenced = false;
    state.units[slot].disabled = true;
    assert_eq!(power(&state, wight), 2);
    state.units[slot].disabled = false;
    assert_eq!(power(&state, wight), 3);

    // The buff is not a one-way grant: an enemy Death Knight does not help this side.
    let enemy_knight = summon_token_at(&mut state, "Death Knight", 1, 12, Region::Surface).unwrap();
    assert_eq!(power(&state, wight), 3);
    assert_eq!(power(&state, enemy_knight), 3);
}

// ---------------------------------------------------------------------------
// Highland Clansmen and Horn of Caerleon
// ---------------------------------------------------------------------------

fn has_charge(state: &GameState, id: u16) -> bool {
    use sorcery_engine::cards::Keywords;
    state
        .unit_keywords(&state.units[idx(state, id)])
        .has(Keywords::CHARGE)
}

#[test]
fn highland_clansmen_move_and_attack_the_turn_they_arrive_unless_silenced() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    state.gain_mana(0, 8);
    let target = summon_token_at(&mut state, "Foot Soldier", 1, 3, Region::Surface).unwrap();
    let slot = idx(&state, target);
    state.units[slot].tapped = true;
    state.players[0].hand = vec![card("Highland Clansmen"), card("Highland Clansmen")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    );
    let clansman = state
        .units
        .iter()
        .find(|unit| unit.card == card("Highland Clansmen"))
        .unwrap()
        .id;
    assert!(has_charge(&state, clansman));
    act(&mut state, &registry, 0, mv(clansman, 3));
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: clansman,
            target: Some(sorcery_engine::engine::AttackTarget::Unit(target)),
        },
    );
    assert!(state.unit_index(target).is_none(), "the tapped soldier takes 5");
    assert!(state.units[idx(&state, clansman)].tapped);

    let mut state = realm();
    let silenced = summon_token_at(&mut state, "Highland Clansmen", 0, 2, Region::Surface).unwrap();
    let slot = idx(&state, silenced);
    state.units[slot].silenced = true;
    assert!(!has_charge(&state, silenced));
    assert!(!offered(&state, &registry, 0, &mv(silenced, 3)));
    state.turn += 1;
    assert!(offered(&state, &registry, 0, &mv(silenced, 3)));
}

#[test]
fn horn_of_caerleon_covers_only_nearby_minions_and_travels_with_its_bearer() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Spire"), 0, 6));
    let bearer = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let slot = idx(&state, bearer);
    state.units[slot].entered_turn = 1;
    state.players[0].hand = vec![card("Horn of Caerleon")];
    state.gain_mana(0, 6);
    act(
        &mut state,
        &registry,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: bearer,
        },
    );
    let kept = summon_token_at(&mut state, "Foot Soldier", 0, 0, Region::Surface).unwrap();
    let leaving = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
    let outside = summon_token_at(&mut state, "Foot Soldier", 0, 8, Region::Surface).unwrap();
    assert!(has_charge(&state, kept) && has_charge(&state, leaving));
    assert!(!has_charge(&state, outside));
    // The Horn moves with the bearer, so the covered minions change.
    act(&mut state, &registry, 0, mv(bearer, 5));
    assert!(has_charge(&state, kept));
    assert!(!has_charge(&state, leaving));
    assert!(has_charge(&state, bearer));
}

// ---------------------------------------------------------------------------
// Boil
// ---------------------------------------------------------------------------

fn cast_boil(state: &mut GameState, registry: &StaticScriptRegistry, sq: u8) {
    state.sites[1] = Some(Site::played(card("Wasteland"), 0, 1));
    state.sites[5] = Some(Site::played(card("Wasteland"), 0, 5));
    state.gain_mana(0, 6);
    state.players[0].hand = vec![card("Boil")];
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        registry,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(sq),
            target_unit: None,
        },
    );
}

#[test]
fn boil_destroys_every_minion_at_the_water_site_but_spares_avatars_and_wards() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 1, 6));
    let own = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let warded = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let slot = idx(&state, warded);
    state.units[slot].ward = true;
    let neighbour = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let avatar = state.players[1].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 6;
    cast_boil(&mut state, &registry, 6);
    assert!(state.unit_index(own).is_none(), "Boil destroys the caster's own minions too");
    assert!(state.unit_index(enemy).is_none());
    let warded = &state.units[idx(&state, warded)];
    assert!(!warded.ward, "the Ward breaks instead of the destruction");
    assert!(state.unit_index(neighbour).is_some());
    assert!(state.unit_index(avatar).is_some());
}

#[test]
fn boil_cannot_target_a_land_site_or_a_water_site_beyond_two_steps() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 1, 6));
    state.sites[15] = Some(Site::played(card("Pond"), 1, 15));
    state.sites[1] = Some(Site::played(card("Wasteland"), 0, 1));
    state.sites[5] = Some(Site::played(card("Wasteland"), 0, 5));
    state.gain_mana(0, 6);
    state.players[0].hand = vec![card("Boil")];
    let caster_id = state.players[0].avatar_unit_id;
    let cast = |sq| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(sq),
        target_unit: None,
    };
    assert!(offered(&state, &registry, 0, &cast(6)));
    assert!(!offered(&state, &registry, 0, &cast(15)), "three steps away");
    assert!(!offered(&state, &registry, 0, &cast(2)), "a land site");
}

// ---------------------------------------------------------------------------
// Boulevard of Bones
// ---------------------------------------------------------------------------

fn play_site_as(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, name: &str, sq: u8) {
    state.sites[usize::from(sq)] = None;
    state.players[usize::from(player)].hand = vec![card(name)];
    let hand_idx = 0;
    let avatar = state.players[usize::from(player)].avatar_unit_id;
    let slot = idx(state, avatar);
    state.units[slot].tapped = false;
    act(state, registry, player, Action::AvatarPlaySite { hand_idx, sq });
}

fn skeletons(state: &GameState) -> Vec<(u8, u8)> {
    let mut found: Vec<_> = state
        .units
        .iter()
        .filter(|unit| unit.card == card("Skeleton"))
        .map(|unit| (unit.sq, unit.controller))
        .collect();
    found.sort_unstable();
    found
}

#[test]
fn boulevard_of_bones_answers_only_orthogonally_adjacent_site_plays_for_its_controller() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Boulevard of Bones"), 0, 12));
    // A diagonal and a distant site play leave it alone.
    play_site_as(&mut state, &registry, 0, "Valley", 6);
    play_site_as(&mut state, &registry, 0, "Valley", 2);
    assert!(skeletons(&state).is_empty());
    // An orthogonal one summons a Skeleton on the played square for the Boulevard's controller.
    play_site_as(&mut state, &registry, 0, "Valley", 7);
    assert_eq!(skeletons(&state), [(7, 0)]);

    // An opponent's site play counts too, and the Skeleton still belongs to the Boulevard's controller.
    pass_turn(&mut state, &registry);
    play_site_as(&mut state, &registry, 1, "Valley", 13);
    assert_eq!(skeletons(&state), [(7, 0), (13, 0)]);
}

// Dark Alley hides the first minion that enters it, a summoned Skeleton included.
#[test]
fn dark_alley_gives_stealth_to_the_skeleton_a_boulevard_of_bones_summons_there() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Boulevard of Bones"), 0, 12));
    play_site_as(&mut state, &registry, 0, "Dark Alley", 7);
    assert_eq!(skeletons(&state), [(7, 0)]);
    assert!(state.units.iter().any(|unit| unit.card == card("Skeleton") && unit.stealth));
}

// "The first minion that enters here" counts for each Dark Alley, not for the square it's on.
#[test]
fn a_second_dark_alley_on_the_same_square_hides_its_own_first_minion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Boulevard of Bones"), 0, 12));
    play_site_as(&mut state, &registry, 0, "Dark Alley", 7);
    state.sites[7] = None;
    pass_turn(&mut state, &registry);
    pass_turn(&mut state, &registry);
    play_site_as(&mut state, &registry, 0, "Dark Alley", 7);
    assert!(state.units.iter().any(|unit| unit.card == card("Skeleton") && unit.stealth), "the new Alley's first minion");
}

#[test]
fn boulevard_of_bones_triggers_for_another_boulevard_and_for_each_adjacent_boulevard() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Boulevard of Bones"), 0, 12));
    state.sites[14] = Some(Site::played(card("Boulevard of Bones"), 1, 14));
    play_site_as(&mut state, &registry, 0, "Boulevard of Bones", 13);
    // The new Boulevard is another site to both neighbours but not to itself.
    assert_eq!(skeletons(&state), [(13, 0), (13, 1)]);
}

#[test]
fn boulevard_of_bones_ignores_rubble_created_in_place() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with_avatar("Geomancer");
    state.sites[12] = Some(Site::played(card("Boulevard of Bones"), 0, 12));
    let avatar = state.players[0].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 8;
    state.sites[13] = None;
    // The only empty square near the Geomancer is 13, so the Rubble appears there at once.
    play_site_as(&mut state, &registry, 0, "Valley", 9);
    assert!(state.sites[13].unwrap().is_rubble);
    assert!(skeletons(&state).is_empty(), "rubble is created in place, not played");
}

// ---------------------------------------------------------------------------
// Fields of Phyxis
// ---------------------------------------------------------------------------

fn silenced_squares(state: &GameState) -> Vec<u8> {
    (0..20u8)
        .filter(|&sq| state.sites[usize::from(sq)].is_some() && state.site_is_silenced(sq))
        .collect()
}

#[test]
fn fields_of_phyxis_silences_only_the_site_in_front_of_its_controller() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Fields of Phyxis"), 0, 7));
    assert_eq!(silenced_squares(&state), [12]);
    // The opponent's Fields faces the other way.
    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    state.sites[12] = Some(Site::played(card("Fields of Phyxis"), 1, 12));
    assert_eq!(silenced_squares(&state), [7]);
    // Nothing is in front of the last row, and an empty square has nothing to silence.
    state.sites[12] = Some(Site::played(card("Valley"), 1, 12));
    state.sites[17] = Some(Site::played(card("Fields of Phyxis"), 0, 17));
    assert!(silenced_squares(&state).is_empty());
    state.sites[12] = None;
    state.sites[7] = Some(Site::played(card("Fields of Phyxis"), 0, 7));
    assert!(silenced_squares(&state).is_empty());
}

#[test]
fn fields_of_phyxis_stops_when_silenced_or_removed_and_older_fields_win() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Fields of Phyxis"), 0, 7));
    state.sites[12] = Some(Site::played(card("Fields of Phyxis"), 0, 12));
    state.sites[17] = Some(Site::played(card("Valley"), 0, 17));
    state.sites[7].as_mut().unwrap().entered_at = 1;
    state.sites[12].as_mut().unwrap().entered_at = 2;
    // The older Fields silences the newer one before it can act, so 17 keeps its abilities.
    assert_eq!(silenced_squares(&state), [12]);
    // If the lower Fields is older, it silences the site in front of it before it is silenced itself.
    state.sites[7].as_mut().unwrap().entered_at = 3;
    assert_eq!(silenced_squares(&state), [12, 17]);
    // Destroying a Fields frees its target.
    state.sites[12] = Some(Site::played(card("Valley"), 0, 12));
    assert_eq!(silenced_squares(&state), [12]);
    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    assert!(silenced_squares(&state).is_empty());
}

// ---------------------------------------------------------------------------
// Landmass
// ---------------------------------------------------------------------------

fn landmass_realm() -> GameState {
    let mut state = realm();
    state.sites[3] = None;
    state.sites[4] = None;
    state.players[0].atlas.push(card("Bonfire"));
    state.players[0].hand = vec![card("Landmass"), card("Pond"), card("Valley")];
    let spellbook_top = state.players[0].spellbook.len();
    assert!(spellbook_top > 0);
    state
}

fn cast_landmass(state: &mut GameState, registry: &StaticScriptRegistry) {
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        registry,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
}

#[test]
fn landmass_finishes_after_both_boneyard_genesis_choices() {
    let placement = Action::ChoosePlacement {
        placement: Some(Placement::Hand { hand_idx: 0, sq: 3 }),
    };
    check_boneyard("Boneyard", placement, &[0]);
    check_boneyard("Boneyard", placement, &[1, 0]);
}

#[test]
fn landmass_finishes_when_mirror_realm_copies_boneyard() {
    let copy = Action::PlaySiteCopy {
        hand_idx: Some(0),
        sq: 3,
        source_sq: 2,
    };
    check_boneyard("Mirror Realm", copy, &[0]);
}

fn check_boneyard(site: &str, placement: Action, players: &[u8]) {
    let registry = StaticScriptRegistry::build();
    let mut state = landmass_realm();
    if site == "Mirror Realm" {
        state.sites[2] = Some(Site::played(card("Boneyard"), 0, 2));
    }
    let spell = card("Landmass");
    state.players[0].hand = vec![spell];
    state.players[0].atlas.push(card(site));
    for &player in players {
        state.players[player as usize]
            .cemetery
            .push(card("Frost Elemental"));
    }
    let targets =
        [2, 8].map(|sq| summon_token_at(&mut state, "Bosk Troll", 0, sq, Region::Surface).unwrap());
    let mana = state.available_mana(0);
    cast_landmass(&mut state, &registry);
    assert_eq!(state.available_mana(0), mana - 3);
    act(&mut state, &registry, 0, placement);
    for &player in players {
        let placement = Some(Placement::Cemetery {
            index: 0,
            region: Region::Surface,
        });
        act(
            &mut state,
            &registry,
            player,
            Action::ChoosePlacement { placement },
        );
    }
    for (&player, id) in players.iter().zip(targets) {
        assert!(!state.players[0].cemetery.contains(&spell));
        assert!(!offered(&state, &registry, 0, &Action::EndTurn));
        let target = Action::ChooseGenesisTarget {
            id: Some(id),
            at: None,
        };
        act(&mut state, &registry, player, target);
    }
    for id in targets.into_iter().take(players.len()) {
        assert!(state.units[state.unit_index(id).unwrap()].is_disabled());
    }
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
    assert!(offered(&state, &registry, 0, &Action::EndTurn));
}

#[test]
fn landmass_waits_for_imperial_road_after_boneyard_is_declined() {
    let registry = StaticScriptRegistry::build();
    let mut state = landmass_realm();
    state.sites[8] = None;
    let spell = card("Landmass");
    state.players[0].hand = vec![spell, card("Plague Pits")];
    state.players[0].atlas.push(card("Imperial Road"));
    state.players[1].hand = vec![card("Boneyard")];
    state.players[1].cemetery.extend([card("Bosk Troll"); 3]);

    cast_landmass(&mut state, &registry);
    let placement = Some(Placement::Hand { hand_idx: 1, sq: 3 });
    act(
        &mut state,
        &registry,
        0,
        Action::ChoosePlacement { placement },
    );
    let via_road = |sq| Action::ChooseGenesisTarget {
        id: Some(0),
        at: Some(surface(sq)),
    };
    act(&mut state, &registry, 1, via_road(4));
    act(
        &mut state,
        &registry,
        1,
        Action::ChoosePlacement { placement: None },
    );
    act(&mut state, &registry, 0, via_road(8));

    assert_eq!(
        state.players[1].banished.as_slice(),
        &[card("Bosk Troll"); 3]
    );
    assert!(!state.players[0].banished.contains(&spell));
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn landmass_draws_from_the_atlas_and_offers_only_land_sites_from_hand() {
    let registry = StaticScriptRegistry::build();
    let mut state = landmass_realm();
    let spells = state.players[0].spellbook.len();
    cast_landmass(&mut state, &registry);
    assert_eq!(state.players[0].spellbook.len(), spells, "a site is drawn, not a spell");
    assert!(state.players[0].hand.contains(&card("Bonfire")));
    let offers = expand_actions_with(&state, 0, &registry);
    let hand = state.players[0].hand.clone();
    let water = hand.iter().position(|&c| c == card("Pond")).unwrap();
    let drawn = hand.iter().position(|&c| c == card("Bonfire")).unwrap();
    let valley = hand.iter().position(|&c| c == card("Valley")).unwrap();
    let place = |hand_idx, sq| Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx, sq }) };
    assert!(offers.contains(&place(drawn, 3)), "the drawn site is eligible");
    assert!(offers.contains(&place(valley, 4)));
    assert!(!offers.iter().any(|offer| matches!(offer, Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx: idx, .. }) } if *idx == water)));
    assert!(!offers.contains(&place(valley, 8)), "only legal site squares");
    assert!(offers.contains(&Action::ChoosePlacement { placement: None }));
    assert!(!state.players[0].cemetery.contains(&card("Landmass")), "the spell resolves after the choice");
    act(&mut state, &registry, 0, place(drawn, 3));
    assert_eq!(state.sites[3].unwrap().card, card("Bonfire"));
    assert!(state.players[0].cemetery.contains(&card("Landmass")));
}

#[test]
fn landmass_may_be_declined_and_skips_the_choice_without_a_land_site_to_play() {
    let registry = StaticScriptRegistry::build();
    let mut state = landmass_realm();
    cast_landmass(&mut state, &registry);
    act(&mut state, &registry, 0, Action::ChoosePlacement { placement: None });
    assert!(state.sites[3].is_none() && state.sites[4].is_none());
    assert!(state.players[0].cemetery.contains(&card("Landmass")));
    assert!(state.players[0].hand.contains(&card("Bonfire")));

    // With only a water site in hand and an empty Atlas there is nothing to offer.
    let mut state = landmass_realm();
    state.players[0].atlas.clear();
    state.players[0].hand = vec![card("Landmass"), card("Pond")];
    cast_landmass(&mut state, &registry);
    assert!(!state.has_pending_response());
    assert!(state.players[0].cemetery.contains(&card("Landmass")));
}

// Enchantress can animate an aura over a void before the spell resolves. A minion that can't be in the void is banished,
// also when no site is played.
#[test]
fn landmass_banishes_a_minion_left_in_the_void_when_no_site_is_played() {
    let registry = StaticScriptRegistry::build();
    for land_site in [true, false] {
        let mut state = landmass_realm();
        if !land_site {
            state.players[0].atlas.clear();
            state.players[0].atlas.push(card("Pond"));
            state.players[0].hand = vec![card("Landmass"), card("Pond")];
        }
        let troll = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Void).unwrap();
        cast_landmass(&mut state, &registry);
        if land_site {
            act(&mut state, &registry, 0, Action::ChoosePlacement { placement: None });
        }
        assert!(state.unit_index(troll).is_none(), "{land_site}");
        assert!(state.players[0].cemetery.contains(&card("Landmass")));
    }
}

// The spell plays the site, so a site with its own way to be placed keeps it.
#[test]
fn landmass_plays_rift_valley_in_a_rift_and_mirror_realm_as_a_copy() {
    use sorcery_engine::engine::PullApartSource;
    let registry = StaticScriptRegistry::build();
    let mut state = landmass_realm();
    state.players[0].atlas.push(card("Rift Valley"));
    state.players[0].hand = vec![card("Landmass"), card("Mirror Realm")];
    cast_landmass(&mut state, &registry);
    let offers = expand_actions_with(&state, 0, &registry);
    let rift = offers.iter().copied().find(|offer| matches!(
        offer, Action::PullApart { source: PullApartSource::Site { copy_from: None, .. }, .. }
    )).expect("Rift Valley may pull a row or column apart");
    let copy = offers.iter().copied().find(|offer| matches!(offer, Action::PlaySiteCopy { .. }))
        .expect("Mirror Realm may copy a nearby site");

    let mut rifted = state.clone();
    let Action::PullApart { sq, .. } = rift else { unreachable!() };
    act(&mut rifted, &registry, 0, rift);
    assert_eq!(rifted.sites[usize::from(sq)].unwrap().card, card("Rift Valley"));

    let Action::PlaySiteCopy { sq, source_sq, .. } = copy else { unreachable!() };
    act(&mut state, &registry, 0, copy);
    assert_eq!(state.sites[usize::from(sq)].unwrap().card, state.sites[usize::from(source_sq)].unwrap().card);
    for state in [&state, &rifted] {
        assert!(!state.avatar_of(0).unwrap().tapped, "the spell plays the site, not the Avatar");
        assert!(state.players[0].cemetery.contains(&card("Landmass")));
        assert_eq!(state.players[0].hand.len(), 1);
    }
}

// The Avatar has usually tapped for a site before the spell is cast. Pathfinder plays from the atlas only with its own ability.
#[test]
fn landmass_offers_a_rift_whatever_the_avatar_is_doing() {
    use sorcery_engine::engine::PullApartSource;
    let registry = StaticScriptRegistry::build();
    for (avatar, tapped) in [("Battlemage", false), ("Battlemage", true), ("Pathfinder", true)] {
        let mut state = landmass_realm();
        state.players[0].atlas.push(card("Rift Valley"));
        let at = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[at].card = card(avatar);
        state.units[at].tapped = tapped;
        cast_landmass(&mut state, &registry);
        let rift = expand_actions_with(&state, 0, &registry).into_iter().find(|offer| matches!(
            offer, Action::PullApart { source: PullApartSource::Site { copy_from: None, .. }, .. }
        )).unwrap_or_else(|| panic!("no rift with {avatar}, tapped {tapped}"));
        let Action::PullApart { sq, .. } = rift else { unreachable!() };
        act(&mut state, &registry, 0, rift);
        assert_eq!(state.sites[usize::from(sq)].unwrap().card, card("Rift Valley"));
        assert_eq!(state.avatar_of(0).unwrap().tapped, tapped);
    }
}

// ---------------------------------------------------------------------------
// Blizzard
// ---------------------------------------------------------------------------

fn cast_blizzard(state: &mut GameState, registry: &StaticScriptRegistry, player: u8) -> u16 {
    state.players[usize::from(player)].hand = vec![card("Blizzard")];
    act(
        state,
        registry,
        player,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 6,
        },
    );
    state.auras.last().unwrap().id
}

fn blizzard_realm() -> GameState {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pond"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pond"), 1, 1));
    state
}

#[test]
fn blizzard_rejects_move_and_attack_declarations_at_covered_units_avatars_and_sites() {
    use sorcery_engine::engine::AttackTarget;
    let registry = StaticScriptRegistry::build();
    let mut state = blizzard_realm();
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let attacker = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    state.turn = 6;
    let attack = |target| Action::ChooseMoveAttack {
        attacker_id: attacker,
        target,
    };
    // Without the aura the same step offers attacks on the unit and the site.
    let mut control = state.clone();
    act(&mut control, &registry, 0, mv(attacker, 7));
    let offers = expand_actions_with(&control, 0, &registry);
    assert!(offers.contains(&attack(Some(AttackTarget::Site))));
    assert!(offers.contains(&attack(Some(AttackTarget::Unit(enemy)))));

    cast_blizzard(&mut state, &registry, 0);
    act(&mut state, &registry, 0, mv(attacker, 7));
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.iter().any(|offer| matches!(offer, Action::ChooseMoveAttack { .. })));
    for target in [Some(AttackTarget::Site), Some(AttackTarget::Unit(enemy))] {
        assert!(
            apply_action_with::<false, _>(&mut state, 0, attack(target), &registry, &mut Vec::new())
                .is_err()
        );
    }
    assert!(!state.is_combat_pending());

    // The Avatar atop a covered site is a unit atop it, and units outside the cover stay open.
    let mut state = blizzard_realm();
    let avatar = state.players[1].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 12;
    let exposed = summon_token_at(&mut state, "Bosk Troll", 1, 9, Region::Surface).unwrap();
    let hitter = summon_token_at(&mut state, "Bosk Troll", 0, 12, Region::Surface).unwrap();
    let striker = summon_token_at(&mut state, "Bosk Troll", 0, 9, Region::Surface).unwrap();
    state.turn = 6;
    let hit_avatar = Action::AttackUnit {
        attacker_id: hitter,
        target_id: avatar,
    };
    assert!(offered(&state, &registry, 0, &hit_avatar));
    cast_blizzard(&mut state, &registry, 0);
    assert!(!offered(&state, &registry, 0, &hit_avatar));
    assert!(offered(
        &state,
        &registry,
        0,
        &Action::AttackUnit {
            attacker_id: striker,
            target_id: exposed
        }
    ));
}

#[test]
fn blizzard_belongs_to_its_caster_and_is_dispelled_at_their_own_next_start_only() {
    let registry = StaticScriptRegistry::build();
    let mut state = blizzard_realm();
    let attacker = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let target = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let hit = Action::AttackUnit {
        attacker_id: attacker,
        target_id: target,
    };
    // The opponent casts it on their own turn: it still covers the whole next turn of its victim.
    pass_turn(&mut state, &registry);
    assert_eq!(state.active_player, 1);
    cast_blizzard(&mut state, &registry, 1);
    act(&mut state, &registry, 1, Action::EndTurn);
    assert_eq!(state.active_player, 0);
    assert_eq!(state.auras.len(), 1, "it survives the start of the other player's turn");
    act(
        &mut state,
        &registry,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
    assert!(!offered(&state, &registry, 0, &hit));
    // It is dispelled into its owner's cemetery at the start of their next turn, before the draw.
    act(&mut state, &registry, 0, Action::EndTurn);
    assert_eq!(state.active_player, 1);
    assert!(state.auras.is_empty());
    assert!(state.players[1].cemetery.contains(&card("Blizzard")));
    assert!(!state.players[0].cemetery.contains(&card("Blizzard")));
}

// ---------------------------------------------------------------------------
// Bury and Drown
// ---------------------------------------------------------------------------

fn cast_on(state: &mut GameState, registry: &StaticScriptRegistry, spell: &str, target: u16) -> bool {
    state.gain_mana(0, 6);
    state.players[0].hand = vec![card(spell)];
    let caster_id = state.players[0].avatar_unit_id;
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: Some(target),
    };
    if !offered(state, registry, 0, &cast) {
        return false;
    }
    act(state, registry, 0, cast);
    true
}

#[test]
fn bury_burrows_a_burrower_but_a_minion_that_cannot_survive_underground_dies() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let worm = summon_token_at(&mut state, "Sand Worm", 1, 7, Region::Surface).unwrap();
    let troll = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    assert!(cast_on(&mut state, &registry, "Bury", worm));
    assert_eq!(state.units[idx(&state, worm)].region, Region::Underground);
    assert!(cast_on(&mut state, &registry, "Bury", troll));
    assert!(state.unit_index(troll).is_none(), "a forced burrow kills what cannot survive underground");
    assert!(state.players[1].cemetery.contains(&card("Bosk Troll")));
}

#[test]
fn bury_fails_against_a_minion_on_a_water_site_and_drown_against_one_on_land() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pond"), 0, 0));
    state.sites[7] = Some(Site::played(card("Pond"), 1, 7));
    let wet = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let dry = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    // The casts are legal but the forced movement fails, so nobody moves or dies.
    assert!(cast_on(&mut state, &registry, "Bury", wet));
    assert_eq!(state.units[idx(&state, wet)].region, Region::Surface);
    assert!(cast_on(&mut state, &registry, "Drown", dry));
    assert_eq!(state.units[idx(&state, dry)].region, Region::Surface);
    assert!(state.players[0].cemetery.contains(&card("Bury")));
    assert!(state.players[0].cemetery.contains(&card("Drown")));
}

#[test]
fn drown_submerges_a_swimmer_but_drowns_a_minion_that_cannot_survive_underwater() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pond"), 0, 0));
    state.sites[7] = Some(Site::played(card("Pond"), 1, 7));
    state.sites[8] = Some(Site::played(card("Pond"), 1, 8));
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 7, Region::Surface).unwrap();
    let walker = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    assert!(cast_on(&mut state, &registry, "Drown", swimmer));
    assert_eq!(state.units[idx(&state, swimmer)].region, Region::Underwater);
    assert!(cast_on(&mut state, &registry, "Drown", walker));
    assert!(state.unit_index(walker).is_none());
}

#[test]
fn bury_and_drown_give_the_casting_avatar_credit_for_the_kill() {
    let registry = StaticScriptRegistry::build();
    for (spell, site, victim) in [("Bury", "Valley", "Bosk Troll"), ("Drown", "Pond", "Bosk Troll")] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Pond"), 0, 0));
        state.sites[7] = Some(Site::played(card(site), 1, 7));
        let avatar = state.players[0].avatar_unit_id;
        state.gain_mana(0, 10);
        state.players[0].hand = vec![card("Crown of the Victor")];
        act(
            &mut state,
            &registry,
            0,
            Action::CastCarriedArtifact {
                hand_idx: 0,
                unit_id: avatar,
            },
        );
        let before = power(&state, avatar);
        let target = summon_token_at(&mut state, victim, 1, 7, Region::Surface).unwrap();
        assert!(cast_on(&mut state, &registry, spell, target));
        assert!(state.unit_index(target).is_none(), "{spell}");
        assert_eq!(power(&state, avatar), before + 3, "{spell} counts as the Avatar's kill");
    }
}

// ---------------------------------------------------------------------------
// Call of the Sea
// ---------------------------------------------------------------------------

fn call_realm() -> GameState {
    let mut state = realm();
    for sq in [0, 1, 2, 12] {
        state.sites[sq] = Some(Site::played(card("Pond"), if sq == 12 { 1 } else { 0 }, sq as u8));
    }
    state
}

fn cast_call_of_the_sea(state: &mut GameState, registry: &StaticScriptRegistry, sq: u8) {
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Call of the Sea")];
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        registry,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(sq),
            target_unit: None,
        },
    );
}

#[test]
fn call_of_the_sea_pulls_only_orthogonally_adjacent_surface_minions_and_leaves_void_ones() {
    let registry = StaticScriptRegistry::build();
    let mut state = call_realm();
    state.sites[11] = None;
    let north = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 7, Region::Surface).unwrap();
    let east = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 13, Region::Surface).unwrap();
    let diagonal = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 6, Region::Surface).unwrap();
    let voidwalker = summon_token_at(&mut state, "Vril Revenant", 0, 11, Region::Void).unwrap();
    let burrowed = summon_token_at(&mut state, "Sand Worm", 0, 17, Region::Underground).unwrap();
    cast_call_of_the_sea(&mut state, &registry, 12);
    for id in [north, east] {
        let unit = &state.units[idx(&state, id)];
        assert_eq!((unit.sq, unit.region), (12, Region::Underwater));
        assert!(!unit.tapped, "a forced step does not tap");
    }
    let unit = &state.units[idx(&state, diagonal)];
    assert_eq!((unit.sq, unit.region), (6, Region::Surface));
    let unit = &state.units[idx(&state, voidwalker)];
    assert_eq!((unit.sq, unit.region), (11, Region::Void));
    let unit = &state.units[idx(&state, burrowed)];
    assert_eq!((unit.sq, unit.region), (17, Region::Underground));
}

#[test]
fn call_of_the_sea_submerges_every_minion_already_there_of_either_side() {
    let registry = StaticScriptRegistry::build();
    let mut state = call_realm();
    let local = summon_token_at(&mut state, "Bosk Troll", 1, 12, Region::Surface).unwrap();
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 12, Region::Surface).unwrap();
    cast_call_of_the_sea(&mut state, &registry, 12);
    assert!(state.unit_index(local).is_none(), "it cannot survive underwater");
    assert_eq!(state.units[idx(&state, swimmer)].region, Region::Underwater);
    assert_eq!(state.units[idx(&state, swimmer)].sq, 12);
}

#[test]
fn call_of_the_sea_drowns_a_warded_minion_without_submerge() {
    // Rulebook: existing in the subsurface is lethal without Submerge, so a Ward cannot keep it there.
    let registry = StaticScriptRegistry::build();
    let mut state = call_realm();
    let warded = summon_token_at(&mut state, "Bosk Troll", 1, 12, Region::Surface).unwrap();
    let slot = idx(&state, warded);
    state.units[slot].ward = true;
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 12, Region::Surface).unwrap();
    let slot = idx(&state, swimmer);
    state.units[slot].ward = true;
    cast_call_of_the_sea(&mut state, &registry, 12);
    assert!(state.unit_index(warded).is_none(), "a Ward does not make the subsurface survivable");
    let swimmer = &state.units[idx(&state, swimmer)];
    assert_eq!((swimmer.sq, swimmer.region), (12, Region::Underwater));
    assert!(swimmer.ward, "Submerge needs no Ward, so it keeps it");
}

// ---------------------------------------------------------------------------
// Hearkening Kraken
// ---------------------------------------------------------------------------

fn kraken_cost_probe(state: &GameState, registry: &StaticScriptRegistry, cost: u16) -> (bool, bool) {
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 1,
        region: Region::Underwater,
    };
    let mut at_cost = state.clone();
    let mut below = state.clone();
    for (probe, wanted) in [(&mut at_cost, cost), (&mut below, cost.saturating_sub(1))] {
        let spare = probe.available_mana(0) - wanted;
        if spare > 0 {
            assert!(probe.pay_mana(0, spare as u8));
        }
    }
    (
        offered(&at_cost, registry, 0, &cast),
        cost > 0 && offered(&below, registry, 0, &cast),
    )
}

#[test]
fn hearkening_kraken_counts_enemy_avatars_and_never_costs_less_than_nothing() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in [0, 1, 2] {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    state.players[0].hand = vec![card("Hearkening Kraken")];
    // No enemy in the body of water: full price.
    assert_eq!(kraken_cost_probe(&state, &registry, 6), (true, false));
    // The enemy Avatar and an allied minion: only the enemy counts.
    let avatar = state.players[1].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 2;
    summon_token_at(&mut state, "Bosk Troll", 0, 0, Region::Surface).unwrap();
    assert_eq!(kraken_cost_probe(&state, &registry, 5), (true, false));
    // A submerged and a surface enemy count once each.
    summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 2, Region::Underwater).unwrap();
    summon_token_at(&mut state, "Bosk Troll", 1, 0, Region::Surface).unwrap();
    assert_eq!(kraken_cost_probe(&state, &registry, 3), (true, false));
    // Seven enemies would make it cost less than zero: it is free instead.
    for _ in 0..5 {
        summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    }
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 1,
        region: Region::Underwater,
    };
    while state.available_mana(0) > 0 {
        state.pay_mana(0, 1);
    }
    assert!(offered(&state, &registry, 0, &cast));
    act(&mut state, &registry, 0, cast);
    assert_eq!(state.available_mana(0), 0);
}

// ---------------------------------------------------------------------------
// Detonate
// ---------------------------------------------------------------------------

fn detonate_choice(entity_id: u16, sq: u8) -> Action {
    Action::ChooseEntityAt {
        entity_id,
        at: surface(sq),
    }
}

fn cast_detonate(state: &mut GameState, registry: &StaticScriptRegistry) {
    state.sites[1] = Some(Site::played(card("Bonfire"), 0, 1));
    state.players[0].hand = vec![card("Detonate")];
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        registry,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
}

#[test]
fn detonate_accepts_a_controlled_minion_and_the_blast_hits_avatars_and_allies_there() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let stolen = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    let slot = idx(&state, stolen);
    state.units[slot].controller = 0;
    let bystander = summon_token_at(&mut state, "Foot Soldier", 0, 8, Region::Surface).unwrap();
    let sturdy = summon_token_at(&mut state, "Mountain Giant", 1, 8, Region::Surface).unwrap();
    let enemy_avatar = state.players[1].avatar_unit_id;
    let slot = idx(&state, enemy_avatar);
    state.units[slot].sq = 8;
    let life = state.avatar_of(1).unwrap().life;
    cast_detonate(&mut state, &registry);
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&detonate_choice(stolen, 8)), "control is enough");
    assert!(!offers.contains(&detonate_choice(sturdy, 8)), "an enemy-owned, enemy-controlled minion is not");
    act(&mut state, &registry, 0, detonate_choice(stolen, 8));
    assert!(state.unit_index(stolen).is_none());
    assert!(state.unit_index(bystander).is_none(), "allies at the location are hurt too");
    assert_eq!(state.units[idx(&state, sturdy)].damage, 3);
    assert_eq!(state.avatar_of(1).unwrap().life, life - 3);
    assert!(state.players[1].cemetery.contains(&card("Bosk Troll")), "it goes to its owner's cemetery");
    assert!(state.players[0].cemetery.contains(&card("Detonate")));
}

// ---------------------------------------------------------------------------
// Blink
// ---------------------------------------------------------------------------

fn blink_realm() -> GameState {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    state.players[0].hand = vec![card("Blink")];
    state
}

fn cast_blink(state: &mut GameState, registry: &StaticScriptRegistry) {
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        registry,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
}

fn teleport(unit_id: u16, sq: u8) -> Action {
    Action::Teleport {
        unit_id,
        dest: surface(sq),
    }
}

#[test]
fn blink_teleport_is_not_a_move_and_attack_so_nobody_may_intercept_it() {
    let registry = StaticScriptRegistry::build();
    let mut state = blink_realm();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let guard = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    state.turn = 6;
    // A real step to the same square lets the guard intercept.
    let mut control = state.clone();
    act(&mut control, &registry, 0, mv(ally, 7));
    act(
        &mut control,
        &registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: ally,
            target: None,
        },
    );
    assert_eq!(control.pending_intercept(), Some(ally));
    assert!(offered(&control, &registry, 1, &Action::Intercept { unit_id: Some(guard) }));

    cast_blink(&mut state, &registry);
    act(&mut state, &registry, 0, teleport(ally, 7));
    assert_eq!(state.pending_intercept(), None);
    assert_eq!(state.units[idx(&state, ally)].sq, 7);
    assert!(!state.units[idx(&state, ally)].tapped);
    assert!(!state.units[idx(&state, guard)].tapped);
}

#[test]
fn blink_offers_the_casters_own_avatar_but_only_to_nearby_locations_of_its_region() {
    let registry = StaticScriptRegistry::build();
    let mut state = blink_realm();
    let avatar = state.players[0].avatar_unit_id;
    let enemy_avatar = state.players[1].avatar_unit_id;
    cast_blink(&mut state, &registry);
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&teleport(avatar, 5)));
    assert!(offers.contains(&teleport(avatar, 0)), "it may stay put");
    assert!(!offers.contains(&teleport(avatar, 2)), "two squares away is not nearby");
    assert!(!offers.contains(&teleport(enemy_avatar, 18)), "only allies can blink");
    assert!(!offers.iter().any(|offer| matches!(offer, Action::Teleport { dest, .. } if dest.region != Region::Surface)));
}

#[test]
fn blink_ignores_mountain_pass_because_teleporting_is_not_moving_on_the_ground() {
    let registry = StaticScriptRegistry::build();
    let mut state = blink_realm();
    state.sites[7] = Some(Site::played(card("Mountain Pass"), 0, 7));
    summon_token_at(&mut state, "Skeleton", 1, 7, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    state.turn = 6;
    assert!(!offered(&state, &registry, 0, &mv(ally, 7)));
    cast_blink(&mut state, &registry);
    act(&mut state, &registry, 0, teleport(ally, 7));
    assert_eq!(state.units[idx(&state, ally)].sq, 7);
}

#[test]
fn blink_and_its_orb_copy_each_stop_the_unit_so_a_flame_bearer_triggers_per_new_site() {
    use sorcery_engine::state::Artifact;
    let registry = StaticScriptRegistry::build();
    let mut state = blink_realm();
    let avatar = state.players[0].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 6;
    state.units[slot].life = 10;
    state.gain_mana(0, 12);
    state.players[0].hand = vec![card("Flame of the First Ones"), card("Blink")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: avatar,
        },
    );
    let orb = state.alloc_id();
    state.artifacts.push(Artifact {
        id: orb,
        card: card("Orb of Ba'al Berith"),
        owner: 0,
        controller: 0,
        sq: 7,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });
    let life = |state: &GameState| (state.avatar_of(0).unwrap().life, state.avatar_of(1).unwrap().life);
    cast_blink(&mut state, &registry);
    // The copy resolves first: the unit moves to a new site and stops, so the Flame triggers.
    act(&mut state, &registry, 0, teleport(avatar, 7));
    assert_eq!(life(&state), (11, 19));
    act(&mut state, &registry, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert!(state.players[0].cemetery.is_empty(), "the original Blink is still on the storyline");
    // The original is a second movement, so the same unit stops a second time.
    let mut stays = state.clone();
    act(&mut stays, &registry, 0, teleport(avatar, 7));
    assert_eq!(life(&stays), (11, 19), "the Flame never triggers twice for one site");
    act(&mut state, &registry, 0, teleport(avatar, 12));
    assert_eq!(life(&state), (12, 18));
    act(&mut state, &registry, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Blink")]);
    assert!(!state.has_pending_response());
}

// ---------------------------------------------------------------------------
// Boil and Call of the Sea: engine fixes
// ---------------------------------------------------------------------------

#[test]
fn boil_destroys_submerged_minions_at_the_site_of_either_side_and_a_ward_still_breaks() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 1, 6));
    let surface = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let own_below = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 6, Region::Underwater).unwrap();
    let enemy_below = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 6, Region::Underwater).unwrap();
    let warded_below = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 6, Region::Underwater).unwrap();
    let slot = idx(&state, warded_below);
    state.units[slot].ward = true;
    state.sites[7] = Some(Site::played(card("Pond"), 1, 7));
    let next_door = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 7, Region::Underwater).unwrap();
    let avatar = state.players[1].avatar_unit_id;
    let slot = idx(&state, avatar);
    state.units[slot].sq = 6;
    cast_boil(&mut state, &registry, 6);
    for id in [surface, own_below, enemy_below] {
        assert!(state.unit_index(id).is_none(), "{id} occupies the site");
    }
    let warded = &state.units[idx(&state, warded_below)];
    assert!(!warded.ward && warded.region == Region::Underwater);
    assert!(state.unit_index(next_door).is_some());
    assert!(state.unit_index(avatar).is_some());
}

#[test]
fn occupied_pass_allows_avatar_entry_but_blocks_a_minion_leaving_rubble() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Mountain Pass"), 1, 1));
    state.sites[2].as_mut().unwrap().is_rubble = true;
    summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    let walker = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    let avatar = state.players[0].avatar_unit_id;
    assert!(offered(&state, &registry, 0, &mv(avatar, 1)));
    assert!(offered(&state, &registry, 0, &mv(walker, 3)));
    assert!(!offered(&state, &registry, 0, &mv(walker, 1)));
}
