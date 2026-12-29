use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Border, Region, bit};
use sorcery_engine::state::{Aura, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card("Elementalist"),
        spellbook: vec![card("Zap!"); 10],
        atlas: vec![card("Valley"); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card(spell));
    state.gain_mana(0, 15);
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let name = match square {
            0..=3 => "Pond",
            4..=6 => "Observatory",
            7..=9 => "Active Volcano",
            _ => "Valley",
        };
        *slot = Some(Site::played(card(name), 0, square as u8));
    }
    place_avatar(&mut state, 0, 0);
    place_avatar(&mut state, 1, 19);
    state
}

fn place_avatar(state: &mut GameState, player: u8, sq: u8) {
    let id = state.players[usize::from(player)].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].sq = sq;
}

fn apply_traced(state: &mut GameState, player: u8, action: Action) -> Vec<TraceHit> {
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, player, action, &StaticScriptRegistry::build(), &mut trace)
        .unwrap_or_else(|error| panic!("{action:?} was refused: {error}"));
    trace
}

fn apply(state: &mut GameState, player: u8, action: Action) {
    apply_traced(state, player, action);
}

fn offered(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn choose(state: &mut GameState, action: Action) -> Vec<TraceHit> {
    assert!(offered(state, 0).contains(&action), "expected {action:?} to be offered");
    apply_traced(state, 0, action)
}

fn cast(state: &mut GameState, target_unit: Option<u16>) {
    let caster_id = state.players[0].avatar_unit_id;
    let target_sq = target_unit.and_then(|id| unit_sq(state, id));
    let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq, target_unit };
    let bare = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit };
    let action = if offered(state, 0).contains(&bare) { bare } else { action };
    assert!(offered(state, 0).contains(&action), "expected {action:?} to be legal");
    apply(state, 0, action);
}

fn direction(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

fn spawn(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, owner, sq, Region::Surface).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

fn unit_sq(state: &GameState, id: u16) -> Option<u8> {
    state.unit_index(id).map(|index| state.units[index].sq)
}

fn damage(state: &GameState, id: u16) -> i16 {
    state.units[state.unit_index(id).unwrap()].damage
}

fn alive(state: &GameState, id: u16) -> bool {
    state.unit_index(id).is_some()
}

/// A Wall of Fire on the border between `square` and its neighbour in `direction`.
fn wall_of_fire(state: &mut GameState, square: u8, direction: CardinalDirection, other: u8) {
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card("Wall of Fire"),
        owner: 1,
        controller: 1,
        sq_mask: bit(square) | bit(other),
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: Some(Border { square, direction }),
    });
}

fn forced_steps(trace: &[TraceHit], unit: u16) -> Vec<u8> {
    trace
        .iter()
        .filter_map(|hit| match hit.hook_kind {
            HookKind::ForcedStep { mover, to } if mover == unit => Some(to.sq),
            _ => None,
        })
        .collect()
}

#[test]
fn slide_takes_each_step_in_order_and_crosses_a_wall_of_fire() {
    let mut state = realm("Slide");
    wall_of_fire(&mut state, 6, CardinalDirection::East, 7);
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 5);
    cast(&mut state, Some(ally));
    let trace = choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(unit_sq(&state, ally), Some(9));
    assert_eq!(forced_steps(&trace, ally), [6, 7, 8, 9], "one forced step per square");
    assert_eq!(damage(&state, ally), 3, "the wall between 6 and 7 hits the unit as it crosses");
}

#[test]
fn slide_runs_site_arrival_effects_at_every_square_it_passes() {
    let mut state = realm("Slide");
    state.sites[7] = Some(Site::played(card("Bottomless Pit"), 1, 7));
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 5);
    let beyond = spawn(&mut state, "Ten-tonne Slug", 1, 9);
    cast(&mut state, Some(ally));
    let trace = choose(&mut state, direction(CardinalDirection::East));
    assert!(!alive(&state, ally), "Bottomless Pit swallows the unit as it enters the site");
    assert_eq!(forced_steps(&trace, ally), [6, 7], "the slide ends where the unit died");
    assert_eq!(unit_sq(&state, beyond), Some(9));
}

#[test]
fn slide_may_choose_a_direction_the_unit_cannot_move_in() {
    let mut state = realm("Slide");
    state.players[0].spellbook.push(card("Zap!"));
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 5);
    cast(&mut state, Some(ally));
    for toward in CardinalDirection::ALL {
        assert!(offered(&state, 0).contains(&direction(toward)));
    }
    let trace = choose(&mut state, direction(CardinalDirection::West));
    assert_eq!(unit_sq(&state, ally), Some(5));
    assert!(forced_steps(&trace, ally).is_empty());
    assert_eq!(state.players[0].hand, [card("Zap!")], "the spell is still drawn");
}

#[test]
fn slide_moves_a_disabled_enemy_without_using_its_own_movement() {
    let mut state = realm("Slide");
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    let index = state.unit_index(enemy).unwrap();
    state.units[index].disabled = true;
    cast(&mut state, Some(enemy));
    let trace = choose(&mut state, direction(CardinalDirection::West));
    assert_eq!(unit_sq(&state, enemy), Some(15));
    assert_eq!(forced_steps(&trace, enemy), [16, 15]);
    assert!(
        !trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::MovementStep { mover, .. } if mover == enemy)),
        "forced movement is not the unit's own step"
    );
}

#[test]
fn snowball_carries_each_unit_over_the_walls_between_it_and_the_end() {
    let mut state = realm("Snowball");
    place_avatar(&mut state, 0, 10);
    wall_of_fire(&mut state, 11, CardinalDirection::East, 12);
    let behind = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    let ahead = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let last = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    cast(&mut state, None);
    let trace = choose(&mut state, direction(CardinalDirection::East));
    for id in [behind, ahead, last] {
        assert_eq!(unit_sq(&state, id), Some(14));
    }
    assert_eq!(forced_steps(&trace, behind), [11, 12, 13, 14]);
    assert_eq!(forced_steps(&trace, ahead), [13, 14]);
    assert_eq!(damage(&state, behind), 3 + 3, "the wall hits the unit that crosses it, then the snowball");
    assert_eq!(damage(&state, ahead), 3, "a unit picked up beyond the wall never crosses it");
    assert_eq!(damage(&state, last), 3);
}

#[test]
fn snowball_unit_stopped_by_a_swallowing_site_is_not_in_the_snowball() {
    let mut state = realm("Snowball");
    place_avatar(&mut state, 0, 10);
    state.sites[12] = Some(Site::played(card("Bottomless Pit"), 1, 12));
    let doomed = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    let beyond = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    cast(&mut state, None);
    choose(&mut state, direction(CardinalDirection::East));
    assert!(!alive(&state, doomed));
    assert_eq!(damage(&state, beyond), 1, "only the unit that reached the end counts toward the size");
}

#[test]
fn when_the_peaks_fell_carries_snow_over_walls_before_it_stops() {
    let mut state = realm("When the Peaks Fell");
    wall_of_fire(&mut state, 11, CardinalDirection::North, 16);
    let start = spawn(&mut state, "Ten-tonne Slug", 1, 6);
    let middle = spawn(&mut state, "Ten-tonne Slug", 1, 11);
    let end = spawn(&mut state, "Ten-tonne Slug", 1, 16);
    cast(&mut state, None);
    choose(&mut state, Action::ChooseSquare { sq: Some(6) });
    let trace = choose(&mut state, Action::ChooseSquare { sq: None });
    assert_eq!(forced_steps(&trace, start), [11, 16]);
    assert_eq!(damage(&state, start), 3 + 3, "snow damage and the wall it crossed");
    assert_eq!(damage(&state, middle), 3 + 3);
    assert_eq!(damage(&state, end), 3, "the unit already at the end crossed nothing");
    for id in [start, middle, end] {
        assert_eq!(unit_sq(&state, id), Some(16));
    }
}

#[test]
fn recall_runs_the_site_arrival_effects_of_the_casters_location() {
    let mut state = realm("Recall");
    state.sites[0] = Some(Site::played(card("Bottomless Pit"), 1, 0));
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 12);
    let safe = spawn(&mut state, "Ten-tonne Slug", 0, 13);
    cast(&mut state, None);
    choose(&mut state, Action::ChooseTarget { target_id: Some(ally) });
    choose(&mut state, Action::ChooseTarget { target_id: None });
    assert!(!alive(&state, ally), "teleporting onto Bottomless Pit counts as entering it");
    assert_eq!(unit_sq(&state, safe), Some(13), "a unit that was not chosen stays");
    assert!(state.players[0].cemetery.contains(&card("Recall")));
}

fn abaddon_realm() -> (GameState, u16) {
    let mut state = realm("Zap!");
    state.players[0].hand.clear();
    let succubus = spawn(&mut state, "Abaddon Succubus", 0, 6);
    (state, succubus)
}

fn activate(state: &mut GameState, source_id: u16, target_unit: u16) -> Vec<TraceHit> {
    let action = Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target_unit) },
    };
    assert!(offered(state, 0).contains(&action), "expected {action:?} to be offered");
    apply_traced(state, 0, action)
}

#[test]
fn abaddon_succubus_lure_is_a_step_that_crosses_a_wall_of_fire() {
    let (mut state, succubus) = abaddon_realm();
    wall_of_fire(&mut state, 6, CardinalDirection::East, 7);
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let avatar = state.players[0].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].life = 15;
    let trace = activate(&mut state, succubus, enemy);
    assert_eq!(unit_sq(&state, enemy), Some(6));
    assert_eq!(damage(&state, enemy), 3 + 2, "the wall as it steps across, then the Succubus");
    assert_eq!(state.units[state.unit_index(avatar).unwrap()].life, 17);
    assert!(
        trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::MovementStep { mover, .. } if mover == enemy)),
        "the lured unit takes its own step"
    );
}

#[test]
fn abaddon_succubus_heals_when_the_lured_unit_dies_as_it_arrives() {
    // Codex, Splitting Events: a trigger interrupts the ability after the step, then the rest of it resolves.
    let pit = |state: &mut GameState| state.sites[6] = Some(Site::played(card("Bottomless Pit"), 1, 6));
    let wall = |state: &mut GameState| wall_of_fire(state, 6, CardinalDirection::East, 7);
    for (kill, name) in [(&pit as &dyn Fn(&mut GameState), "Ten-tonne Slug"), (&wall, "Foot Soldier")] {
        let (mut state, succubus) = abaddon_realm();
        kill(&mut state);
        let enemy = spawn(&mut state, name, 1, 7);
        let avatar = state.players[0].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].life = 15;
        activate(&mut state, succubus, enemy);
        assert!(!alive(&state, enemy) && alive(&state, succubus));
        assert_eq!(state.units[state.unit_index(avatar).unwrap()].life, 17, "{name}");
    }
}

#[test]
fn gloam_toads_drag_crosses_a_wall_of_fire_before_the_strike() {
    let mut state = realm("Zap!");
    state.players[0].hand.clear();
    wall_of_fire(&mut state, 6, CardinalDirection::East, 7);
    let toads = spawn(&mut state, "Gloam Toads", 0, 6);
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let drag = |strike: bool| Action::ActivateAbility {
        source_id: toads,
        ability: Activation::Printed {
            slot: 0,
            target_sq: strike.then_some(6),
            target_unit: Some(enemy),
        },
    };
    assert!(offered(&state, 0).contains(&drag(true)) && offered(&state, 0).contains(&drag(false)));
    let mut dragged = state.clone();
    let trace = apply_traced(&mut dragged, 0, drag(false));
    assert_eq!(unit_sq(&dragged, enemy), Some(6));
    assert_eq!(damage(&dragged, enemy), 3, "the wall hits the dragged unit");
    assert_eq!(forced_steps(&trace, enemy), [6], "a drag is forced movement");

    apply(&mut state, 0, drag(true));
    assert!(!alive(&state, enemy), "3 from the wall and 6 from the strike kill a 7 defence unit");
}

fn strike_choice(victim: Option<u16>) -> Action {
    Action::ChooseTarget { target_id: victim }
}

#[test]
fn grapple_shot_drags_the_ally_through_a_wall_then_may_strike_the_hit_unit() {
    let mut state = realm("Grapple Shot");
    wall_of_fire(&mut state, 11, CardinalDirection::East, 12);
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    let mut declined = state.clone();
    for state in [&mut state, &mut declined] {
        cast(state, Some(ally));
        let trace = choose(state, direction(CardinalDirection::East));
        assert_eq!(forced_steps(&trace, ally), [11, 12, 13, 14], "the whole flight path is walked");
        assert_eq!(unit_sq(state, ally), Some(14));
        assert_eq!(damage(state, ally), 3, "the wall between 11 and 12 hits the dragged ally");
        assert!(state.players[0].cemetery.contains(&card("Grapple Shot")));
    }
    choose(&mut state, strike_choice(Some(enemy)));
    assert!(!alive(&state, enemy), "the ally strikes for its power once it arrives");
    choose(&mut declined, strike_choice(None));
    assert_eq!(damage(&declined, enemy), 0);
    assert!(!offered(&declined, 0).contains(&strike_choice(Some(enemy))));
}

#[test]
fn grapple_shot_ally_that_dies_on_the_way_does_not_strike() {
    let mut state = realm("Grapple Shot");
    state.sites[12] = Some(Site::played(card("Bottomless Pit"), 1, 12));
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    cast(&mut state, Some(ally));
    choose(&mut state, direction(CardinalDirection::East));
    assert!(!alive(&state, ally), "the Pit swallows the ally as it enters");
    assert!(!offered(&state, 0).contains(&strike_choice(Some(enemy))));
    assert_eq!(damage(&state, enemy), 0);
}

#[test]
fn grapple_shot_does_nothing_for_a_disabled_ally() {
    let mut state = realm("Grapple Shot");
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    spawn(&mut state, "Ten-tonne Slug", 1, 14);
    let index = state.unit_index(ally).unwrap();
    state.units[index].disabled = true;
    cast(&mut state, Some(ally));
    assert_eq!(unit_sq(&state, ally), Some(10));
    assert!(!offered(&state, 0).contains(&direction(CardinalDirection::East)), "no projectile is shot");
    assert!(state.players[0].cemetery.contains(&card("Grapple Shot")), "the spell is still spent");
}

fn hook_realm() -> (GameState, u16, u16) {
    let mut state = realm("Zap!");
    state.players[0].hand.clear();
    let bearer = spawn(&mut state, "Foot Soldier", 0, 10);
    let id = state.alloc_id();
    state.artifacts.push(sorcery_engine::state::Artifact {
        id,
        card: card("Meat Hook"),
        owner: 0,
        controller: 0,
        sq: 10,
        region: Region::Surface,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    (state, bearer, id)
}

fn hook(state: &mut GameState, artifact: u16) {
    let action = Action::ActivateAbility {
        source_id: artifact,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    };
    assert!(offered(state, 0).contains(&action), "expected the bearer to be able to use Meat Hook");
    apply(state, 0, action);
}

#[test]
fn meat_hook_taps_the_bearer_and_drags_the_hit_unit_back_through_a_wall() {
    let (mut state, bearer, artifact) = hook_realm();
    wall_of_fire(&mut state, 11, CardinalDirection::East, 12);
    let victim = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    let mut declined = state.clone();
    for state in [&mut state, &mut declined] {
        hook(state, artifact);
        let trace = choose(state, direction(CardinalDirection::East));
        assert!(state.units[state.unit_index(bearer).unwrap()].tapped);
        assert_eq!(forced_steps(&trace, victim), [12, 11, 10], "pulled back one square at a time");
        assert_eq!(unit_sq(state, victim), Some(10));
        assert_eq!(damage(state, victim), 3, "the wall hits the dragged unit");
        assert!(
            !offered(state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == artifact)),
            "tapped, so the bearer cannot shoot again"
        );
    }
    choose(&mut declined, strike_choice(None));
    assert_eq!(damage(&declined, victim), 3, "declining the fight changes nothing");
    choose(&mut state, strike_choice(Some(victim)));
    assert!(damage(&state, victim) > 3, "the bearer fights the unit that arrived");
}

#[test]
fn meat_hook_with_nothing_hit_only_taps_the_bearer() {
    let (mut state, bearer, artifact) = hook_realm();
    hook(&mut state, artifact);
    choose(&mut state, direction(CardinalDirection::East));
    assert!(state.units[state.unit_index(bearer).unwrap()].tapped);
    assert!(!offered(&state, 0).iter().any(|a| matches!(a, Action::ChooseTarget { .. })));
}

#[test]
fn meat_hook_is_not_offered_when_the_bearer_is_disabled() {
    let (mut state, bearer, artifact) = hook_realm();
    let index = state.unit_index(bearer).unwrap();
    state.units[index].disabled = true;
    assert!(!offered(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == artifact)));
}

fn surface_loc(sq: u8) -> sorcery_engine::grid::Loc {
    sorcery_engine::grid::Loc { sq, region: Region::Surface }
}

fn move_to(state: &mut GameState, unit_id: u16, sq: u8) {
    let action = Action::MoveUnit { unit_id, dest: surface_loc(sq) };
    // A blazing unit is offered every route, so take the first of the shortest.
    let route = offered(state, 0).into_iter().filter(|offer| match offer {
        Action::MoveByPath { unit_id: mover, path, .. } => *mover == unit_id && path.destination() == Some(surface_loc(sq)),
        _ => *offer == action,
    }).min_by_key(|offer| if let Action::MoveByPath { path, .. } = offer { path.steps().count() } else { 0 });
    apply(state, 0, route.unwrap_or_else(|| panic!("expected {action:?} to be offered")));
}

fn intercept_offered(state: &GameState) -> bool {
    let chooser = state.action_player();
    offered(state, chooser).iter().any(|a| matches!(a, Action::Intercept { unit_id: Some(_) }))
}

#[test]
fn blaze_gives_movement_burns_the_trail_when_the_unit_stops_and_cannot_be_intercepted() {
    let mut base = realm("Blaze");
    let walker = spawn(&mut base, "Foot Soldier", 0, 5);
    let behind = spawn(&mut base, "Ten-tonne Slug", 1, 5);
    let passed = spawn(&mut base, "Ten-tonne Slug", 1, 6);
    let beyond = spawn(&mut base, "Ten-tonne Slug", 1, 8);
    let mut plain = base.clone();
    let slug_target = spawn(&mut plain, "Ten-tonne Slug", 1, 6);
    let _ = slug_target;
    let two_steps = Action::MoveUnit { unit_id: walker, dest: sorcery_engine::grid::Loc { sq: 7, region: Region::Surface } };
    assert!(!offered(&base, 0).contains(&two_steps), "a Foot Soldier moves one square on its own");

    cast(&mut base, Some(walker));
    move_to(&mut base, walker, 7);
    assert_eq!(unit_sq(&base, walker), Some(7));
    assert!(!intercept_offered(&base), "Blaze cannot be intercepted");
    assert_eq!(damage(&base, behind), 2, "the location it left");
    assert_eq!(damage(&base, passed), 2, "a location it passed through");
    assert_eq!(damage(&base, beyond), 0, "not on the trail");
    assert_eq!(damage(&base, walker), 0, "the unit itself is not on the trail");
    assert!(base.players[0].cemetery.contains(&card("Blaze")));

    // The same one-square move can be intercepted without Blaze.
    let mut intercepted = realm("Zap!");
    let mover = spawn(&mut intercepted, "Foot Soldier", 0, 5);
    spawn(&mut intercepted, "Ten-tonne Slug", 1, 6);
    move_to(&mut intercepted, mover, 6);
    apply(&mut intercepted, 0, Action::ChooseMoveAttack { attacker_id: mover, target: None });
    assert!(intercept_offered(&intercepted));
}

/// Codex, Path: the player declares the steps. With Blaze the route decides who burns.
#[test]
fn blaze_lets_the_player_choose_the_route() {
    for (via, burned) in [(6, [2, 0]), (10, [0, 2])] {
        let mut state = realm("Blaze");
        let walker = spawn(&mut state, "Foot Soldier", 0, 5);
        let slugs = [6, 10].map(|sq| spawn(&mut state, "Ten-tonne Slug", 1, sq));
        let foe = spawn(&mut state, "Ten-tonne Slug", 1, 11);
        cast(&mut state, Some(walker));
        let path = sorcery_engine::movement::MovePath::from_steps(&[surface_loc(via), surface_loc(11)]).unwrap();
        let route = Action::MoveByPath { unit_id: walker, path, attack: None };
        assert!(offered(&state, 0).contains(&route), "through {via}");
        apply(&mut state, 0, route);
        apply(&mut state, 0, Action::ChooseMoveAttack { attacker_id: walker, target: Some(sorcery_engine::engine::AttackTarget::Unit(foe)) });
        assert_eq!(slugs.map(|id| damage(&state, id)), burned, "through {via}");
    }
}

/// A route may cross itself. The unit departed the square it ends on, so that square burns.
#[test]
fn blaze_burns_a_departed_square_the_unit_comes_back_to() {
    let mut state = realm("Blaze");
    let walker = spawn(&mut state, "Ten-tonne Slug", 0, 5);
    let foe = spawn(&mut state, "Ten-tonne Slug", 1, 6);
    cast(&mut state, Some(walker));
    let path = sorcery_engine::movement::MovePath::from_steps(&[6, 7, 6].map(surface_loc)).unwrap();
    apply(&mut state, 0, Action::MoveByPath { unit_id: walker, path, attack: None });
    if let Some(stay) = offered(&state, 0).into_iter().find(|a| matches!(a, Action::ChooseMoveAttack { target: None, .. })) {
        apply(&mut state, 0, stay);
    }
    assert_eq!((unit_sq(&state, walker), damage(&state, walker), damage(&state, foe)), (Some(6), 2, 2));
}

/// Every route of a fast flier would be hundreds of thousands of offers.
#[test]
fn blaze_offers_a_bounded_number_of_routes() {
    let mut state = realm("Blaze");
    let flier = spawn(&mut state, "Cloud Spirit", 0, 5);
    cast(&mut state, Some(flier));
    let offers = offered(&state, 0);
    let ends: std::collections::HashSet<_> = offers.iter().filter_map(|a| match a {
        Action::MoveByPath { path, .. } => path.destination().map(|at| at.sq),
        _ => None,
    }).collect();
    assert_eq!(ends.len(), 19);
    assert!(offers.len() < 300, "{}", offers.len());
}

#[test]
fn blaze_kills_a_unit_on_the_trail_and_still_burns_when_the_unit_dies_on_the_way() {
    let mut state = realm("Blaze");
    let walker = spawn(&mut state, "Foot Soldier", 0, 5);
    let frail = spawn(&mut state, "Foot Soldier", 1, 5);
    let mut doomed = state.clone();
    cast(&mut state, Some(walker));
    move_to(&mut state, walker, 6);
    assert!(!alive(&state, frail), "2 damage kills a 1 defence unit at the departed location");

    // A unit that dies while moving still leaves its trail burning where it died.
    wall_of_fire(&mut doomed, 6, CardinalDirection::East, 7);
    cast(&mut doomed, Some(walker));
    let path = sorcery_engine::movement::MovePath::from_steps(&[surface_loc(6), surface_loc(7)]).unwrap();
    let across = Action::MoveByPath { unit_id: walker, path, attack: None };
    assert!(offered(&doomed, 0).contains(&across), "the route across the wall is offered");
    apply(&mut doomed, 0, across);
    assert!(!alive(&doomed, walker));
    assert!(!alive(&doomed, frail), "the trail burns even though the unit died crossing the wall");
}

#[test]
fn blaze_lasts_only_for_the_turn_it_was_cast() {
    let mut state = realm("Blaze");
    let walker = spawn(&mut state, "Foot Soldier", 0, 5);
    cast(&mut state, Some(walker));
    state.turn += 2;
    let behind = spawn(&mut state, "Ten-tonne Slug", 1, 5);
    move_to(&mut state, walker, 6);
    assert_eq!(damage(&state, behind), 0, "the trail is gone with the turn");
}
