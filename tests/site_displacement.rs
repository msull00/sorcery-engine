use sorcery_engine::engine::Activation;
use sorcery_engine::engine::CardinalDirection;
use sorcery_engine::engine::SiteTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

/// A 5x4 realm of Valleys. Player 0 owns squares 0 to 9 and stands on 0. Player 1 owns the rest and stands on 19.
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

fn minion(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    summon_token_at(state, name, owner, sq, Region::Surface).unwrap()
}

fn at(state: &GameState, id: u16) -> Option<u8> {
    state.unit_index(id).map(|index| state.units[index].sq)
}

fn play_site(state: &mut GameState, registry: &StaticScriptRegistry, name: &str, sq: u8) {
    state.sites[sq as usize] = None;
    state.players[0].hand.push(card(name));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].tapped = false;
    act(state, registry, 0, Action::AvatarPlaySite { hand_idx, sq });
}

fn slide(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

#[test]
fn mudslide_slides_every_unit_at_a_land_site_in_its_column_across_the_void() {
    let registry = StaticScriptRegistry::build();
    // Column 2 holds squares 2, 7, 12 and 17. Mudslide itself is a water site on 2.
    let mut state = realm();
    state.sites[12] = None; // a void inside the column
    let ally = minion(&mut state, "Bosk Troll", 0, 7);
    let enemy_here = minion(&mut state, "Field Laborers", 1, 7);
    let enemy_past_void = minion(&mut state, "Field Laborers", 1, 17);
    let other_column = minion(&mut state, "Bosk Troll", 0, 6);
    let on_mudslide = minion(&mut state, "Bosk Troll", 0, 2);
    play_site(&mut state, &registry, "Mudslide", 2);

    // A shared direction payload must still respect this prompt's two legal values.
    let before = expand_actions_with(&state, 0, &registry);
    assert_eq!(before, [slide(CardinalDirection::West), slide(CardinalDirection::East)]);
    assert!(apply_action_with::<true, _>(&mut state, 0, slide(CardinalDirection::North), &registry, &mut Vec::new()).is_err());
    assert_eq!(expand_actions_with(&state, 0, &registry), before);

    // One direction applies to every unit at a land site in the column. The void does not break it.
    assert!(!expand_actions_with(&state, 1, &registry).contains(&slide(CardinalDirection::West)));
    act(&mut state, &registry, 0, slide(CardinalDirection::East));
    assert_eq!(at(&state, ally), Some(8));
    assert_eq!(at(&state, enemy_here), Some(8));
    assert_eq!(at(&state, enemy_past_void), Some(18));
    assert_eq!(at(&state, other_column), Some(6));
    assert_eq!(at(&state, on_mudslide), Some(2), "a unit atop the water site is not at a land site");
    assert!(!expand_actions_with(&state, 0, &registry).contains(&slide(CardinalDirection::East)), "the choice is spent");
}

#[test]
fn mudslide_slides_west_and_leaves_water_sites_edges_and_voids_alone() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
    state.sites[11] = None; // the destination of the unit at 12 is a void
    let on_water = minion(&mut state, "Bosk Troll", 0, 7);
    let slid = minion(&mut state, "Bosk Troll", 0, 17);
    let walled_by_void = minion(&mut state, "Bosk Troll", 0, 12);
    play_site(&mut state, &registry, "Mudslide", 2);
    act(&mut state, &registry, 0, slide(CardinalDirection::West));
    assert_eq!(at(&state, on_water), Some(7), "a unit on a water site is not at a land site");
    assert_eq!(at(&state, slid), Some(16));
    assert_eq!(at(&state, walled_by_void), Some(12), "a unit cannot be forced into a void");

    // At the west edge there is nowhere to slide.
    let mut state = realm();
    let edge = minion(&mut state, "Bosk Troll", 1, 5);
    play_site(&mut state, &registry, "Mudslide", 10);
    act(&mut state, &registry, 0, slide(CardinalDirection::West));
    assert_eq!(at(&state, edge), Some(5));
}

#[test]
fn mudslide_is_forced_movement_that_respects_immunity_and_runs_arrival_effects() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Bottomless Pit"), 1, 8));
    let walker = minion(&mut state, "Bosk Troll", 0, 7);
    let flyer = minion(&mut state, "Plumed Pegasus", 0, 7);
    let immune = minion(&mut state, "Talamh Dreig", 1, 12);
    play_site(&mut state, &registry, "Mudslide", 2);
    act(&mut state, &registry, 0, slide(CardinalDirection::East));
    assert_eq!(at(&state, walker), None, "the ground minion is dropped by the pit it was slid into");
    assert_eq!(at(&state, flyer), Some(8), "the Airborne minion survives the pit");
    assert_eq!(at(&state, immune), Some(12), "Talamh Dreig cannot be moved by force");
}

fn rapids_push(sq: u8, unit: u16, dest: u8) -> Action {
    Action::ActivateSite { sq, target: SiteTarget::Move { unit_id: unit, dest } }
}

fn rapids_pushable(state: &GameState, registry: &StaticScriptRegistry, sq: u8, player: u8) -> Vec<u16> {
    let mut ids: Vec<u16> = expand_actions_with(state, player, registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ActivateSite { sq: origin, target: SiteTarget::Move { unit_id: unit, .. } } if origin == sq => Some(unit),
            _ => None,
        })
        .collect();
    ids.dedup();
    ids
}

/// River Rapids on 2 joins Rivers on 3 and 4 (and 9 below 4). Rivers on 6 (diagonal) and 15 are apart.
fn river_realm() -> GameState {
    let mut state = realm();
    for (sq, owner) in [(2u8, 0u8), (3, 1), (4, 0), (9, 1), (6, 0), (15, 1)] {
        let name = if sq == 2 { "River Rapids" } else if sq == 9 { "Summer River" } else { "Spring River" };
        state.sites[usize::from(sq)] = Some(Site::played(card(name), owner, sq));
    }
    state
}

#[test]
fn river_rapids_pushes_one_minion_on_the_connected_rivers_once_per_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = river_realm();
    let on_rapids = minion(&mut state, "Bosk Troll", 0, 2);
    let enemy_river = minion(&mut state, "Field Laborers", 1, 3);
    let far_river = minion(&mut state, "Bosk Troll", 1, 9);
    let diagonal_river = minion(&mut state, "Bosk Troll", 1, 6);
    let separate_river = minion(&mut state, "Bosk Troll", 1, 15);
    let dry_land = minion(&mut state, "Bosk Troll", 1, 8);
    let avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 4;

    // Rivers connect across owners; the diagonal River, the separate River, dry land and Avatars do not count.
    let mut pushable = rapids_pushable(&state, &registry, 2, 0);
    pushable.sort();
    assert_eq!(pushable, vec![on_rapids, enemy_river, far_river]);
    assert!(rapids_pushable(&state, &registry, 2, 1).is_empty(), "only the controller, and only on their turn");
    for unit in [diagonal_river, separate_river, dry_land] {
        assert!(!expand_actions_with(&state, 0, &registry).iter().any(|action| matches!(
            action, Action::ActivateAbility { ability: Activation::Printed { target_unit: Some(target), .. }, .. } if *target == unit
        )));
    }

    // A minion can be pushed off the Rivers, to any legal adjacent site.
    act(&mut state, &registry, 0, rapids_push(2, enemy_river, 8));
    assert_eq!(at(&state, enemy_river), Some(8));
    assert!(rapids_pushable(&state, &registry, 2, 0).is_empty(), "once on your turn");
    assert!(
        apply_action_with::<false, _>(&mut state, 0, rapids_push(2, on_rapids, 7), &registry, &mut Vec::new()).is_err()
    );
    assert_eq!(at(&state, on_rapids), Some(2));
}

#[test]
fn river_rapids_alone_still_pushes_and_refuses_illegal_pushes() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("River Rapids"), 0, 2));
    let on_rapids = minion(&mut state, "Bosk Troll", 1, 2);
    let rafter = minion(&mut state, "Bosk Troll", 1, 7);
    let anchored = minion(&mut state, "Talamh Dreig", 1, 2);
    state.sites[1] = None;

    // Only the Rapids is connected, so only its occupants can be pushed, and never into a void or by a diagonal.
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&rapids_push(2, on_rapids, 3)));
    assert!(offers.contains(&rapids_push(2, on_rapids, 7)));
    assert!(!offers.contains(&rapids_push(2, on_rapids, 1)), "no site to the west");
    assert!(!offers.contains(&rapids_push(2, on_rapids, 8)), "one orthogonal step only");
    assert!(!offers.contains(&rapids_push(2, rafter, 8)), "the Valley below is not a River");
    assert!(!offers.iter().any(|action| matches!(action, Action::ActivateAbility { ability: Activation::Printed { target_unit: Some(unit), .. }, .. } if *unit == anchored)));
    for illegal in [rapids_push(2, on_rapids, 1), rapids_push(2, on_rapids, 8), rapids_push(2, rafter, 8), rapids_push(2, anchored, 3)] {
        assert!(apply_action_with::<false, _>(&mut state, 0, illegal, &registry, &mut Vec::new()).is_err());
    }
    assert_eq!([at(&state, on_rapids), at(&state, rafter), at(&state, anchored)], [Some(2), Some(7), Some(2)]);
    act(&mut state, &registry, 0, rapids_push(2, on_rapids, 3));
    assert_eq!(at(&state, on_rapids), Some(3));
}

#[test]
fn river_rapids_pushes_submerged_minions_within_their_region_and_runs_arrivals() {
    let registry = StaticScriptRegistry::build();
    let mut state = river_realm();
    let diver = summon_token_at(&mut state, "Anui Undine", 1, 3, Region::Underwater).unwrap();
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&rapids_push(2, diver, 4)), "submerged minions can be pushed along the water");
    assert!(!offers.contains(&rapids_push(2, diver, 8)), "forced movement does not change region, so no dry land");
    act(&mut state, &registry, 0, rapids_push(2, diver, 4));
    let index = state.unit_index(diver).unwrap();
    assert_eq!((state.units[index].sq, state.units[index].region), (4, Region::Underwater));

    // A pushed surface minion arrives like any forced entrant: a Bottomless Pit drops it.
    let mut state = river_realm();
    state.sites[8] = Some(Site::played(card("Bottomless Pit"), 0, 8));
    let rafter = minion(&mut state, "Bosk Troll", 1, 3);
    act(&mut state, &registry, 0, rapids_push(2, rafter, 8));
    assert_eq!(at(&state, rafter), None);
}

fn fly(sq: u8, unit: u16, dest: u8) -> Action {
    Action::ActivateSite { sq, target: SiteTarget::Move { unit_id: unit, dest } }
}

#[test]
fn wuthering_heights_flies_a_minion_atop_it_to_a_nearby_site_once_per_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Wuthering Heights"), 0, 2));
    state.sites[8] = None; // a void is not a site
    state.sites[7].as_mut().unwrap().is_rubble = true;
    let ally = minion(&mut state, "Bosk Troll", 0, 2);
    let enemy = minion(&mut state, "Field Laborers", 1, 2);
    let anchored = minion(&mut state, "Talamh Dreig", 0, 2);
    let buried = summon_token_at(&mut state, "Cave Trolls", 0, 2, Region::Underground).unwrap();
    let beside = minion(&mut state, "Bosk Troll", 0, 3);
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 2;

    let offers = expand_actions_with(&state, 0, &registry);
    for unit in [ally, enemy] {
        // Codex, Rubble: "treated the same as any other site". Square 7 holds one.
        for dest in [1, 3, 6, 7] {
            assert!(offers.contains(&fly(2, unit, dest)), "{unit} to {dest}");
        }
        assert!(!offers.contains(&fly(2, unit, 8)), "a void is not a site");
        assert!(!offers.contains(&fly(2, unit, 4)), "two columns away is not nearby");
        assert!(!offers.contains(&fly(2, unit, 2)));
    }
    assert!(offers.contains(&fly(2, ally, 3)));
    assert!(!offers.iter().any(|action| matches!(
        action, Action::ActivateSite { sq: 2, target: SiteTarget::Move { unit_id: unit, .. } } if [anchored, buried, beside, avatar].contains(unit)
    )), "not forced-movement immune, not buried, not beside, not an Avatar");
    assert!(!expand_actions_with(&state, 1, &registry).iter().any(|a| matches!(a, Action::ActivateSite { sq: 2, .. })));

    // The diagonal flight works, and the ability is spent for the turn.
    act(&mut state, &registry, 0, fly(2, enemy, 6));
    assert_eq!(at(&state, enemy), Some(6));
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(|a| matches!(a, Action::ActivateSite { sq: 2, .. })));
    assert!(apply_action_with::<false, _>(&mut state, 0, fly(2, ally, 3), &registry, &mut Vec::new()).is_err());
    assert_eq!(at(&state, ally), Some(2));
}

#[test]
fn wuthering_heights_refuses_illegal_flights_and_the_arrival_runs() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Wuthering Heights"), 0, 2));
    state.sites[3] = Some(Site::played(card("Bottomless Pit"), 1, 3));
    let walker = minion(&mut state, "Bosk Troll", 0, 2);
    for illegal in [fly(2, walker, 4), fly(2, walker, 12), fly(2, walker, 2)] {
        assert!(apply_action_with::<false, _>(&mut state, 0, illegal, &registry, &mut Vec::new()).is_err());
    }
    assert_eq!(at(&state, walker), Some(2));
    assert!(!state.units[state.unit_index(walker).unwrap()].tapped, "flight is not the minion's own move");

    // The flown minion enters the destination, so a Bottomless Pit takes it.
    act(&mut state, &registry, 0, fly(2, walker, 3));
    assert_eq!(at(&state, walker), None);
}

#[test]
fn wuthering_heights_belongs_to_its_controller() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Wuthering Heights"), 1, 2));
    let rider = minion(&mut state, "Bosk Troll", 0, 2);
    assert!(!expand_actions_with(&state, 0, &registry).contains(&fly(2, rider, 3)));
    state.active_player = 1;
    assert!(expand_actions_with(&state, 1, &registry).contains(&fly(2, rider, 3)));
}

fn push_choice(unit: u16, dest: u8) -> Action {
    Action::ChooseUnitStep { unit_id: unit, dest: Loc { sq: dest, region: Region::Surface } }
}

fn pushes_offered(state: &GameState, registry: &StaticScriptRegistry, player: u8) -> Vec<(u16, u8)> {
    expand_actions_with(state, player, registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ChooseUnitStep { unit_id: unit, dest: Loc { sq: dest, .. } } => Some((unit, dest)),
            _ => None,
        })
        .collect()
}

fn step_into(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, unit: u16, dest: u8) {
    let slot = state.unit_index(unit).unwrap();
    state.units[slot].entered_turn = 1;
    act(state, registry, player, Action::MoveUnit { unit_id: unit, dest: Loc { sq: dest, region: Region::Surface } });
}

#[test]
fn sold_out_cemetery_checks_effective_types_for_both_undead() {
    let registry = StaticScriptRegistry::build();
    for avatar in ["Avatar of Earth", "Corruptor"] {
        let mut state = realm_with_avatar(avatar);
        state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
        let resident = minion(&mut state, "Foot Soldier", 0, 2);
        let entrant = minion(&mut state, "Foot Soldier", 0, 7);
        step_into(&mut state, &registry, 0, entrant, 2);
        let pushes = pushes_offered(&state, &registry, 0);
        if avatar == "Corruptor" {
            assert!(pushes.contains(&(resident, 3)));
            act(&mut state, &registry, 0, push_choice(resident, 3));
            assert_eq!(at(&state, resident), Some(3));
        } else {
            assert!(pushes.is_empty());
            assert_eq!(at(&state, resident), Some(2));
        }
        assert_eq!(at(&state, entrant), Some(2));
    }
}

#[test]
fn sold_out_cemetery_offers_all_residents_in_unit_then_square_order() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    let first = minion(&mut state, "Bone Rabble", 0, 2);
    let second = minion(&mut state, "Skeleton", 1, 2);
    let entrant = minion(&mut state, "Skeleton", 0, 7);

    step_into(&mut state, &registry, 0, entrant, 2);
    assert_eq!(
        pushes_offered(&state, &registry, 0),
        vec![(first, 1), (first, 3), (first, 7), (second, 1), (second, 3), (second, 7)],
    );
}

#[test]
fn sold_out_cemetery_lets_its_controller_push_another_undead_one_step_away() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    state.sites[1] = None; // no site to the west
    state.sites[3] = Some(Site::played(card("Bottomless Pit"), 1, 3));
    let resident = minion(&mut state, "Bone Rabble", 0, 2);
    let living = minion(&mut state, "Bosk Troll", 0, 2);
    let anchored = minion(&mut state, "Bone Rabble", 0, 12);
    let entrant = minion(&mut state, "Skeleton", 0, 7);

    step_into(&mut state, &registry, 0, entrant, 2);
    assert_eq!(at(&state, entrant), Some(2), "the entrant stays");
    // The controller picks which other Undead goes where. Only Undead, one orthogonal step, onto sites.
    let mut offered = pushes_offered(&state, &registry, 0);
    offered.sort();
    assert_eq!(offered, vec![(resident, 3), (resident, 7)]);
    assert!(pushes_offered(&state, &registry, 1).is_empty(), "the other player does not choose");

    // The pit at 3 is an ordinary arrival for a pushed ground minion, and the Undead is gone.
    act(&mut state, &registry, 0, push_choice(resident, 3));
    assert_eq!(at(&state, resident), None);
    assert_eq!(at(&state, entrant), Some(2));
    assert_eq!(at(&state, living), Some(2));
    assert!(pushes_offered(&state, &registry, 0).is_empty());
    assert_eq!(at(&state, anchored), Some(12), "only Undead at the site are pushed");
}

#[test]
fn sold_out_cemetery_ignores_non_undead_entrants_and_a_lone_undead() {
    let registry = StaticScriptRegistry::build();
    // A living entrant does not trigger it.
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    minion(&mut state, "Skeleton", 1, 2);
    let living = minion(&mut state, "Bosk Troll", 0, 7);
    step_into(&mut state, &registry, 0, living, 2);
    assert!(pushes_offered(&state, &registry, 0).is_empty());

    // An Undead entering an otherwise Undead-free site has nobody to push.
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    minion(&mut state, "Bosk Troll", 1, 2);
    let entrant = minion(&mut state, "Skeleton", 0, 7);
    step_into(&mut state, &registry, 0, entrant, 2);
    assert!(pushes_offered(&state, &registry, 0).is_empty());
    assert_eq!(at(&state, entrant), Some(2));
}

#[test]
fn sold_out_cemetery_triggers_for_an_enemy_entrant_and_the_site_controller_chooses() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    let mine = minion(&mut state, "Skeleton", 0, 2);
    let intruder = minion(&mut state, "Skeleton", 1, 7);
    state.active_player = 1;
    step_into(&mut state, &registry, 1, intruder, 2);
    assert!(pushes_offered(&state, &registry, 1).is_empty());
    let offered = pushes_offered(&state, &registry, 0);
    assert!(offered.contains(&(mine, 1)) && offered.iter().all(|&(unit, _)| unit == mine));
    act(&mut state, &registry, 0, push_choice(mine, 1));
    assert_eq!((at(&state, mine), at(&state, intruder)), (Some(1), Some(2)));
}

#[test]
fn sold_out_cemetery_does_not_trigger_when_an_undead_leaves_it() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    let stays = minion(&mut state, "Skeleton", 0, 2);
    let leaves = minion(&mut state, "Skeleton", 0, 2);
    let slot = state.unit_index(leaves).unwrap();
    state.units[slot].entered_turn = 1;
    act(&mut state, &registry, 0, Action::MoveUnit { unit_id: leaves, dest: Loc { sq: 7, region: Region::Surface } });
    assert_eq!((at(&state, stays), at(&state, leaves)), (Some(2), Some(7)));
    assert!(pushes_offered(&state, &registry, 0).is_empty());
}

fn kelp(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

fn damage_of(state: &GameState, id: u16) -> Option<i16> {
    state.unit_index(id).map(|index| state.units[index].damage)
}

#[test]
fn stinging_kelp_damages_each_minion_at_the_chosen_site_of_its_body_of_water() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[3] = Some(Site::played(card("Spring River"), 1, 3));
    state.sites[4] = Some(Site::played(card("Spring River"), 1, 4));
    state.sites[15] = Some(Site::played(card("Pond"), 0, 15)); // a separate body of water
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6)); // diagonal to 2 only
    let surface_ally = minion(&mut state, "Bosk Troll", 0, 3);
    let surface_enemy = minion(&mut state, "Bosk Troll", 1, 3);
    let diver = summon_token_at(&mut state, "Anui Undine", 1, 3, Region::Underwater).unwrap();
    let elsewhere = minion(&mut state, "Bosk Troll", 1, 4);
    let separate = minion(&mut state, "Bosk Troll", 1, 15);
    let enemy_avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(enemy_avatar).unwrap();
    state.units[slot].sq = 3;
    let avatar_life = state.units[slot].life;
    play_site(&mut state, &registry, "Stinging Kelp", 2);

    // The target is any site in this body of water, including Kelp itself, but no other water.
    let mut targets: Vec<u8> = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ChooseSquare { sq: target_sq } => target_sq,
            _ => None,
        })
        .collect();
    targets.sort();
    assert_eq!(targets, vec![2, 3, 4]);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());

    act(&mut state, &registry, 0, kelp(3));
    assert_eq!(damage_of(&state, surface_ally), Some(1), "allies are hit too");
    assert_eq!(damage_of(&state, surface_enemy), Some(1));
    assert_eq!(damage_of(&state, diver), Some(1), "submerged minions are at the site");
    assert_eq!(damage_of(&state, elsewhere), Some(0));
    assert_eq!(damage_of(&state, separate), Some(0));
    assert_eq!(state.units[state.unit_index(enemy_avatar).unwrap()].life, avatar_life, "Avatars are not minions");
    assert!(!expand_actions_with(&state, 0, &registry).contains(&kelp(4)), "the choice is spent");
}

#[test]
fn stinging_kelp_lets_a_ward_break_instead_and_kills_minions_with_one_life() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[3] = Some(Site::played(card("Spring River"), 1, 3));
    let warded = minion(&mut state, "Bosk Troll", 1, 3);
    let weak = minion(&mut state, "Skeleton", 1, 3);
    let slot = state.unit_index(warded).unwrap();
    state.units[slot].ward = true;
    play_site(&mut state, &registry, "Stinging Kelp", 2);
    act(&mut state, &registry, 0, kelp(3));
    assert_eq!(damage_of(&state, warded), Some(0));
    assert!(!state.units[state.unit_index(warded).unwrap()].ward, "the Ward broke instead");
    assert_eq!(damage_of(&state, weak), None, "a 1-life minion dies");
}

fn power_of(state: &GameState, id: u16) -> i16 {
    state.unit_attack(&state.units[state.unit_index(id).unwrap()])
}

fn road_choices(state: &GameState, registry: &StaticScriptRegistry) -> Vec<u16> {
    let mut ids: Vec<u16> = expand_actions_with(state, 0, registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ChooseEntity { entity_id: Some(id) } => Some(id),
            _ => None,
        })
        .collect();
    ids.sort();
    ids
}

fn road_power(delta: i16, unit: u16) -> Action {
    Action::ChoosePower { unit_id: unit, delta }
}

#[test]
fn road_to_perdition_targets_a_nearby_evil_minion_and_changes_its_power_for_the_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let near_ally = minion(&mut state, "Pudge Butcher", 0, 1);
    let diagonal_enemy = minion(&mut state, "Pudge Butcher", 1, 7);
    let far_evil = minion(&mut state, "Pudge Butcher", 1, 4);
    let not_evil = minion(&mut state, "Bosk Troll", 1, 3);
    play_site(&mut state, &registry, "Road to Perdition", 2);

    // Allied and enemy Evil within one step, diagonals included. Nobody else.
    assert_eq!(road_choices(&state, &registry), { let mut v = vec![near_ally, diagonal_enemy]; v.sort(); v });
    let base = power_of(&state, near_ally);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(near_ally) });
    for invalid in [road_power(2, near_ally), road_power(1, diagonal_enemy)] {
        assert!(apply_action_with::<true, _>(&mut state, 0, invalid, &registry, &mut Vec::new()).is_err());
        assert_eq!(power_of(&state, near_ally), base);
    }
    act(&mut state, &registry, 0, road_power(1, near_ally));
    assert_eq!(power_of(&state, near_ally), base + 1);
    assert_eq!(power_of(&state, far_evil), base);
    assert_eq!(power_of(&state, not_evil), 3);

    // It lasts only this turn.
    act(&mut state, &registry, 0, Action::EndTurn);
    assert_eq!(power_of(&state, near_ally), base);

    // The other choice loses 1 power.
    let mut state = realm();
    let enemy = minion(&mut state, "Pudge Butcher", 1, 7);
    play_site(&mut state, &registry, "Road to Perdition", 2);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(enemy) });
    act(&mut state, &registry, 0, road_power(-1, enemy));
    assert_eq!(power_of(&state, enemy), base - 1);
}

#[test]
fn road_to_perdition_does_nothing_without_a_nearby_evil_and_breaks_a_ward_instead() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    minion(&mut state, "Bosk Troll", 1, 7);
    play_site(&mut state, &registry, "Road to Perdition", 2);
    assert!(road_choices(&state, &registry).is_empty());
    assert!(expand_actions_with(&state, 0, &registry).contains(&Action::EndTurn));

    // Persecutor's brand makes the Troll Evil for these cards, and targeting its Ward breaks the Ward instead.
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].card = card("Persecutor");
    let branded = minion(&mut state, "Bosk Troll", 1, 7);
    let slot = state.unit_index(branded).unwrap();
    state.units[slot].ward = true;
    act(&mut state, &registry, 0, Action::ActivateAbility {
        source_id: avatar,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(branded) },
    });
    play_site(&mut state, &registry, "Road to Perdition", 2);
    assert_eq!(road_choices(&state, &registry), vec![branded]);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(branded) });
    assert!(!state.units[state.unit_index(branded).unwrap()].ward, "the Ward broke");
    assert_eq!(power_of(&state, branded), 3);
    assert!(!expand_actions_with(&state, 0, &registry).contains(&road_power(1, branded)));
}

fn sinkhole(target: u8) -> Action {
    Action::ActivateSite { sq: 9, target: SiteTarget::Site(target) }
}

fn sinkhole_realm() -> GameState {
    let mut state = realm();
    state.sites[9] = Some(Site::played(card("Sinkhole"), 0, 9));
    state
}

#[test]
fn sinkhole_sacrifices_itself_to_destroy_a_nearby_site() {
    let registry = StaticScriptRegistry::build();
    let mut state = sinkhole_realm();
    state.sites[8] = None; // a void is not a site
    let mut targets: Vec<u8> = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ActivateSite { sq: 9, target: SiteTarget::Site(target_sq) } => Some(target_sq),
            _ => None,
        })
        .collect();
    targets.sort();
    assert_eq!(targets, vec![3, 4, 13, 14], "nearby sites only, never itself, no voids");
    assert!(expand_actions_with(&state, 1, &registry).iter().all(|a| !matches!(a, Action::ActivateSite { target: SiteTarget::Site(_), .. })));

    let mana = state.available_mana(0);
    act(&mut state, &registry, 0, sinkhole(13));
    assert!(state.sites[13].unwrap().is_rubble);
    assert!(state.sites[9].unwrap().is_rubble, "Sinkhole was sacrificed");
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Valley")]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Sinkhole")]);
    assert_eq!(state.available_mana(0), mana - 1, "the sacrificed site no longer provides mana");
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(|a| matches!(a, Action::ActivateSite { target: SiteTarget::Site(_), .. })));
}

#[test]
fn sinkhole_destruction_respects_prevention_but_its_sacrifice_does_not() {
    let registry = StaticScriptRegistry::build();
    // A Ward on the target breaks instead of the destruction. The sacrifice cost is still paid.
    let mut state = sinkhole_realm();
    state.sites[14].as_mut().unwrap().ward = true;
    act(&mut state, &registry, 0, sinkhole(14));
    assert!(!state.sites[14].unwrap().is_rubble && !state.sites[14].unwrap().ward);
    assert!(state.sites[9].unwrap().is_rubble);

    // Bedrock and Bluecap Knockers cannot be destroyed.
    let mut state = sinkhole_realm();
    state.sites[13] = Some(Site::played(card("Bedrock"), 1, 13));
    state.sites[14] = Some(Site::played(card("Valley"), 1, 14));
    minion(&mut state, "Bluecap Knockers", 1, 14);
    for target in [13, 14] {
        let mut copy = state.clone();
        act(&mut copy, &registry, 0, sinkhole(target));
        assert!(!copy.sites[usize::from(target)].unwrap().is_rubble, "site {target} survives");
        assert!(copy.sites[9].unwrap().is_rubble);
    }

    // Sacrificing supersedes prevention on the Sinkhole itself: its own Ward and a Bluecap here do not save it.
    let mut state = sinkhole_realm();
    state.sites[9].as_mut().unwrap().ward = true;
    minion(&mut state, "Bluecap Knockers", 1, 9);
    act(&mut state, &registry, 0, sinkhole(13));
    assert!(state.sites[9].unwrap().is_rubble && state.sites[13].unwrap().is_rubble);
}

#[test]
fn sinkhole_is_unavailable_while_silenced_or_to_the_other_player() {
    let registry = StaticScriptRegistry::build();
    let mut state = sinkhole_realm();
    state.sites[9].as_mut().unwrap().controller = 1;
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(|a| matches!(a, Action::ActivateSite { target: SiteTarget::Site(_), .. })));
    state.sites[9].as_mut().unwrap().controller = 0;
    state.sites[9].as_mut().unwrap().silenced = true;
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(|a| matches!(a, Action::ActivateSite { target: SiteTarget::Site(_), .. })));
}

/// The shared realm with an Elementalist and an Observatory, so Air spells are castable.
fn spell_realm(spell: &str) -> GameState {
    let mut state = realm();
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].card = card("Elementalist");
    state.sites[4] = Some(Site::played(card("Observatory"), 0, 4));
    state.players[0].hand = vec![card(spell)];
    state.gain_mana(0, 10);
    state
}

fn cast_untargeted(state: &mut GameState, registry: &StaticScriptRegistry) {
    let caster_id = state.players[0].avatar_unit_id;
    act(state, registry, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
}

fn flies(state: &GameState, id: u16) -> bool {
    state.unit_keywords(&state.units[state.unit_index(id).unwrap()]).has(sorcery_engine::cards::Keywords::AIRBORNE)
}

#[test]
fn witching_hour_gives_your_evil_spellcaster_and_spirit_allies_airborne_and_power_until_end_of_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = spell_realm("Witching Hour");
    let evil = minion(&mut state, "Lesser Blood Demon", 0, 1);
    let spirit = minion(&mut state, "Nanurluk", 0, 2);
    let wizard = minion(&mut state, "Apprentice Wizard", 0, 3);
    let plain = minion(&mut state, "Foot Soldier", 0, 6);
    let enemy_evil = minion(&mut state, "Lesser Blood Demon", 1, 11);
    let avatar = state.players[0].avatar_unit_id;
    let before: Vec<(u16, i16)> = [evil, spirit, wizard, plain, enemy_evil, avatar].map(|id| (id, power_of(&state, id))).to_vec();
    assert!(![evil, spirit, wizard, avatar].iter().any(|&id| flies(&state, id)));

    cast_untargeted(&mut state, &registry);
    for &(id, base) in &before {
        let buffed = [evil, spirit, wizard, avatar].contains(&id);
        assert_eq!(power_of(&state, id), base + i16::from(buffed), "unit {id}");
        assert_eq!(flies(&state, id), buffed, "unit {id}");
    }

    // A minion that arrives afterwards is not covered, and the effect ends with the turn.
    let late = minion(&mut state, "Lesser Blood Demon", 0, 7);
    assert!(!flies(&state, late));
    act(&mut state, &registry, 0, Action::EndTurn);
    for &(id, base) in &before {
        assert_eq!(power_of(&state, id), base, "unit {id}");
        assert!(!flies(&state, id), "unit {id}");
    }
}

fn skeleton_squares(state: &GameState, owner: u8) -> Vec<u8> {
    let mut squares: Vec<u8> = state
        .units
        .iter()
        .filter(|unit| unit.card == card("Skeleton") && unit.controller == owner)
        .map(|unit| unit.sq)
        .collect();
    squares.sort();
    squares
}

#[test]
fn raise_militia_summons_a_skeleton_to_each_allied_site_that_borders_an_enemy_site() {
    let registry = StaticScriptRegistry::build();
    // Squares 0 to 9 are allied (rows 0 and 1) and 10 to 19 are the enemy's (rows 2 and 3).
    let mut state = spell_realm("Raise Militia");
    state.sites[12] = None; // a void is not an enemy site
    state.sites[11].as_mut().unwrap().controller = 0; // an allied site inside enemy ground
    let mana = state.available_mana(0);
    cast_untargeted(&mut state, &registry);

    // Row 1 borders row 2 directly above. Diagonals do not count. The void at 12 gives 7 no enemy neighbour.
    // The allied 11 borders the enemy sites at 10 and 16.
    assert_eq!(skeleton_squares(&state, 0), vec![5, 8, 9, 11]);
    assert!(skeleton_squares(&state, 1).is_empty());
    assert_eq!(state.available_mana(0), mana - 3);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Raise Militia")]);
    for unit in state.units.iter().filter(|unit| unit.card == card("Skeleton")) {
        assert_eq!(unit.region, Region::Surface);
    }
}

#[test]
fn raise_militia_with_no_enemy_site_summons_nothing() {
    let registry = StaticScriptRegistry::build();
    let mut state = spell_realm("Raise Militia");
    for sq in 10..20u8 {
        state.sites[usize::from(sq)].as_mut().unwrap().controller = 0;
    }
    cast_untargeted(&mut state, &registry);
    assert!(skeleton_squares(&state, 0).is_empty());
}

#[test]
fn vindictive_nation_charges_one_life_for_flooding_a_nearby_allied_site_and_nothing_for_a_far_one() {
    let registry = StaticScriptRegistry::build();
    for (nation, charged) in [(8u8, true), (18u8, false)] {
        let mut state = realm();
        let avatar = state.players[0].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].card = card("Waveshaper");
        state.units[slot].sq = 2;
        state.sites[2] = Some(Site::played(card("Pond"), 0, 2));
        for sq in [7u8, nation] {
            state.sites[usize::from(sq)] = Some(Site::played(card(if sq == nation { "Vindictive Nation" } else { "Valley" }), 1, sq));
        }
        let life = state.avatar_of(0).unwrap().life;
        let flood = Action::ActivateAbility {
            source_id: avatar,
            ability: Activation::Printed { slot: 0, target_sq: Some(7), target_unit: None },
        };
        act(&mut state, &registry, 0, flood);
        assert_ne!(state.terrain_masks().water & (1 << 7), 0, "the site is flooded");
        assert_eq!(state.avatar_of(0).unwrap().life, life - i16::from(charged), "Nation at {nation}");
    }
}

/// FAQ, Vindictive Nation: "the act of silencing literally triggers Vindictive Nation's ability".
#[test]
fn vindictive_nation_charges_for_a_site_acid_rain_silences() {
    let registry = StaticScriptRegistry::build();
    // Acid Rain covers squares 7, 8, 12 and 13.
    for (sites, already, charged) in [
        (&[(8u8, "Vindictive Nation", 1u8)][..], None, 1),
        (&[(6, "Vindictive Nation", 1), (7, "Valley", 1)], None, 1),
        (&[(6, "Vindictive Nation", 1), (7, "Valley", 0)], None, 0),
        (&[(6, "Vindictive Nation", 1), (7, "Valley", 1)], Some(7), 0),
        (&[(0, "Vindictive Nation", 1), (7, "Valley", 1)], None, 0),
    ] {
        let mut state = realm();
        for sq in [6usize, 7, 8, 12, 13] {
            state.sites[sq] = None;
        }
        for sq in 0..5u8 {
            state.sites[usize::from(sq)] = Some(Site::played(card("Pond"), 0, sq));
        }
        for &(sq, name, owner) in sites {
            state.sites[usize::from(sq)] = Some(Site::played(card(name), owner, sq));
        }
        if let Some(sq) = already {
            state.sites[sq as usize].as_mut().unwrap().silenced = true;
        }
        state.players[0].hand.clear();
        state.players[0].hand.push(card("Acid Rain"));
        let life = state.avatar_of(0).unwrap().life;
        let cast = expand_actions_with(&state, 0, &registry).into_iter()
            .find(|action| matches!(action, Action::CastAura { anchor_sq: 7, .. }))
            .expect("Acid Rain can be cast");
        act(&mut state, &registry, 0, cast);
        assert_eq!(life - state.avatar_of(0).unwrap().life, charged, "{sites:?} {already:?}");
    }
}

#[test]
fn vindictive_nation_charges_for_the_sites_leadworks_silences() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Vindictive Nation"), 1, 8));
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
    let life = state.avatar_of(0).unwrap().life;
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    state.units[0].sq = 2;
    play_site(&mut state, &registry, "Leadworks", 3);
    assert!(state.site_is_silenced(7) && state.site_is_silenced(8));
    assert_eq!(life - state.avatar_of(0).unwrap().life, 2);
}

fn kill(state: &mut GameState, id: u16) {
    sorcery_engine::effects::deal_damage_to_unit_id(state, id, 20);
    check_state_based(state);
}

#[test]
fn purgatory_charges_the_controller_of_any_evil_minion_that_dies_nearby() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Purgatory"), 1, 7));
    let ally = minion(&mut state, "Lesser Blood Demon", 0, 6);
    let enemy = minion(&mut state, "Lesser Blood Demon", 1, 12);
    let far = minion(&mut state, "Lesser Blood Demon", 0, 4);
    let living = minion(&mut state, "Bosk Troll", 0, 8);
    let own_site_owner = state.avatar_of(1).unwrap().life;
    let mine = state.avatar_of(0).unwrap().life;

    // Evil on either side pays through its own controller, whoever owns Purgatory. Non-Evil and distant deaths do not.
    kill(&mut state, living);
    kill(&mut state, far);
    assert_eq!((state.avatar_of(0).unwrap().life, state.avatar_of(1).unwrap().life), (mine, own_site_owner));
    kill(&mut state, ally);
    assert_eq!((state.avatar_of(0).unwrap().life, state.avatar_of(1).unwrap().life), (mine - 1, own_site_owner));
    kill(&mut state, enemy);
    assert_eq!((state.avatar_of(0).unwrap().life, state.avatar_of(1).unwrap().life), (mine - 1, own_site_owner - 1));

    // A silenced Purgatory does nothing.
    state.sites[7].as_mut().unwrap().silenced = true;
    let again = minion(&mut state, "Lesser Blood Demon", 0, 6);
    kill(&mut state, again);
    assert_eq!(state.avatar_of(0).unwrap().life, mine - 1);
}

#[test]
fn polar_shift_south_wraps_the_southern_row_to_the_north_and_vindictive_counts_sites_before_the_move() {
    use sorcery_engine::grid::CardinalDirection;

    let registry = StaticScriptRegistry::build();
    let mut state = spell_realm("Polar Shift");
    state.sites[3] = Some(Site::played(card("Pond"), 0, 3));
    for sq in 10..20u8 {
        if sq != 12 && sq != 17 {
            state.sites[usize::from(sq)] = None;
        }
    }
    state.sites[12] = Some(Site::played(card("Vindictive Nation"), 1, 12));
    let rider_bottom = minion(&mut state, "Bosk Troll", 0, 2);
    let rider_top = minion(&mut state, "Bosk Troll", 1, 17);
    let life = state.avatar_of(0).unwrap().life;
    let hand = state.players[0].hand.len();

    cast_untargeted(&mut state, &registry);
    let south = Action::ChooseDirection { direction: CardinalDirection::South };
    assert!(expand_actions_with(&state, 0, &registry).contains(&south));
    act(&mut state, &registry, 0, south);

    // Every column steps one row south and the southernmost row wraps to the northernmost.
    assert_eq!(state.sites[17].unwrap().owner, 0, "the southernmost row wrapped to the north");
    assert_eq!(state.sites[7].unwrap().card, card("Vindictive Nation"));
    assert_eq!(state.sites[12].unwrap().card, card("Valley"));
    assert_eq!(state.sites[2].unwrap().owner, 0, "the site from row 1 stepped into row 0");
    assert_eq!((at(&state, rider_bottom), at(&state, rider_top)), (Some(17), Some(12)), "occupants ride their sites");
    // The Nation and the site below it were both nearby it before the move: 3 life for each.
    assert_eq!(state.avatar_of(0).unwrap().life, life - 6);
    assert_eq!(state.players[0].hand.len(), hand, "the spell left and a spell was drawn");
}

#[test]
fn polar_shift_fails_when_it_would_strand_an_edge_of_the_world_from_the_void() {
    use sorcery_engine::grid::CardinalDirection;

    let registry = StaticScriptRegistry::build();
    for (name, shifts) in [("Edge of the World", false), ("Valley", true)] {
        // Bedrock pins column 1, so the site at 6 stays put while column 0 closes the void at 5.
        let mut state = spell_realm("Polar Shift");
        state.sites[3] = Some(Site::played(card("Pond"), 0, 3));
        state.sites[5] = None;
        state.sites[6] = Some(Site::played(card(name), 0, 6));
        state.sites[11] = Some(Site::played(card("Bedrock"), 1, 11));
        let before: Vec<_> = state.sites.iter().map(|site| site.map(|site| site.card)).collect();
        cast_untargeted(&mut state, &registry);
        let south = Action::ChooseDirection { direction: CardinalDirection::South };
        act(&mut state, &registry, 0, south);
        assert_eq!(state.sites[5].is_some(), shifts, "{name}");
        let after: Vec<_> = state.sites.iter().map(|site| site.map(|site| site.card)).collect();
        assert_eq!(after == before, !shifts, "{name}");
    }
}

fn persecutor_realm() -> (GameState, u16) {
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].card = card("Persecutor");
    (state, avatar)
}

fn persecutor_options(state: &GameState, registry: &StaticScriptRegistry, avatar: u16) -> Vec<(Option<u8>, Option<u16>)> {
    expand_actions_with(state, 0, registry)
        .into_iter()
        .filter_map(|action| match action {
            Action::ActivateAbility {
                source_id,
                ability: Activation::Printed { slot: 0, target_sq, target_unit },
            } if source_id == avatar => {
                Some((target_sq, target_unit))
            }
            _ => None,
        })
        .filter(|(sq, unit)| sq.is_some() || unit.is_some())
        .collect()
}

fn pass_turns(state: &mut GameState, registry: &StaticScriptRegistry) {
    use sorcery_engine::engine::DeckChoice;
    let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
    act(state, registry, 0, Action::EndTurn);
    act(state, registry, 1, draw);
    act(state, registry, 1, Action::EndTurn);
    act(state, registry, 0, draw);
}

fn persecute(avatar: u16, sq: Option<u8>, unit: Option<u16>) -> Action {
    Action::ActivateAbility {
        source_id: avatar,
        ability: Activation::Printed { slot: 0, target_sq: sq, target_unit: unit },
    }
}

#[test]
fn persecutor_steps_toward_the_closest_evil_and_any_tie_is_the_players_choice() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar) = persecutor_realm();
    // No Evil anywhere: the only options are brands.
    let enemy = minion(&mut state, "Bosk Troll", 1, 11);
    assert!(persecutor_options(&state, &registry, avatar).iter().all(|(sq, _)| sq.is_none()));

    // Evil at 12 is four steps away, so 1 and 5 both start a shortest route. Nothing else is offered.
    let evil = minion(&mut state, "Lesser Blood Demon", 1, 12);
    let steps: Vec<u8> = persecutor_options(&state, &registry, avatar).into_iter().filter_map(|(sq, _)| sq).collect();
    assert_eq!(steps, vec![1, 5]);
    let _ = evil;

    act(&mut state, &registry, 0, persecute(avatar, Some(5), None));
    assert_eq!(at(&state, avatar), Some(5));
    // The step used the turn: neither another step nor a brand is offered.
    assert!(persecutor_options(&state, &registry, avatar).is_empty());
    let illegal = persecute(avatar, None, Some(enemy));
    assert!(apply_action_with::<false, _>(&mut state, 0, illegal, &registry, &mut Vec::new()).is_err());

    // The ability is available again next turn for the same player.
    pass_turns(&mut state, &registry);
    assert!(!persecutor_options(&state, &registry, avatar).is_empty());
}

#[test]
fn persecutor_brand_reaches_any_enemy_keeps_its_ward_and_ends_with_the_turn() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar) = persecutor_realm();
    let hidden = minion(&mut state, "Bosk Troll", 1, 14);
    let slot = state.unit_index(hidden).unwrap();
    state.units[slot].stealth = true;
    state.units[slot].ward = true;
    let buried = summon_token_at(&mut state, "Cave Trolls", 1, 18, Region::Underground).unwrap();
    let ally = minion(&mut state, "Bosk Troll", 0, 6);
    let enemy_avatar = state.players[1].avatar_unit_id;

    let brands: Vec<u16> = persecutor_options(&state, &registry, avatar).into_iter().filter_map(|(_, unit)| unit).collect();
    assert!(brands.contains(&hidden) && brands.contains(&buried) && brands.contains(&enemy_avatar));
    assert!(!brands.contains(&ally) && !brands.contains(&avatar));

    act(&mut state, &registry, 0, persecute(avatar, None, Some(hidden)));
    let slot = state.unit_index(hidden).unwrap();
    assert!(state.units[slot].ward, "branding does not target, so the Ward stays");
    assert!(state.treats_as_evil(&state.units[slot], 0));
    assert!(!state.treats_as_evil(&state.units[state.unit_index(buried).unwrap()], 0));
    // The brand is the turn's use. A step is not offered afterwards either.
    assert!(persecutor_options(&state, &registry, avatar).is_empty());

    act(&mut state, &registry, 0, Action::EndTurn);
    assert!(!state.treats_as_evil(&state.units[state.unit_index(hidden).unwrap()], 0));
}

#[test]
fn persecutor_offers_nothing_while_silenced_or_when_already_on_the_closest_evil() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar) = persecutor_realm();
    minion(&mut state, "Lesser Blood Demon", 1, 0);
    assert!(persecutor_options(&state, &registry, avatar).iter().all(|(sq, _)| sq.is_none()), "no step when standing with the Evil");
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].silenced = true;
    assert!(persecutor_options(&state, &registry, avatar).is_empty());
}

#[test]
fn myrmidons_burrow_and_their_power_follows_the_span_of_land_as_it_is_cut() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let myrmidons = minion(&mut state, "Myrmidons", 0, 6);
    let slot = state.unit_index(myrmidons).unwrap();
    state.units[slot].entered_turn = 1;
    assert_eq!(power_of(&state, myrmidons), 20, "a whole realm of land is one span of twenty");

    // Burrowing: an Underground step is offered and taken, and the span still counts.
    let dive = Action::MoveUnit { unit_id: myrmidons, dest: Loc { sq: 6, region: Region::Underground } };
    let offers = expand_actions_with(&state, 0, &registry);
    let underground: Vec<_> = offers
        .iter()
        .filter(|a| matches!(a, Action::MoveUnit { unit_id, dest } if *unit_id == myrmidons && dest.region == Region::Underground))
        .collect();
    assert!(!underground.is_empty(), "Burrowing offers underground destinations: {offers:?}");
    let target = if offers.contains(&dive) { dive } else { *underground[0] };
    act(&mut state, &registry, 0, target);
    let slot = state.unit_index(myrmidons).unwrap();
    assert_eq!(state.units[slot].region, Region::Underground);
    assert_eq!(power_of(&state, myrmidons), 20);

    // A flooded site leaves the span.
    state.flood_site(12, 0);
    assert_eq!(power_of(&state, myrmidons), 19);

    // A column of water cuts the span in two, and only the Myrmidons' side counts.
    let mut cut = realm();
    let west = minion(&mut cut, "Myrmidons", 0, 0);
    for sq in [1, 6, 11, 16] {
        cut.flood_site(sq, 0);
    }
    assert_eq!(power_of(&cut, west), 4);
}

fn ready(state: &mut GameState, id: u16) {
    let slot = state.unit_index(id).unwrap();
    state.units[slot].entered_turn = 1;
}

fn set_cemetery(state: &mut GameState, player: usize, names: &[&str]) {
    state.players[player].cemetery.clear();
    for name in names {
        state.players[player].cemetery.push(card(name));
    }
}

fn offered(state: &GameState, registry: &StaticScriptRegistry, action: Action) -> bool {
    expand_actions_with(state, 0, registry).contains(&action)
}

#[test]
fn nanurluk_charges_only_while_a_bear_or_site_is_in_its_controllers_cemetery() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let nanurluk = minion(&mut state, "Nanurluk", 0, 6);
    let victim = minion(&mut state, "Bosk Troll", 1, 6);
    let attack = Action::AttackUnit { attacker_id: nanurluk, target_id: victim };
    assert!(!offered(&state, &registry, attack), "it entered this turn, so it cannot attack without Charge");

    // Non-Bears and the opponent's cemetery do not count.
    set_cemetery(&mut state, 0, &["Bosk Troll", "Skeleton"]);
    set_cemetery(&mut state, 1, &["Brown Bears", "Valley"]);
    assert!(!offered(&state, &registry, attack));

    for bear in ["Brown Bears", "Polar Bears", "Bearserker", "Bruin", "Valley"] {
        set_cemetery(&mut state, 0, &[bear]);
        assert!(offered(&state, &registry, attack), "{bear}");
    }
    state.players[0].cemetery.clear();
    assert!(!offered(&state, &registry, attack), "Charge ends when the cemetery no longer qualifies");

    set_cemetery(&mut state, 0, &["Brown Bears"]);
    act(&mut state, &registry, 0, attack);
    assert!(damage_of(&state, victim).is_none_or(|damage| damage > 0), "the charge attack was resolved");
}

#[test]
fn the_white_death_is_lethal_only_while_stealthed() {
    let registry = StaticScriptRegistry::build();
    for stealthed in [true, false] {
        let mut state = realm();
        let death = minion(&mut state, "The White Death", 0, 6);
        ready(&mut state, death);
        let slot = state.unit_index(death).unwrap();
        state.units[slot].stealth = stealthed;
        let victim = minion(&mut state, "Bosk Troll", 1, 6);
        let slot = state.unit_index(victim).unwrap();
        state.units[slot].power_mod = 3;
        assert!(power_of(&state, death) < state.unit_defence(&state.units[state.unit_index(victim).unwrap()]));
        act(&mut state, &registry, 0, Action::AttackUnit { attacker_id: death, target_id: victim });
        assert_eq!(state.unit_index(victim).is_none(), stealthed, "stealthed={stealthed}");
    }
}

#[test]
fn plumed_pegasus_is_attacked_only_by_airborne_units_and_attacks_and_moves_over_the_ground() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let pegasus = minion(&mut state, "Plumed Pegasus", 1, 6);
    let ground = minion(&mut state, "Bosk Troll", 0, 6);
    let flier = minion(&mut state, "Cloud Spirit", 0, 6);
    for id in [pegasus, ground, flier] {
        ready(&mut state, id);
    }
    assert!(!offered(&state, &registry, Action::AttackUnit { attacker_id: ground, target_id: pegasus }));
    assert!(offered(&state, &registry, Action::AttackUnit { attacker_id: flier, target_id: pegasus }));

    // On its own turn the Pegasus attacks a ground minion and flies diagonally where a ground minion cannot.
    state.active_player = 1;
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(offers.contains(&Action::AttackUnit { attacker_id: pegasus, target_id: ground }));
    assert!(offers.contains(&Action::MoveUnit { unit_id: pegasus, dest: Loc { sq: 7, region: Region::Surface } }));
    let walker = minion(&mut state, "Bosk Troll", 1, 16);
    ready(&mut state, walker);
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(!offers.contains(&Action::MoveUnit { unit_id: walker, dest: Loc { sq: 12, region: Region::Surface } }));
}

#[test]
fn spectral_stalker_walks_into_the_void_where_a_ground_minion_cannot() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = None;
    let stalker = minion(&mut state, "Spectral Stalker", 0, 6);
    let troll = minion(&mut state, "Bosk Troll", 0, 2);
    ready(&mut state, stalker);
    ready(&mut state, troll);
    let into = Action::MoveUnit { unit_id: stalker, dest: Loc { sq: 7, region: Region::Void } };
    assert!(offered(&state, &registry, into));
    assert!(!offered(&state, &registry, Action::MoveUnit { unit_id: troll, dest: Loc { sq: 7, region: Region::Void } }));
    assert!(!offered(&state, &registry, Action::MoveUnit { unit_id: troll, dest: Loc { sq: 7, region: Region::Surface } }));
    act(&mut state, &registry, 0, into);
    let slot = state.unit_index(stalker).unwrap();
    assert_eq!((state.units[slot].sq, state.units[slot].region), (7, Region::Void));
}

#[test]
fn persecutor_ignores_a_closer_evil_in_another_region_when_stepping() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar) = persecutor_realm();
    // The Evil Stalker in the void at 2 is two steps off by way of 1. The Evil demon at 15 is three steps off by way of 5.
    state.sites[2] = None;
    let stalker = summon_token_at(&mut state, "Spectral Stalker", 1, 2, Region::Void).unwrap();
    assert!(state.treats_as_evil(&state.units[state.unit_index(stalker).unwrap()], 0));
    minion(&mut state, "Lesser Blood Demon", 1, 15);
    let steps: Vec<u8> = persecutor_options(&state, &registry, avatar).into_iter().filter_map(|(sq, _)| sq).collect();
    assert_eq!(steps, vec![5]);
    act(&mut state, &registry, 0, persecute(avatar, Some(5), None));
    assert_eq!(at(&state, avatar), Some(5));
}

#[test]
fn mudslide_moves_an_oversized_unit_once_when_only_its_far_side_is_in_the_column() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    // Occupies 6, 7, 11 and 12. Only 7 and 12 are in the chosen column.
    let giant = minion(&mut state, "Mountain Giant", 1, 6);
    let neighbour = minion(&mut state, "Bosk Troll", 0, 6);
    play_site(&mut state, &registry, "Mudslide", 2);
    act(&mut state, &registry, 0, slide(CardinalDirection::East));
    assert_eq!(at(&state, giant), Some(7));
    assert_eq!(at(&state, neighbour), Some(6));
}
