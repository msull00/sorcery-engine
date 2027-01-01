use sorcery_engine::engine::CostChoice;
use sorcery_engine::engine::CastDeclaration;
use sorcery_engine::engine::PreventionKind;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckChoice, DeckSpec, PullApartSource, apply_action_with, create_game_in_format};
use sorcery_engine::grid::{CardinalDirection, Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

const STOP: Action = Action::ChooseEntity { entity_id: None };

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

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

fn cast_action(state: &GameState, target_sq: Option<u8>, target_unit: Option<u16>) -> Action {
    Action::CastMagic { hand_idx: 0, caster_id: avatar(state, 0), target_sq, target_unit }
}

fn cast_spell(state: &mut GameState, name: &str) {
    state.players[0].hand.insert(0, card(name));
    let action = cast_action(state, None, None);
    act(state, 0, action);
}

fn pick(id: u16) -> Action {
    Action::ChooseUnit { unit_id: id }
}

fn go(sq: u8) -> Action {
    Action::ChooseDestination { dest: surface(sq) }
}

fn push(id: u16, sq: u8) -> Action {
    Action::ChooseGenesisTarget { id: Some(id), at: Some(surface(sq)) }
}

fn in_cemetery(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card(name))
}

fn pending(state: &GameState) -> bool {
    state.has_pending_response()
}

fn carry(state: &mut GameState, carrier: u16, name: &str, owner: u8) -> u16 {
    let unit = unit(state, carrier);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: unit.controller,
        sq: unit.sq,
        region: unit.region,
        carried_by: Some(carrier),
        tapped: false,
        facing: 0,
    });
    id
}

fn sq_of(state: &GameState, id: u16) -> u8 {
    unit(state, id).sq
}

// --- Leap Attack ---

#[test]
fn leap_attack_steps_then_strikes_each_enemy_at_the_new_location() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let left_behind = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let friend = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let stealthy = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    unit_mut(&mut state, stealthy).stealth = true;
    // The ally is chosen during resolution. No target can be supplied at declaration.
    state.players[0].hand.insert(0, card("Leap Attack"));
    let legal = cast_action(&state, None, None);
    let offered = actions(&state, 0);
    assert!(offered.contains(&legal));
    for invalid in [cast_action(&state, Some(7), None), cast_action(&state, None, Some(ally))] {
        assert!(!offered.contains(&invalid));
        assert_eq!(apply(&mut state, 0, invalid), Err("spell has no targets"));
        assert_eq!(actions(&state, 0), offered);
    }
    act(&mut state, 0, legal);
    assert!(actions(&state, 0).contains(&pick(ally)));
    act(&mut state, 0, pick(ally));
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(8)) && offered.contains(&STOP), "the step is optional");
    act(&mut state, 0, go(8));
    assert_eq!(sq_of(&state, ally), 8);
    assert!(!alive(&state, first) && !alive(&state, second), "each enemy there is struck");
    assert!(!alive(&state, stealthy), "a strike finds a Stealthed enemy");
    assert!(alive(&state, left_behind) && alive(&state, friend));
    assert!(in_cemetery(&state, 0, "Leap Attack"));
}

#[test]
fn leap_attack_without_a_step_strikes_the_enemies_where_the_ally_stands() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let there = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    cast_spell(&mut state, "Leap Attack");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, STOP);
    assert_eq!(sq_of(&state, ally), 7);
    assert!(!alive(&state, here) && alive(&state, there));
}

#[test]
fn leap_attack_strikes_with_an_immobile_ally_that_cannot_step() {
    let mut state = realm();
    let ally = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    cast_spell(&mut state, "Leap Attack");
    act(&mut state, 0, pick(ally));
    assert!(!alive(&state, enemy), "no step is offered, so the ally strikes at once");
    assert!(!pending(&state));
}

#[test]
fn leap_attack_gives_a_lance_bonus_to_every_simultaneous_strike() {
    let mut state = realm();
    let ally = put(&mut state, "Sir Gaheris", 0, 7, Region::Surface);
    let first = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    let second = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    cast_spell(&mut state, "Leap Attack");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, STOP);
    assert_eq!(unit(&state, first).damage, 4, "attack 3 plus the Lance");
    assert_eq!(unit(&state, second).damage, 4, "the Lance counts for each strike of the same moment");
    assert!(state.artifacts.iter().all(|artifact| artifact.carried_by != Some(ally)), "the Lance breaks afterwards");
}

// --- Whirling Blades and Tactical Move ---

#[test]
fn whirling_blades_strikes_each_enemy_along_the_whole_path_including_the_start() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let start = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let middle = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let end = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let aside = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    cast_spell(&mut state, "Whirling Blades");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, go(8));
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(13)) && offered.contains(&STOP), "a second step is optional");
    assert!(alive(&state, start) && alive(&state, middle), "nothing is struck until the movement ends");
    act(&mut state, 0, go(13));
    assert!(!pending(&state), "two steps is the limit");
    assert_eq!(sq_of(&state, ally), 13);
    assert!(!alive(&state, start) && !alive(&state, middle) && !alive(&state, end));
    assert!(alive(&state, aside));
    assert!(in_cemetery(&state, 0, "Whirling Blades"));
}

// FAQ, Megamoeba and Whirling Blades. Only the starts and ends of the
// pseudopods strike, even when some other portion shares an enemy's location.
#[test]
fn whirling_blades_uses_the_two_chosen_pseudopods_but_skips_a_stationary_part() {
    let mut state = realm();
    let ally = put(&mut state, "Megamoeba", 0, 5, Region::Surface);
    for sq in [7, 13] {
        sorcery_engine::effects::move_unit_to(&mut state, ally, sq, Region::Surface);
    }
    let aside = put(&mut state, "Foot Soldier", 1, 5, Region::Surface);
    let struck = [7, 6, 13, 14].map(|sq| put(&mut state, "Foot Soldier", 1, sq, Region::Surface));
    cast_spell(&mut state, "Whirling Blades");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, go(6));
    act(&mut state, 0, Action::ChooseStepOrigin { unit_id: ally, from: surface(7), dest: surface(6) });
    assert!(struck.iter().all(|&id| alive(&state, id)));
    act(&mut state, 0, go(14));
    assert!(!pending(&state));
    assert!(alive(&state, aside));
    assert!(struck.iter().all(|&id| !alive(&state, id)));
    assert!(in_cemetery(&state, 0, "Whirling Blades"));
}

#[test]
fn whirling_blades_with_no_steps_strikes_nothing() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    cast_spell(&mut state, "Whirling Blades");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, STOP);
    assert!(alive(&state, here), "a path of no steps strikes no one");
    assert!(in_cemetery(&state, 0, "Whirling Blades"));
}

#[test]
fn whirling_blades_strikes_an_enemy_once_however_often_the_path_crosses_it() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    cast_spell(&mut state, "Whirling Blades");
    act(&mut state, 0, pick(ally));
    act(&mut state, 0, go(8));
    act(&mut state, 0, go(7));
    assert_eq!(unit(&state, enemy).damage, 3, "struck once, though the path begins and ends there");
}

#[test]
fn tactical_move_moves_each_ally_in_turn_until_none_is_left() {
    let mut state = realm();
    let first = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let me = avatar(&state, 0);
    cast_spell(&mut state, "Tactical Move");
    let offered = actions(&state, 0);
    for id in [first, second, me] {
        assert!(offered.contains(&pick(id)));
    }
    act(&mut state, 0, pick(first));
    act(&mut state, 0, go(8));
    act(&mut state, 0, go(13));
    assert_eq!(sq_of(&state, first), 13, "an ally takes up to two steps");
    let offered = actions(&state, 0);
    assert!(!offered.contains(&pick(first)), "each ally moves once");
    assert!(offered.contains(&pick(second)) && offered.contains(&pick(me)));
    act(&mut state, 0, pick(second));
    act(&mut state, 0, go(11));
    act(&mut state, 0, STOP);
    assert_eq!(sq_of(&state, second), 11);
    assert!(pending(&state), "the Avatar has not moved yet, and is the only ally left");
    act(&mut state, 0, STOP);
    assert!(!pending(&state));
    assert_eq!(sq_of(&state, me), 0, "an ally may take no step");
    assert!(in_cemetery(&state, 0, "Tactical Move"));
}

#[test]
fn tactical_move_skips_allies_that_cannot_step() {
    let mut state = realm();
    let stuck = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    let mover = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    cast_spell(&mut state, "Tactical Move");
    let offered = actions(&state, 0);
    assert!(!offered.contains(&pick(stuck)) && offered.contains(&pick(mover)));
}

// --- Shatter Strike ---

#[test]
fn shatter_strike_destroys_a_carried_artifact_then_strikes() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let far = put(&mut state, "Pudge Butcher", 1, 10, Region::Surface);
    let orb = carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    cast_spell(&mut state, "Shatter Strike");
    assert!(!pending(&state), "one ally with one adjacent enemy needs no choice");
    assert!(state.artifacts.iter().all(|artifact| artifact.id != orb), "the artifact is destroyed");
    assert!(in_cemetery(&state, 1, "Orb of Ba'al Berith"));
    assert_eq!(unit(&state, enemy).damage, 3);
    assert_eq!(unit(&state, far).damage, 0);
    assert!(in_cemetery(&state, 0, "Shatter Strike"));
}

#[test]
fn shatter_strike_lets_the_caster_pick_which_artifact_breaks() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let orb = carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    let other = carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    cast_spell(&mut state, "Shatter Strike");
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(orb)) && offered.contains(&pick(other)));
    act(&mut state, 0, pick(other));
    assert!(state.artifacts.iter().any(|artifact| artifact.id == orb));
    assert!(state.artifacts.iter().all(|artifact| artifact.id != other));
    assert_eq!(unit(&state, enemy).damage, 3);
}

#[test]
fn shatter_strike_still_strikes_an_enemy_carrying_nothing() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    cast_spell(&mut state, "Shatter Strike");
    assert_eq!(unit(&state, enemy).damage, 3);
}

#[test]
fn shatter_strike_is_negated_by_a_ward_on_the_target() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let orb = carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    unit_mut(&mut state, enemy).ward = true;
    cast_spell(&mut state, "Shatter Strike");
    assert!(!unit(&state, enemy).ward, "targeting breaks the ward");
    assert_eq!(unit(&state, enemy).damage, 0);
    assert!(state.artifacts.iter().any(|artifact| artifact.id == orb));
    assert!(in_cemetery(&state, 0, "Shatter Strike"));
}

// --- Harpyon Urge ---

#[test]
fn harpyon_urge_flies_to_a_weaker_minion_by_a_shortest_route_and_strikes() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let weak = put(&mut state, "Foot Soldier", 1, 14, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let equal = put(&mut state, "Bosk Troll", 1, 10, Region::Surface);
    cast_spell(&mut state, "Harpyon Urge");
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(weak)) && offered.contains(&pick(other)));
    assert!(!offered.contains(&pick(equal)), "an equal minion is not weaker");
    act(&mut state, 0, pick(weak));
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(8)) && offered.contains(&go(13)), "either shortest route may be flown");
    assert!(!offered.contains(&go(12)));
    act(&mut state, 0, go(13));
    assert_eq!(sq_of(&state, ally), 14);
    assert!(!alive(&state, weak), "the strike lands on arrival");
    assert!(alive(&state, other) && unit(&state, equal).damage == 0);
    assert_eq!(unit(&state, ally).temp_keywords.0 & sorcery_engine::cards::Keywords::AIRBORNE, 0, "Airborne ends");
    assert!(in_cemetery(&state, 0, "Harpyon Urge"));
}

// --- Joust! ---

#[test]
fn joust_swaps_the_ally_and_an_adjacent_enemy_then_they_fight_from_the_new_locations() {
    let mut state = realm();
    let ally = put(&mut state, "Blunderbore", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Sir Galahad", 1, 8, Region::Surface);
    let distant = put(&mut state, "Bosk Troll", 1, 10, Region::Surface);
    cast_spell(&mut state, "Joust!");
    assert!(!pending(&state));
    assert_eq!(sq_of(&state, ally), 8);
    assert_eq!(sq_of(&state, enemy), 7);
    assert_eq!(unit(&state, ally).damage, 3, "the fight is a real exchange of blows");
    assert_eq!(unit(&state, enemy).damage, 5);
    assert_eq!(unit(&state, distant).damage, 0);
    assert!(in_cemetery(&state, 0, "Joust!"));
}

#[test]
fn joust_does_not_fight_when_the_enemy_cannot_take_its_step() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    cast_spell(&mut state, "Joust!");
    assert_eq!(sq_of(&state, ally), 8, "the ally still takes its step");
    assert_eq!(sq_of(&state, enemy), 8, "an Immobile enemy stays put");
    assert_eq!(unit(&state, ally).damage, 0);
    assert_eq!(unit(&state, enemy).damage, 0);
}

#[test]
fn joust_is_negated_by_a_ward_on_the_enemy() {
    let mut state = realm();
    let ally = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    unit_mut(&mut state, enemy).ward = true;
    cast_spell(&mut state, "Joust!");
    assert_eq!((sq_of(&state, ally), sq_of(&state, enemy)), (7, 8));
    assert!(!unit(&state, enemy).ward);
}

// --- Lure ---

#[test]
fn lure_draws_an_enemy_minion_at_a_nearby_site_a_step_closer_by_the_casters_choice() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 17, Region::Surface);
    unit_mut(&mut state, enemy).ward = true;
    cast_spell(&mut state, "Lure");
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(8)) && offered.contains(&go(12)), "both steps are equally close");
    assert!(!offered.contains(&go(14)) && !offered.contains(&go(18)));
    act(&mut state, 0, go(12));
    assert_eq!(sq_of(&state, enemy), 12);
    assert_eq!(sq_of(&state, far), 17, "an enemy that is not nearby is not drawn");
    assert!(unit(&state, enemy).ward, "Lure does not target, so a Ward is untouched");
    assert!(in_cemetery(&state, 0, "Lure"));
}

#[test]
fn lure_cannot_draw_an_immobile_enemy_or_one_that_is_not_at_a_site() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    put(&mut state, "Pudge Butcher", 1, 13, Region::Surface);
    state.sites[8] = None;
    put(&mut state, "Foot Soldier", 1, 8, Region::Void);
    cast_spell(&mut state, "Lure");
    assert!(!pending(&state), "no enemy can be tempted");
    assert!(in_cemetery(&state, 0, "Lure"));
}

#[test]
fn lure_reaches_enemies_above_and_below_a_nearby_site() {
    // FAQ 7deaa843-bdf1-4026-be43-f04865043469: the enemy only has to occupy a nearby site. It never steps into a region
    // that it can't move into.
    let below = |sq| Loc { sq, region: Region::Underground };
    for (ally, enemy, steps) in [
        (("Bosk Troll", surface(7)), ("Cave Trolls", below(8)), vec![surface(8), below(7)]),
        (("Cave Trolls", below(7)), ("Bosk Troll", surface(8)), vec![surface(7)]),
        (("Cave Trolls", below(7)), ("Bosk Troll", surface(7)), vec![]),
    ] {
        let mut state = realm();
        for sq in [2, 6, 7, 8, 12] {
            state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        put(&mut state, ally.0, 0, ally.1.sq, ally.1.region);
        let id = put(&mut state, enemy.0, 1, enemy.1.sq, enemy.1.region);
        cast_spell(&mut state, "Lure");
        let offered: Vec<Loc> = actions(&state, 0).into_iter().filter_map(|action| match action {
            Action::ChooseDestination { dest } => Some(dest),
            _ => None,
        }).collect();
        if let [only] = steps[..] {
            assert_eq!((unit(&state, id).sq, unit(&state, id).region), (only.sq, only.region));
        } else {
            assert_eq!(offered, steps, "{ally:?} {enemy:?}");
        }
    }
}

// --- Scatter ---

#[test]
fn scatter_pushes_each_unit_and_artifact_at_the_location_one_at_a_time() {
    let mut state = realm();
    let mine = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let theirs = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    let orb = state.alloc_id();
    state.artifacts.push(Artifact {
        id: orb,
        card: card("Orb of Ba'al Berith"),
        owner: 0,
        controller: 0,
        sq: 7,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    state.players[0].hand.insert(0, card("Scatter"));
    let cast = cast_action(&state, Some(7), None);
    assert!(actions(&state, 0).contains(&cast));
    assert!(!actions(&state, 0).contains(&cast_action(&state, Some(9), None)), "nothing is at square 9");
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(offered.contains(&push(mine, 8)) && offered.contains(&push(theirs, 2)) && offered.contains(&push(orb, 12)));
    act(&mut state, 0, push(theirs, 2));
    assert_eq!(sq_of(&state, theirs), 2);
    assert_eq!(sq_of(&state, mine), 7, "the others wait their turn");
    let offered = actions(&state, 0);
    assert!(!offered.contains(&push(theirs, 6)), "each is pushed once");
    act(&mut state, 0, push(orb, 6));
    act(&mut state, 0, push(mine, 8));
    assert!(!pending(&state));
    assert_eq!(state.artifacts.iter().find(|artifact| artifact.id == orb).unwrap().sq, 6);
    assert_eq!(sq_of(&state, mine), 8);
    assert!(state.sites[7].is_some(), "the site is not pushed");
    assert!(in_cemetery(&state, 0, "Scatter"));
}

// --- Led Astray ---

#[test]
fn led_astray_steps_the_chosen_enemies_together_and_leaves_the_rest() {
    let mut state = realm();
    let a = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let b = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let c = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let mine = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.insert(0, card("Led Astray"));
    let cast = cast_action(&state, Some(7), None);
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(a)) && offered.contains(&pick(b)) && offered.contains(&pick(c)));
    assert!(!offered.contains(&pick(mine)), "only enemies can be chosen");
    act(&mut state, 0, pick(a));
    act(&mut state, 0, pick(b));
    act(&mut state, 0, STOP);
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(8)) && offered.contains(&go(2)) && !offered.contains(&go(9)));
    act(&mut state, 0, go(8));
    assert_eq!((sq_of(&state, a), sq_of(&state, b)), (8, 8));
    assert_eq!((sq_of(&state, c), sq_of(&state, mine)), (7, 7));
    assert!(in_cemetery(&state, 0, "Led Astray"));
}

#[test]
fn led_astray_cannot_move_an_immobile_enemy() {
    let mut state = realm();
    let stuck = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    let free = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.players[0].hand.insert(0, card("Led Astray"));
    let cast = cast_action(&state, Some(7), None);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(stuck));
    act(&mut state, 0, pick(free));
    let offered = actions(&state, 0);
    assert!(offered.contains(&go(8)), "the Immobile enemy is left out of the common step");
    act(&mut state, 0, go(8));
    assert_eq!((sq_of(&state, stuck), sq_of(&state, free)), (7, 8));
}

// --- Plague of Frogs ---

fn frogs(state: &GameState) -> Vec<Loc> {
    state.units.iter().filter(|u| u.card.def().name == "Frog").map(|u| Loc { sq: u.sq, region: u.region }).collect()
}

// Codex, Summon: with no place given, any location in any region. FAQ: one location for all seven.
#[test]
fn plague_of_frogs_summons_all_seven_to_one_chosen_location() {
    let mut start = realm();
    start.sites[13] = None;
    cast_spell(&mut start, "Plague of Frogs");
    assert!(frogs(&start).is_empty() && !in_cemetery(&start, 0, "Plague of Frogs"));
    // Square 19 is an enemy site. Frogs have Submerge and can live under the Stream at 3.
    for dest in [surface(0), surface(19), Loc { sq: 3, region: Region::Underwater }] {
        let mut state = start.clone();
        act(&mut state, 0, Action::ChooseDestination { dest });
        assert_eq!(frogs(&state), [dest; 7]);
        assert!(in_cemetery(&state, 0, "Plague of Frogs"));
        assert!(actions(&state, 0).contains(&Action::EndTurn), "nothing is left to choose");
    }

    let offered = actions(&start, 0);
    let count = |region| {
        offered.iter().filter(|a| matches!(a, Action::ChooseDestination { dest } if dest.region == region)).count()
    };
    let terrain = [Region::Surface, Region::Underground, Region::Underwater, Region::Void].map(count);
    assert_eq!(terrain, [19, 14, 5, 1], "every location in the realm, and nothing else");
    assert_eq!(offered.len(), 39, "the summon is not optional");
    for dest in [surface(13), Loc { sq: 4, region: Region::Underwater }, surface(20)] {
        assert!(apply(&mut start.clone(), 0, Action::ChooseDestination { dest }).is_err());
    }
}

#[test]
fn plague_of_frogs_enters_the_chosen_site() {
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 1, 6));
    cast_spell(&mut state, "Plague of Frogs");
    act(&mut state, 0, go(6));
    // All 7 trigger the site at once, so the site's player orders the triggers.
    while let Some(order) =
        actions(&state, 1).into_iter().find(|action| matches!(action, Action::OrderSummonSite { .. }))
    {
        act(&mut state, 1, order);
    }
    assert!(frogs(&state).is_empty());
    assert!(in_cemetery(&state, 0, "Plague of Frogs"));
    assert!(actions(&state, 0).contains(&Action::EndTurn), "nothing is left to choose");
}

#[test]
fn plague_of_frogs_can_choose_a_location_where_frogs_do_not_survive() {
    for (sq, region) in [(13, Region::Void), (4, Region::Underground)] {
        let mut state = realm();
        state.sites[13] = None;
        cast_spell(&mut state, "Plague of Frogs");
        act(&mut state, 0, Action::ChooseDestination { dest: Loc { sq, region } });
        assert!(frogs(&state).is_empty());
        assert!(in_cemetery(&state, 0, "Plague of Frogs"));
    }
}

#[test]
fn plague_of_frogs_omits_locations_that_forbid_summoning() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("No Man's Land"), 1, 7));
    cast_spell(&mut state, "Plague of Frogs");
    let offered = actions(&state, 0);
    assert!(!offered.contains(&go(7)));
    assert!(offered.contains(&go(6)));
}

// --- Flanking Maneuver ---

#[test]
fn flanking_maneuver_teleports_chosen_allies_a_knights_move_away_and_draws() {
    let mut state = realm();
    let a = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let b = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let hand_before = state.players[0].hand.len();
    cast_spell(&mut state, "Flanking Maneuver");
    let offered = actions(&state, 0);
    assert!(offered.contains(&Action::ChooseDestination { dest: surface(7) }));
    act(&mut state, 0, Action::ChooseDestination { dest: surface(7) });
    let offered = actions(&state, 0);
    for sq in [18, 16, 14, 10, 4, 0] {
        assert!(offered.contains(&go(sq)), "square {sq} is a knight's move from 7");
    }
    assert!(!offered.contains(&go(8)) && !offered.contains(&go(13)));
    act(&mut state, 0, go(18));
    act(&mut state, 0, pick(a));
    act(&mut state, 0, pick(b));
    assert_eq!((sq_of(&state, a), sq_of(&state, b)), (18, 18));
    assert!(in_cemetery(&state, 0, "Flanking Maneuver"));
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 0 });
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), hand_before + 1, "the spell draws a card");
    assert!(in_cemetery(&state, 0, "Flanking Maneuver"));
}

#[test]
fn flanking_maneuver_may_teleport_only_some_of_the_allies_at_the_location() {
    let mut state = realm();
    let a = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let b = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    cast_spell(&mut state, "Flanking Maneuver");
    act(&mut state, 0, Action::ChooseDestination { dest: surface(7) });
    act(&mut state, 0, go(14));
    assert!(!actions(&state, 0).contains(&pick(enemy)), "only allies are teleported");
    act(&mut state, 0, pick(b));
    act(&mut state, 0, STOP);
    assert_eq!((sq_of(&state, a), sq_of(&state, b)), (7, 14));
    assert_eq!(sq_of(&state, enemy), 7);
}

// --- Backstab ---

fn backstab_cast(state: &GameState, mover: u16) -> Action {
    cast_action(state, None, Some(mover))
}

#[test]
fn backstab_moves_the_target_minion_next_to_the_tapped_minion_and_strikes_it() {
    let mut state = realm();
    let mover = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let victim = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let untapped = put(&mut state, "Pudge Butcher", 1, 6, Region::Surface);
    unit_mut(&mut state, victim).tapped = true;
    state.players[0].hand.insert(0, card("Backstab"));
    assert!(actions(&state, 0).contains(&backstab_cast(&state, mover)));
    let cast = backstab_cast(&state, mover);
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(victim)) && !offered.contains(&pick(untapped)), "the second target is tapped");
    act(&mut state, 0, pick(victim));
    assert_eq!(sq_of(&state, mover), 8, "the mover steps to the victim");
    assert_eq!(unit(&state, victim).damage, 3);
    assert_eq!(unit(&state, untapped).damage, 0);
    assert!(in_cemetery(&state, 0, "Backstab"));
}

#[test]
fn backstab_may_move_an_enemy_minion_to_strike_another_minion() {
    let mut state = realm();
    let mover = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let victim = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    unit_mut(&mut state, victim).tapped = true;
    state.players[0].hand.insert(0, card("Backstab"));
    let cast = backstab_cast(&state, mover);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(victim));
    assert_eq!(sq_of(&state, mover), 8);
    assert_eq!(unit(&state, victim).damage, 3);
}

#[test]
fn backstab_needs_a_tapped_minion_the_mover_can_reach() {
    let mut state = realm();
    let mover = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let far = put(&mut state, "Pudge Butcher", 1, 10, Region::Surface);
    unit_mut(&mut state, far).tapped = true;
    state.players[0].hand.insert(0, card("Backstab"));
    let nearby = put(&mut state, "Bosk Troll", 0, 11, Region::Surface);
    let offers = actions(&state, 0);
    assert!(offers.contains(&backstab_cast(&state, nearby)));
    assert!(!offers.contains(&backstab_cast(&state, mover)), "square 10 is not adjacent");
}

#[test]
fn backstab_strikes_without_moving_when_already_at_the_victims_location() {
    let mut state = realm();
    let mover = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let victim = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    unit_mut(&mut state, victim).tapped = true;
    state.players[0].hand.insert(0, card("Backstab"));
    let cast = backstab_cast(&state, mover);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(victim));
    assert_eq!(sq_of(&state, mover), 7);
    assert_eq!(unit(&state, victim).damage, 3);
}

// --- Ball Lightning ---

fn aim(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

fn hit(id: u16) -> Action {
    Action::ChooseProjectileHit { unit_id: id }
}

#[test]
fn ball_lightning_deals_four_two_then_one_changing_direction_after_each_impact() {
    let mut state = realm();
    let first = put(&mut state, "Pudge Butcher", 1, 2, Region::Surface);
    let second = put(&mut state, "Pudge Butcher", 1, 7, Region::Surface);
    let mine = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    cast_spell(&mut state, "Ball Lightning");
    act(&mut state, 0, aim(CardinalDirection::East));
    assert_eq!(unit(&state, first).damage, 4, "the first impact deals 4");
    assert!(pending(&state), "the ball changes direction");
    let choices = actions(&state, 0);
    assert_eq!(choices.len(), 3);
    assert!(!choices.contains(&aim(CardinalDirection::East)));
    assert!(apply(&mut state, 0, aim(CardinalDirection::East)).is_err());
    assert_eq!(actions(&state, 0), choices);
    act(&mut state, 0, aim(CardinalDirection::North));
    assert_eq!(unit(&state, second).damage, 2, "the next impact deals 2");
    assert_eq!(unit(&state, first).damage, 4);
    assert!(!actions(&state, 0).contains(&aim(CardinalDirection::North)));
    assert!(actions(&state, 0).contains(&aim(CardinalDirection::East)));
    act(&mut state, 0, aim(CardinalDirection::West));
    assert!(!alive(&state, mine), "once it has left the first location the ball can hit an ally");
    assert!(!pending(&state));
    assert!(in_cemetery(&state, 0, "Ball Lightning"));
}

#[test]
fn ball_lightning_does_not_rehit_the_unit_it_bounced_off_but_hits_others_there() {
    let mut state = realm();
    let first = put(&mut state, "Pudge Butcher", 1, 2, Region::Surface);
    let other = put(&mut state, "Pudge Butcher", 1, 2, Region::Surface);
    cast_spell(&mut state, "Ball Lightning");
    act(&mut state, 0, aim(CardinalDirection::East));
    assert!(actions(&state, 0).contains(&hit(first)) && actions(&state, 0).contains(&hit(other)));
    act(&mut state, 0, hit(first));
    assert_eq!(unit(&state, first).damage, 4);
    act(&mut state, 0, aim(CardinalDirection::West));
    assert_eq!(unit(&state, first).damage, 4, "the unit it just hit is not hit again at once");
    assert_eq!(unit(&state, other).damage, 2, "another unit at the same location is hit");
}

#[test]
fn ball_lightning_cannot_hit_the_caster_or_allies_at_the_first_location() {
    let mut state = realm();
    let ally = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 1, Region::Surface);
    cast_spell(&mut state, "Ball Lightning");
    act(&mut state, 0, aim(CardinalDirection::East));
    assert!(alive(&state, ally));
    assert_eq!(unit(&state, enemy).damage, 4);
    act(&mut state, 0, aim(CardinalDirection::West));
    let offered = actions(&state, 0);
    assert!(offered.contains(&hit(ally)) && offered.contains(&hit(avatar(&state, 0))), "back at the first location they are fair game");
    let me = avatar(&state, 0);
    let life = unit(&state, me).life;
    act(&mut state, 0, hit(me));
    assert_eq!(unit(&state, me).life, life - 2);
}

#[test]
fn ball_lightning_ends_when_a_leg_finds_nothing() {
    let mut state = realm();
    let enemy = put(&mut state, "Pudge Butcher", 1, 2, Region::Surface);
    cast_spell(&mut state, "Ball Lightning");
    act(&mut state, 0, aim(CardinalDirection::East));
    act(&mut state, 0, aim(CardinalDirection::South));
    assert!(!pending(&state), "nothing lies beyond the edge of the realm");
    assert_eq!(unit(&state, enemy).damage, 4);
    assert!(in_cemetery(&state, 0, "Ball Lightning"));
}

// --- Knighthood ---

fn pick_card(name: &str) -> Action {
    Action::ChooseCard { card: Some(card(name)) }
}

fn units_named(state: &GameState, name: &str, player: u8) -> Vec<Unit> {
    state.units.iter().filter(|u| u.card == card(name) && u.controller == player).copied().collect()
}

#[test]
fn knighthood_summons_a_knight_from_hand_to_the_ordinary_mortals_location_for_free() {
    let mut state = realm();
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.push(card("Sir Galahad"));
    state.players[0].hand.push(card("Bosk Troll"));
    let mana = state.available_mana(0);
    cast_spell(&mut state, "Knighthood");
    let paid = mana - state.available_mana(0);
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick_card("Sir Galahad")) && offered.contains(&STOP), "summoning is optional");
    assert!(!offered.contains(&pick_card("Bosk Troll")), "only a Knight, Sir or Dame is offered");
    act(&mut state, 0, pick_card("Sir Galahad"));
    let knights = units_named(&state, "Sir Galahad", 0);
    assert_eq!(knights.len(), 1);
    assert_eq!(knights[0].sq, unit(&state, mortal).sq, "the knight arrives at the Mortal's location");
    assert_eq!(mana - state.available_mana(0), paid, "the summon costs no mana beyond the spell");
    assert!(!state.players[0].hand.contains(&card("Sir Galahad")));
    assert!(state.players[0].hand.contains(&card("Bosk Troll")));
    assert!(in_cemetery(&state, 0, "Knighthood"));
}

#[test]
fn knighthood_needs_an_ordinary_mortal_you_control() {
    let mut state = realm();
    put(&mut state, "Sir Gaheris", 0, 7, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    state.players[0].hand.push(card("Sir Galahad"));
    cast_spell(&mut state, "Knighthood");
    assert!(!pending(&state), "a Unique Mortal and an enemy Ordinary Mortal do not qualify");
    assert!(state.players[0].hand.contains(&card("Sir Galahad")));
    assert!(in_cemetery(&state, 0, "Knighthood"));
}

#[test]
fn knighthood_lets_the_caster_decline_and_keep_the_card() {
    let mut state = realm();
    put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.push(card("Dame Britomart"));
    cast_spell(&mut state, "Knighthood");
    act(&mut state, 0, STOP);
    assert!(state.players[0].hand.contains(&card("Dame Britomart")));
    assert!(units_named(&state, "Dame Britomart", 0).is_empty());
    assert!(in_cemetery(&state, 0, "Knighthood"));
}

#[test]
fn knighthood_picks_among_ordinary_mortals_and_summons_to_the_chosen_one() {
    let mut state = realm();
    let near = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    state.players[0].hand.push(card("Sir Galahad"));
    cast_spell(&mut state, "Knighthood");
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(near)) && offered.contains(&pick(far)));
    act(&mut state, 0, pick(far));
    act(&mut state, 0, pick_card("Sir Galahad"));
    assert_eq!(units_named(&state, "Sir Galahad", 0)[0].sq, 12);
}

// --- Grasping Ground ---

fn ground_artifact(state: &mut GameState, name: &str, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: 1,
        controller: 1,
        sq,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    id
}

fn artifact_region(state: &GameState, id: u16) -> Region {
    state.artifacts.iter().find(|a| a.id == id).unwrap().region
}

#[test]
fn grasping_ground_drags_a_minion_or_artifact_above_a_burrowed_ally_down() {
    let mut state = realm();
    let digger = put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    let victim = put(&mut state, "Cave Trolls", 1, 6, Region::Surface);
    let bystander = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let relic = ground_artifact(&mut state, "Treasure", 6);
    cast_spell(&mut state, "Grasping Ground");
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick(victim)) && offered.contains(&pick(relic)) && offered.contains(&STOP));
    assert!(!offered.contains(&pick(bystander)), "only things above the ally can be dragged");
    act(&mut state, 0, pick(victim));
    assert_eq!(unit(&state, victim).region, Region::Underground);
    assert_eq!(unit(&state, bystander).region, Region::Surface);
    assert_eq!(unit(&state, digger).region, Region::Underground);
    assert_eq!(artifact_region(&state, relic), Region::Surface, "the ally dragged only one target");
    assert!(!pending(&state));
    assert!(in_cemetery(&state, 0, "Grasping Ground"));
}

#[test]
fn grasping_ground_drags_an_artifact_down() {
    let mut state = realm();
    put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    let relic = ground_artifact(&mut state, "Treasure", 6);
    cast_spell(&mut state, "Grasping Ground");
    act(&mut state, 0, pick(relic));
    assert_eq!(artifact_region(&state, relic), Region::Underground);
}

#[test]
fn grasping_ground_lets_each_burrowed_ally_drag_or_decline_in_turn() {
    let mut state = realm();
    put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    put(&mut state, "Cave Trolls", 0, 12, Region::Underground);
    let first = put(&mut state, "Cave Trolls", 1, 6, Region::Surface);
    let second = put(&mut state, "Cave Trolls", 1, 12, Region::Surface);
    cast_spell(&mut state, "Grasping Ground");
    act(&mut state, 0, pick(first));
    assert_eq!(unit(&state, first).region, Region::Surface, "declare all targets before resolving any drag");
    assert!(actions(&state, 0).contains(&pick(second)), "the next ally chooses in turn");
    act(&mut state, 0, STOP);
    assert_eq!(unit(&state, first).region, Region::Underground);
    assert_eq!(unit(&state, second).region, Region::Surface);
    assert!(!pending(&state));
}

#[test]
fn grasping_ground_asks_the_allies_in_the_order_in_which_they_entered() {
    for swapped in [false, true] {
        let mut state = realm();
        let first = put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
        let second = put(&mut state, "Cave Trolls", 0, 12, Region::Underground);
        let victim = put(&mut state, "Cave Trolls", 1, 6, Region::Surface);
        put(&mut state, "Cave Trolls", 1, 12, Region::Surface);
        let (a, b) = (state.unit_index(first).unwrap(), state.unit_index(second).unwrap());
        if swapped { state.units.swap(a, b); }
        cast_spell(&mut state, "Grasping Ground");
        assert!(actions(&state, 0).contains(&pick(victim)));
    }
}

#[test]
fn grasping_ground_needs_a_burrowed_ally_and_a_target_the_caster_can_pick() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 6, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    cast_spell(&mut state, "Grasping Ground");
    assert!(!pending(&state), "an ally on the surface cannot drag anything");
    assert!(in_cemetery(&state, 0, "Grasping Ground"));

    let mut state = realm();
    put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    let hidden = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    unit_mut(&mut state, hidden).stealth = true;
    cast_spell(&mut state, "Grasping Ground");
    assert!(!pending(&state), "the caster cannot target a Stealthed minion");
    assert_eq!(unit(&state, hidden).region, Region::Surface);
}

#[test]
fn grasping_ground_is_negated_by_a_ward_on_the_dragged_enemy() {
    let mut state = realm();
    put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    let warded = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    unit_mut(&mut state, warded).ward = true;
    cast_spell(&mut state, "Grasping Ground");
    act(&mut state, 0, pick(warded));
    assert_eq!(unit(&state, warded).region, Region::Surface);
    assert!(!unit(&state, warded).ward, "the Ward is used up");
}


#[test]
fn grasping_ground_kills_a_dragged_minion_that_cannot_survive_underground() {
    let mut state = realm();
    put(&mut state, "Cave Trolls", 0, 6, Region::Underground);
    let victim = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    cast_spell(&mut state, "Grasping Ground");
    act(&mut state, 0, pick(victim));
    assert!(!alive(&state, victim), "a minion without Burrowing cannot live underground");
}

// --- Corpse Explosion ---

fn dead(owner: u8, index: usize) -> Action {
    Action::ChooseCemeteryCard { card: Some(sorcery_engine::engine::CemeteryCard { owner, index }) }
}

fn area_of(anchor: u8) -> [u8; 4] {
    let east = CardinalDirection::East.adjacent(anchor, false).unwrap();
    let north = CardinalDirection::North.adjacent(anchor, false).unwrap();
    [anchor, east, north, CardinalDirection::North.adjacent(east, false).unwrap()]
}

fn damage_at(state: &GameState, id: u16) -> i16 {
    unit(state, id).damage
}

fn bury(state: &mut GameState, player: usize, name: &str) {
    state.players[player].cemetery.push(card(name));
}

fn in_banished(state: &GameState, player: usize, name: &str) -> bool {
    state.players[player].banished.contains(&card(name))
}

#[test]
fn corpse_explosion_deals_the_chosen_corpses_to_each_site_and_banishes_them() {
    let mut state = realm();
    let mut squares = area_of(6);
    squares.sort_unstable();
    let victims: Vec<u16> = squares.iter().map(|&sq| put(&mut state, "Sir Galahad", 1, sq, Region::Surface)).collect();
    let outside = put(&mut state, "Sir Galahad", 1, 0, Region::Surface);
    bury(&mut state, 0, "Pudge Butcher");
    bury(&mut state, 1, "Foot Soldier");
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, Action::ChooseDestination { dest: surface(6) });
    // FAQ 0952f32e-df25-4a75-8c17-a9f9bc93909e: "You choose which minions you deal to each site." Two go without.
    assert_eq!(actions(&state, 0), [&squares[..]].concat().into_iter().rev().map(go).collect::<Vec<_>>());
    act(&mut state, 0, go(squares[2]));
    assert_eq!(actions(&state, 0), [dead(0, 0), dead(1, 0)]);
    act(&mut state, 0, dead(0, 0));
    act(&mut state, 0, go(squares[0]));
    let damage: Vec<i16> = victims.iter().map(|&id| damage_at(&state, id)).collect();
    assert_eq!(damage, [1, 0, 5, 0], "each corpse hurts only the site it was dealt to");
    assert_eq!(damage_at(&state, outside), 0);
    assert!(in_banished(&state, 0, "Pudge Butcher") && in_banished(&state, 1, "Foot Soldier"));
    assert!(!state.players[0].cemetery.contains(&card("Pudge Butcher")));
    assert!(!state.players[1].cemetery.contains(&card("Foot Soldier")));
    assert!(in_cemetery(&state, 0, "Corpse Explosion"));
}

#[test]
fn one_site_reserves_only_the_selected_physical_corpse() {
    let mut state = realm();
    for sq in &area_of(6)[1..] {
        state.sites[usize::from(*sq)] = None;
    }
    // Two owners and two copies in one pile, separated by a non-minion.
    for name in ["Foot Soldier", "Blink", "Foot Soldier"] {
        bury(&mut state, 1, name);
    }
    bury(&mut state, 0, "Foot Soldier");
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, go(6));
    let options = [dead(0, 0), dead(1, 0), dead(1, 2)];
    assert_eq!(actions(&state, 0), options);
    for invalid in [dead(1, 1), dead(0, 2), dead(2, 0), pick_card("Foot Soldier"), STOP] {
        assert!(apply(&mut state, 0, invalid).is_err());
        assert_eq!(actions(&state, 0), options);
        assert!(state.players.iter().all(|p| p.banished.is_empty()));
    }
    act(&mut state, 0, dead(1, 2));
    assert!(in_cemetery(&state, 0, "Foot Soldier"));
    assert!(!in_banished(&state, 0, "Foot Soldier"));
    assert_eq!(state.players[1].cemetery.as_slice(), ["Foot Soldier", "Blink"].map(card));
    assert_eq!(state.players[1].banished.as_slice(), [card("Foot Soldier")]);
    assert!(!pending(&state));
}

#[test]
fn corpse_explosion_uses_only_unprotected_cemeteries() {
    let mut state = realm();
    for (sq, name) in [(16, "Wormelow Tump"), (17, "Valley"), (18, "Valley")] {
        state.sites[sq] = Some(Site::played(card(name), 1, sq as u8));
    }
    bury(&mut state, 1, "Bosk Troll");
    bury(&mut state, 0, "Foot Soldier");
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, go(6));
    act(&mut state, 0, go(7));
    assert!(in_banished(&state, 0, "Foot Soldier"));
    assert!(in_cemetery(&state, 1, "Bosk Troll"));
    assert!(!pending(&state));
}

#[test]
fn corpse_explosion_hurts_every_unit_at_the_site_including_allies_and_the_caster() {
    let mut state = realm();
    let me = avatar(&state, 0);
    let life = unit(&state, me).life;
    let ally = put(&mut state, "Sir Galahad", 0, 0, Region::Surface);
    let enemy = put(&mut state, "Sir Galahad", 1, 0, Region::Surface);
    bury(&mut state, 0, "Foot Soldier");
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, go(0));
    act(&mut state, 0, go(0));
    assert_eq!(damage_at(&state, ally), 1);
    assert_eq!(damage_at(&state, enemy), 1);
    assert_eq!(unit(&state, me).life, life - 1, "the caster standing there is hit too");
}

#[test]
fn corpse_explosion_only_deals_to_squares_that_hold_a_site() {
    let mut state = realm();
    let area = area_of(6);
    state.sites[usize::from(area[3])] = None;
    for name in ["Foot Soldier", "Foot Soldier", "Pudge Butcher", "Sir Galahad"] {
        bury(&mut state, 0, name);
    }
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, Action::ChooseDestination { dest: surface(6) });
    for _ in 0..3 {
        if let Some(&next) = actions(&state, 0).iter().find(|a| matches!(a, Action::ChooseCemeteryCard { .. })) {
            act(&mut state, 0, next);
        }
    }
    let left = state.players[0].cemetery.iter().filter(|c| c.def().card_type == sorcery_engine::cards::CardType::Minion).count();
    assert_eq!(left, 1, "three sites take three corpses and the fourth corpse stays put");
    assert_eq!(state.players[0].banished.len(), 3);
}

#[test]
fn corpse_explosion_with_no_dead_minion_does_nothing() {
    let mut state = realm();
    let enemy = put(&mut state, "Sir Galahad", 1, 0, Region::Surface);
    cast_spell(&mut state, "Corpse Explosion");
    act(&mut state, 0, Action::ChooseDestination { dest: surface(0) });
    assert_eq!(damage_at(&state, enemy), 0);
    assert!(!pending(&state));
    assert!(in_cemetery(&state, 0, "Corpse Explosion"));
}

// --- Site Genesis ---

/// The realm with a pocket of empty squares (6, 7, 11, 12) beside the player's sites.
fn sparse_realm() -> GameState {
    let mut state = realm();
    for sq in [6, 7, 11, 12] {
        state.sites[sq] = None;
    }
    state
}

fn play_site(state: &mut GameState, name: &str, sq: u8) {
    state.players[0].hand.insert(0, card(name));
    act(state, 0, Action::AvatarPlaySite { hand_idx: 0, sq });
}

fn artifact_at(state: &GameState, name: &str, sq: u8) -> Option<Artifact> {
    state.artifacts.iter().find(|a| a.card == card(name) && a.sq == sq).copied()
}

// --- Dozmary Pool ---

#[test]
fn dozmary_pool_submerges_an_artifact_from_hand_here_with_three_water() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    state.players[0].hand.push(card("Bosk Troll"));
    play_site(&mut state, "Dozmary Pool", 6);
    let mana = state.available_mana(0);
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick_card("Scarecrow")) && offered.contains(&STOP), "the Genesis is optional");
    assert!(!offered.contains(&pick_card("Bosk Troll")), "only artifacts are offered");
    act(&mut state, 0, pick_card("Scarecrow"));
    let sunk = artifact_at(&state, "Scarecrow", 6).expect("the artifact entered");
    assert_eq!(sunk.region, Region::Underwater, "it is submerged at the pool");
    assert!(!state.players[0].hand.contains(&card("Scarecrow")));
    assert_eq!(state.available_mana(0), mana, "it is put there without paying its cost");
}

/// Codex, Automaton: "Automatons are artifacts that are minions."
#[test]
fn dozmary_pool_takes_an_automaton_as_a_minion() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Driftwood Marrows"));
    play_site(&mut state, "Dozmary Pool", 6);
    act(&mut state, 0, pick_card("Driftwood Marrows"));
    assert!(state.artifacts.is_empty());
    // It can't submerge by itself, so it dies there like any other minion.
    assert!(state.players[0].cemetery.contains(&card("Driftwood Marrows")), "{:?} {:?}", state.units, state.players[0].banished);
}

#[test]
fn dozmary_pool_needs_three_water_threshold() {
    let mut state = sparse_realm();
    for sq in (3..20).step_by(4) {
        if let Some(site) = state.sites[sq].as_mut() {
            *site = Site::played(card("Valley"), site.controller, sq as u8);
        }
    }
    state.players[0].hand.push(card("Scarecrow"));
    play_site(&mut state, "Dozmary Pool", 6);
    assert!(!pending(&state), "one water source is not enough");
    assert!(artifact_at(&state, "Scarecrow", 6).is_none());
    assert!(state.players[0].hand.contains(&card("Scarecrow")));
}

#[test]
fn dozmary_pool_may_decline_and_keep_the_artifact() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    play_site(&mut state, "Dozmary Pool", 6);
    act(&mut state, 0, STOP);
    assert!(state.players[0].hand.contains(&card("Scarecrow")));
    assert!(artifact_at(&state, "Scarecrow", 6).is_none());
    assert!(!pending(&state));
}

// --- Trade Encampment ---

#[test]
fn trade_encampment_swaps_a_hand_artifact_for_one_of_equal_rarity_from_the_collection() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    state.players[0].hand.push(card("Battering Ram"));
    state.players[0].collection = vec![card("Just a Rock"), card("Flaming Sword")];
    play_site(&mut state, "Trade Encampment", 6);
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick_card("Scarecrow")) && offered.contains(&pick_card("Battering Ram")) && offered.contains(&STOP));
    act(&mut state, 0, pick_card("Scarecrow"));
    assert!(!pending(&state), "one equal-rarity artifact in the collection is taken at once");
    let hand = &state.players[0].hand;
    assert!(hand.contains(&card("Just a Rock")) && hand.contains(&card("Battering Ram")) && !hand.contains(&card("Scarecrow")));
    let collection = &state.players[0].collection;
    assert!(collection.contains(&card("Scarecrow")) && collection.contains(&card("Flaming Sword")) && !collection.contains(&card("Just a Rock")));
}

#[test]
fn trade_encampment_preserves_the_marks_on_both_physical_cards() {
    let mut state = sparse_realm();
    let held = "Treasure Map [X=B2]";
    let offered = "Treasure Map [X=E4]";
    state.players[0].hand.push(card(held));
    state.players[0].collection.push(card(offered));
    play_site(&mut state, "Trade Encampment", 6);
    act(&mut state, 0, pick_card(held));
    let seat = &state.players[0];
    assert_eq!(seat.collection.len(), 1);
    assert_eq!(seat.hand.len(), 1);
    assert_eq!(seat.collection[0].marked_square(), Some(6));
    assert_eq!(seat.hand[0].marked_square(), Some(19));
}

#[test]
fn trade_encampment_only_trades_for_the_same_rarity() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Battering Ram"));
    state.players[0].collection = vec![card("Just a Rock"), card("Scarecrow")];
    play_site(&mut state, "Trade Encampment", 6);
    assert!(!pending(&state), "no Exceptional artifact waits in the collection");
    assert!(state.players[0].hand.contains(&card("Battering Ram")));
}

#[test]
fn trade_encampment_lets_the_caster_pick_among_equal_rarity_artifacts_or_decline() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    state.players[0].collection = vec![card("Just a Rock"), card("Wiccan Tools")];
    play_site(&mut state, "Trade Encampment", 6);
    act(&mut state, 0, pick_card("Scarecrow"));
    let offered = actions(&state, 0);
    assert!(offered.contains(&pick_card("Just a Rock")) && offered.contains(&pick_card("Wiccan Tools")));
    act(&mut state, 0, pick_card("Wiccan Tools"));
    assert!(state.players[0].hand.contains(&card("Wiccan Tools")));

    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    state.players[0].collection = vec![card("Just a Rock")];
    play_site(&mut state, "Trade Encampment", 6);
    act(&mut state, 0, STOP);
    assert!(state.players[0].hand.contains(&card("Scarecrow")) && state.players[0].collection == vec![card("Just a Rock")]);
}

// --- Imperial Road ---

#[test]
fn imperial_road_lets_the_opponent_then_you_play_a_site_adjacent_to_it() {
    let mut state = sparse_realm();
    state.players[1].hand.push(card("Valley"));
    state.players[0].hand.push(card("Spire"));
    play_site(&mut state, "Imperial Road", 6);
    assert!(pending(&state));
    assert!(actions(&state, 0).is_empty() || !actions(&state, 0).contains(&Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) }), "the opponent chooses first");
    let theirs = Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) };
    let offered = actions(&state, 1);
    assert!(offered.contains(&theirs) && offered.contains(&Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(11)) }));
    assert!(!offered.iter().any(|a| matches!(a, Action::ChooseGenesisTarget { at: Some(loc), .. } if loc.sq == 12)), "only squares adjacent to the Road");
    act(&mut state, 1, theirs);
    let site = state.sites[7].expect("the opponent's site was played");
    assert_eq!(site.controller, 1, "the opponent plays it for themselves, away from their own sites");
    assert!(!state.players[1].hand.contains(&card("Valley")));
    let mine = Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(11)) };
    assert!(actions(&state, 0).contains(&mine), "then you may play one");
    act(&mut state, 0, mine);
    assert_eq!(state.sites[11].expect("my site").controller, 0);
    assert!(!pending(&state));
}

// "You may pull apart a partial row or column" only adds a way to play Rift Valley. It can still go
// onto a void like any other site.
#[test]
fn imperial_road_lets_a_player_place_rift_valley_on_a_void() {
    let mut state = sparse_realm();
    state.players[1].hand.push(card("Rift Valley"));
    play_site(&mut state, "Imperial Road", 6);
    act(&mut state, 1, Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) });
    assert!(state.sites[7].is_some_and(|site| site.card == card("Rift Valley") && site.controller == 1));
}

#[test]
fn imperial_road_offers_rift_valley_when_surrounded() {
    let mut state = realm();
    state.sites[6] = None;
    state.sites[9] = None;
    state.players[0].hand.push(card("Rift Valley"));
    play_site(&mut state, "Imperial Road", 6);
    let split = |sq| Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq,
        direction: CardinalDirection::East,
    };
    let offered = actions(&state, 0);
    assert!(offered.contains(&split(7)), "{offered:?}");
    assert!(offered.contains(&STOP));
    assert!(!offered.contains(&split(8)));
    act(&mut state, 0, split(7));
    assert_eq!(state.sites[7].unwrap().card, card("Rift Valley"));
    assert_eq!(state.sites[8].unwrap().card, card("Stream"));
    assert_eq!(state.sites[9].unwrap().card, card("Valley"));
    assert!(state.players[0].hand.is_empty());
    assert!(!pending(&state));
}

#[test]
fn imperial_road_follows_the_opponents_shift_before_offering_the_next_site() {
    let mut state = realm();
    for sq in [6, 9, 12] {
        state.sites[sq] = None;
    }
    state.players[1].hand.push(card("Rift Valley"));
    state.players[0].hand.push(card("Spire"));
    play_site(&mut state, "Imperial Road", 6);
    let split = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq: 6,
        direction: CardinalDirection::East,
    };
    assert!(actions(&state, 1).contains(&split));
    act(&mut state, 1, split);
    assert_eq!(state.sites[6].unwrap().controller, 1);
    assert_eq!(state.sites[7].unwrap().card, card("Imperial Road"));
    assert!(!unit(&state, state.players[1].avatar_unit_id).tapped);
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(12)) });
    assert_eq!(state.sites[12].unwrap().card, card("Spire"));
    assert!(!pending(&state));
}

#[test]
fn imperial_road_excludes_a_split_that_moves_it_out_of_range() {
    let mut state = realm();
    for sq in [5, 6, 9] {
        state.sites[sq] = None;
    }
    state.players[0].hand.push(card("Rift Valley"));
    play_site(&mut state, "Imperial Road", 6);
    let offered = actions(&state, 0);
    // Sliding 7 and 6 west would leave the Road at 5, two squares from the gap.
    assert!(!offered.contains(&Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq: 7,
        direction: CardinalDirection::West,
    }));
    assert!(offered.contains(&Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(5)) }));
    assert!(offered.iter().any(|a| matches!(a, Action::PullApart { .. })));
    act(&mut state, 0, STOP);
    assert_eq!(state.players[0].hand, vec![card("Rift Valley")]);
    assert_eq!(state.sites[6].unwrap().card, card("Imperial Road"));
    assert!(!pending(&state));
}

#[test]
fn imperial_road_each_player_may_decline() {
    let mut state = sparse_realm();
    state.players[1].hand.push(card("Valley"));
    state.players[0].hand.push(card("Spire"));
    play_site(&mut state, "Imperial Road", 6);
    act(&mut state, 1, STOP);
    act(&mut state, 0, STOP);
    assert!(state.sites[7].is_none() && state.sites[11].is_none());
    assert!(state.players[1].hand.contains(&card("Valley")) && state.players[0].hand.contains(&card("Spire")));
    assert!(!pending(&state));
}

#[test]
fn imperial_road_skips_a_player_with_no_site_to_play() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Spire"));
    play_site(&mut state, "Imperial Road", 6);
    assert!(actions(&state, 0).contains(&Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) }), "the opponent has nothing to play, so you are asked");
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) });
    assert!(state.sites[7].is_some());
    assert!(!pending(&state));
}

#[test]
fn imperial_road_resolves_a_nested_imperial_road_before_the_outer_one_goes_on() {
    let mut state = sparse_realm();
    state.players[1].hand.push(card("Imperial Road"));
    state.players[0].hand.push(card("Spire"));
    state.players[0].hand.push(card("Stream"));
    play_site(&mut state, "Imperial Road", 6);
    act(&mut state, 1, Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(7)) });
    assert!(state.sites[7].is_some_and(|site| site.card == card("Imperial Road") && site.controller == 1));
    let nested = Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(12)) };
    assert!(actions(&state, 0).contains(&nested), "the nested Road asks its own opponent first");
    assert!(!actions(&state, 0).contains(&Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(11)) }), "square 11 is next to the outer Road only");
    act(&mut state, 0, nested);
    assert!(state.sites[12].is_some());
    let outer = Action::ChooseGenesisTarget { id: Some(0), at: Some(surface(11)) };
    assert!(actions(&state, 0).contains(&outer), "the outer Road then asks its controller");
    act(&mut state, 0, outer);
    assert!(state.sites[11].is_some());
    assert!(!pending(&state));
}

#[test]
fn bower_converts_the_ordinary_mortal_before_knighthood_selects() {
    let mut state = realm();
    state.sites[9] = Some(Site::played(card("Bower of Bliss"), 0, 9));
    put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.push(card("Sir Galahad"));
    cast_spell(&mut state, "Knighthood");
    assert!(!pending(&state));
    assert!(state.players[0].hand.contains(&card("Sir Galahad")));
    assert!(in_cemetery(&state, 0, "Knighthood"));
}

#[test]
fn scatter_pushes_an_aura_once_by_any_occupied_portion_and_preserves_its_shape() {
    let mut state = realm();
    state.players[0].hand.push(card("Acid Rain"));
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 6 });
    let aura = state.auras[0].id;
    state.players[0].hand.insert(0, card("Scatter"));
    let cast = cast_action(&state, Some(12), None);
    assert!(actions(&state, 0).contains(&cast));
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(offered.contains(&push(aura, 7)));
    assert!(apply(&mut state, 1, push(aura, 7)).is_err());
    assert!(apply(&mut state, 0, push(aura, 8)).is_err());
    assert_eq!(actions(&state, 0), offered);
    act(&mut state, 0, push(aura, 7));
    assert_eq!(state.auras[0].sq_mask, (1 << 7) | (1 << 8) | (1 << 12) | (1 << 13));
    assert!(!pending(&state));
    assert!(in_cemetery(&state, 0, "Scatter"));
}

#[test]
fn scatter_cannot_push_an_oversized_voidwalker_if_a_single_portion_would_change_regions() {
    let mut state = realm();
    let giant = put(&mut state, "Mountain Giant", 1, 6, Region::Surface);
    unit_mut(&mut state, giant).temp_keywords.0 |= sorcery_engine::cards::Keywords::VOIDWALK;
    state.sites[13] = None;
    state.players[0].hand.insert(0, card("Scatter"));
    let cast = cast_action(&state, Some(12), None);
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(!offered.contains(&push(giant, 7)));
    assert!(apply(&mut state, 0, push(giant, 7)).is_err());
    assert_eq!(actions(&state, 0), offered);
    act(&mut state, 0, push(giant, 5));
    assert_eq!(sq_of(&state, giant), 5);
}

#[test]
fn scatter_matches_frozen_selection_in_all_six_orders() {
    use sorcery_engine::grid::Border;

    let rows = include_str!("../verification/fixtures/frozen-selection.txt");
    let orders = ["012", "021", "102", "120", "201", "210"];
    assert_eq!(rows.lines().count(), orders.len());
    for (line, order) in rows.lines().zip(orders) {
        let mut fields = line.split_whitespace();
        assert_eq!(fields.next(), Some(order));
        let mut state = realm();
        state.players[0].hand.push(card("Wall of Ice"));
        let border = Border { square: 7, direction: CardinalDirection::East };
        act(&mut state, 0, Action::CastBorderAura { hand_idx: 0, border });
        let army = put(&mut state, "Army of the Dead", 0, 7, Region::Surface);
        let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
        let frozen = [army, soldier, state.auras[0].id];
        state.players[0].hand.push(card("Scatter"));
        let cast = cast_action(&state, Some(7), None);
        act(&mut state, 0, cast);

        for digit in order.bytes() {
            // Compare complete offer multisets, independent of menu order.
            let mut pairs = Vec::new();
            for action in actions(&state, 0) {
                let Action::ChooseGenesisTarget { id: Some(id), at: Some(at) } = action else {
                    panic!("unexpected Scatter choice {action:?}");
                };
                assert_eq!(at.region, Region::Surface);
                let index = frozen.iter().position(|&item| item == id).expect("newcomer offered");
                pairs.push((index, at.sq));
            }
            pairs.sort_unstable();
            let offered = pairs.iter().map(|(i, sq)| format!("{i}:{sq}")).collect::<Vec<_>>().join(",");
            assert_eq!(offered, fields.next().unwrap(), "push order {order}");
            let i = usize::from(digit - b'0');
            act(&mut state, 0, push(frozen[i], [6, 2, 12][i]));
        }
        assert!(fields.next().is_none() && !pending(&state));
        assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 7));
    }
}

#[test]
fn scatter_recomputes_the_remaining_steps_after_the_border_moves() {
    use sorcery_engine::grid::Border;
    let mut state = realm();
    let wall = |square| Border { square, direction: CardinalDirection::East };
    state.players[0].hand.push(card("Wall of Ice"));
    act(&mut state, 0, Action::CastBorderAura { hand_idx: 0, border: wall(7) });
    let aura = state.auras[0].id;
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.push(card("Scatter"));
    let cast = cast_action(&state, Some(7), None);
    act(&mut state, 0, cast);
    let offered = actions(&state, 0);
    assert!(offered.contains(&push(aura, 12)));
    assert!(!offered.contains(&push(soldier, 8)));
    act(&mut state, 0, push(aura, 12));
    assert_eq!(state.auras[0].border, Some(wall(12)));
    assert!(actions(&state, 0).contains(&push(soldier, 8)));
    act(&mut state, 0, push(soldier, 8));
    assert_eq!(sq_of(&state, soldier), 8);
    assert!(!pending(&state));
}

#[test]
fn scatter_excludes_a_skeleton_created_by_an_earlier_push_until_the_next_cast() {
    let mut state = realm();
    let army = put(&mut state, "Army of the Dead", 0, 7, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.extend([card("Scatter"); 2]);
    let cast = cast_action(&state, Some(7), None);
    assert!(actions(&state, 0).contains(&cast));
    act(&mut state, 0, cast);
    assert!(actions(&state, 0).contains(&push(army, 8)));
    act(&mut state, 0, push(army, 8));

    let skeleton = state.units.iter()
        .find(|u| u.card == card("Skeleton") && u.sq == 7 && u.region == Region::Surface)
        .expect("the Army leaves a Skeleton at the target location")
        .id;
    let offered = actions(&state, 0);
    assert!(offered.contains(&push(soldier, 6)));
    assert!(!offered.contains(&push(skeleton, 6)));
    assert!(apply(&mut state, 0, push(skeleton, 6)).is_err());
    assert_eq!(actions(&state, 0), offered);
    act(&mut state, 0, push(soldier, 6));
    assert!(!pending(&state));
    assert_eq!(sq_of(&state, skeleton), 7);

    // The newcomer is a legal participant when the next cast takes its own snapshot.
    assert!(actions(&state, 0).contains(&cast));
    act(&mut state, 0, cast);
    assert!(actions(&state, 0).contains(&push(skeleton, 6)));
    act(&mut state, 0, push(skeleton, 6));
    assert_eq!(sq_of(&state, skeleton), 6);
    assert!(!pending(&state));
}

#[test]
fn scatter_resumes_after_a_vaults_draw_without_repeating_the_previous_push() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Vaults of Zul"), 0, 1));
    let soldier = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    let caster = avatar(&state, 0);
    state.players[0].hand.push(card("Scatter"));
    let cast = cast_action(&state, Some(0), None);
    act(&mut state, 0, cast);
    act(&mut state, 0, push(caster, 1));
    let split = Action::DeclareDrawSplit { sites: 0 };
    let during_draw = actions(&state, 0);
    assert!(during_draw.contains(&split));
    assert!(!during_draw.contains(&push(soldier, 5)));
    assert!(apply(&mut state, 0, push(soldier, 5)).is_err());
    assert_eq!(actions(&state, 0), during_draw);
    assert!(!in_cemetery(&state, 0, "Scatter"));
    act(&mut state, 0, split);
    let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
    for _ in 0..3 {
        act(&mut state, 0, draw);
    }
    let resumed = actions(&state, 0);
    assert!(resumed.contains(&push(soldier, 5)), "{resumed:?}");
    assert!(!resumed.contains(&push(caster, 2)));
    act(&mut state, 0, push(soldier, 5));
    assert_eq!(sq_of(&state, caster), 1);
    assert_eq!(sq_of(&state, soldier), 5);
    assert!(!pending(&state));
    assert!(in_cemetery(&state, 0, "Scatter"));
}

#[cfg(feature = "serde")]
#[test]
fn bounded_walk_preserves_order_declines_and_rejected_replies() {
    use sorcery_engine::ecs::{observation::observe, snapshot::capture};
    let views = |s: &GameState| [0, 1].map(|p| observe(s, p.try_into().unwrap(), &registry()));
    for player in [0u8, 1] {
        let mut s = realm();
        s.active_player = player;
        for site in s.sites.iter_mut().flatten() { site.controller = player; }
        let first = put(&mut s, "Foot Soldier", player, 7, Region::Surface);
        let second = put(&mut s, "Foot Soldier", player, 12, Region::Surface);
        let me = avatar(&s, player);
        s.players[usize::from(player)].hand.push(card("Tactical Move"));
        act(&mut s, player, Action::CastMagic {
            hand_idx: 0, caster_id: me, target_sq: None, target_unit: None,
        });
        assert_eq!(actions(&s, player), [pick(me), pick(first), pick(second)]);
        act(&mut s, player, pick(first));
        assert_eq!(actions(&s, player), [go(2), go(6), go(8), go(12), STOP]);
        for (seat, reply) in [(1 - player, go(8)), (player, go(19))] {
            let before = (capture(&s), views(&s));
            assert!(apply(&mut s, seat, reply).is_err());
            assert_eq!(before, (capture(&s), views(&s)));
        }
        act(&mut s, player, STOP);
        assert_eq!(actions(&s, player), [pick(me), pick(second)]);
        let before = (capture(&s), views(&s));
        assert!(apply(&mut s, player, pick(first)).is_err());
        assert_eq!(before, (capture(&s), views(&s)));
        for reply in [pick(second), go(11), STOP, STOP] { act(&mut s, player, reply); }
        assert!(!pending(&s));
        assert_eq!(sq_of(&s, first), 7);
        assert_eq!(sq_of(&s, second), 11);
    }
}

#[test]
fn path_strikes_wait_for_vaults_and_resume_once() {
    let mut s = realm();
    let mover = avatar(&s, 0);
    let victim = put(&mut s, "Pudge Butcher", 1, 0, Region::Surface);
    s.sites[1] = Some(Site::played(card("Vaults of Zul"), 0, 1));
    cast_spell(&mut s, "Whirling Blades");
    act(&mut s, 0, go(1));
    assert_eq!(unit(&s, victim).damage, 0);
    act(&mut s, 0, Action::DeclareDrawSplit { sites: 0 });
    for _ in 0..3 { act(&mut s, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }); }
    assert_eq!(sq_of(&s, mover), 1);
    assert_eq!(unit(&s, victim).damage, 0);
    act(&mut s, 0, STOP);
    assert_eq!(unit(&s, victim).damage, s.unit_attack(&unit(&s, mover)));
    assert!(!pending(&s));
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Whirling Blades")]);
}

#[cfg(feature = "serde")]
#[test]
fn duplicate_corpses_wait_for_prevention_then_banish_once_per_owner() {
    use sorcery_engine::ecs::{observation::observe, snapshot::capture};
    use sorcery_engine::engine::DamagePrevention;
    let mut s = realm();
    let victim = put(&mut s, "Tufted Turtles", 1, 6, Region::Surface);
    unit_mut(&mut s, victim).ward = true;
    for player in [0, 1] {
        bury(&mut s, player, "Foot Soldier");
    }
    cast_spell(&mut s, "Corpse Explosion");
    act(&mut s, 0, go(6));
    act(&mut s, 0, go(6));
    assert_eq!(actions(&s, 0), [dead(0, 0), dead(1, 0)]);
    act(&mut s, 0, dead(1, 0));
    act(&mut s, 0, go(7));
    let prevent = |effect| Action::ChooseDamagePrevention { unit_id: victim, effect };
    let ward = prevent(DamagePrevention::Ward);
    assert_eq!(actions(&s, 1), [prevent(DamagePrevention::Spend(PreventionKind::Printed)), ward]);
    let count = |s: &GameState| s.players.each_ref().map(|p| {
        p.banished.iter().filter(|&&id| id == card("Foot Soldier")).count()
    });
    assert_eq!(count(&s), [0, 0]);
    let snapshot = |s: &GameState| (capture(s), [0, 1].map(|p| observe(s, p.try_into().unwrap(), &registry())));
    let before = snapshot(&s);
    assert!(apply(&mut s, 0, ward).is_err());
    assert_eq!(before, snapshot(&s));
    act(&mut s, 1, ward);
    assert!(!unit(&s, victim).ward);
    assert_eq!(damage_at(&s, victim), 0);
    assert_eq!(count(&s), [1, 1]);
    assert!(in_cemetery(&s, 0, "Corpse Explosion"));
    let after = snapshot(&s);
    assert!(apply(&mut s, 1, ward).is_err());
    assert_eq!(after, snapshot(&s));
}

#[test]
fn stationary_oversized_leap_strikes_only_the_selected_portion() {
    let mut state = realm();
    let giant = put(&mut state, "Mountain Giant", 0, 6, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let last = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    cast_spell(&mut state, "Leap Attack");
    act(&mut state, 0, pick(giant));
    act(&mut state, 0, STOP);
    let portions = actions(&state, 0);
    assert_eq!(portions, [go(6), go(7), go(11), go(12)]);
    assert!(apply(&mut state, 0, go(13)).is_err());
    assert_eq!(actions(&state, 0), portions);
    act(&mut state, 0, go(12));
    assert!(alive(&state, first) && !alive(&state, last));
    assert_eq!(sq_of(&state, giant), 6);
}

#[test]
fn leap_strike_waits_for_the_receivers_prevention() {
    use sorcery_engine::engine::DamagePrevention;
    let mut s = realm();
    let ally = put(&mut s, "Bosk Troll", 0, 7, Region::Surface);
    let victim = put(&mut s, "Tufted Turtles", 1, 7, Region::Surface);
    unit_mut(&mut s, victim).ward = true;
    cast_spell(&mut s, "Leap Attack");
    act(&mut s, 0, pick(ally));
    act(&mut s, 0, STOP);
    let choices = [DamagePrevention::Spend(PreventionKind::Printed), DamagePrevention::Ward]
        .map(|effect| Action::ChooseDamagePrevention { unit_id: victim, effect });
    assert_eq!(actions(&s, 1), choices);
    #[cfg(feature = "serde")]
    for branch in prevention_branches(&s, victim) {
        assert!(in_cemetery(&branch, 0, "Leap Attack"));
    }
    assert!(!in_cemetery(&s, 0, "Leap Attack"));
    assert!(apply(&mut s, 0, choices[1]).is_err());
    act(&mut s, 1, choices[1]);
    assert!(!unit(&s, victim).ward);
    assert_eq!(damage_at(&s, victim), 0);
    assert!(in_cemetery(&s, 0, "Leap Attack"));
}

#[test]
fn stationary_leap_holds_the_spell_through_a_rack_choice() {
    let mut s = realm();
    let ally = put(&mut s, "Bosk Troll", 0, 7, Region::Surface);
    let victim = avatar(&s, 1);
    unit_mut(&mut s, victim).sq = 7;
    carry(&mut s, ally, "The Rack", 0);
    cast_spell(&mut s, "Leap Attack");
    act(&mut s, 0, pick(ally));
    act(&mut s, 0, STOP);
    let stretch = Action::ChooseEntityAt { entity_id: victim, at: surface(12) };
    assert!(actions(&s, 0).contains(&stretch));
    assert!(!in_cemetery(&s, 0, "Leap Attack"));
    act(&mut s, 0, stretch);
    assert!(in_cemetery(&s, 0, "Leap Attack"));
    assert!(!pending(&s));
}

#[cfg(feature = "serde")]
include!("support/prevention_branches.rs");

#[cfg(feature = "serde")]
#[test]
fn grouped_strikes_wait_for_prevention_and_keep_the_spell() {
    for (spell, step) in [("Leap Attack", false), ("Whirling Blades", true)] {
        let mut s = realm();
        let ally = put(&mut s, "Bosk Troll", 0, 7, Region::Surface);
        let victim = put(&mut s, "Tufted Turtles", 1, 7, Region::Surface);
        unit_mut(&mut s, victim).ward = true;
        let other = put(&mut s, "Foot Soldier", 1, 7, Region::Surface);
        cast_spell(&mut s, spell);
        act(&mut s, 0, pick(ally));
        if step {
            act(&mut s, 0, go(8));
        }
        act(&mut s, 0, STOP);
        assert_eq!(unit(&s, other).damage, 0);
        assert!(!in_cemetery(&s, 0, spell));
        for branch in prevention_branches(&s, victim) {
            assert!(branch.unit_index(other).is_none());
            assert!(in_cemetery(&branch, 0, spell));
            assert!(!pending(&branch));
        }
    }
}

#[test]
fn grouped_leap_spends_one_critical_for_all_targets() {
    let mut s = realm();
    let ally = put(&mut s, "Foot Soldier", 0, 7, Region::Surface);
    let targets = [(); 2].map(|_| put(&mut s, "Pudge Butcher", 1, 7, Region::Surface));
    cast_spell(&mut s, "Critical Strike");
    for damage in [2, 3] {
        cast_spell(&mut s, "Leap Attack");
        act(&mut s, 0, pick(ally));
        act(&mut s, 0, STOP);
        assert_eq!(targets.map(|id| unit(&s, id).damage), [damage; 2]);
    }
}
#[test]
fn grouped_leap_keeps_rack_on_the_second_target() {
    let mut s = realm();
    let victim = avatar(&s, 1);
    unit_mut(&mut s, victim).sq = 7;
    put(&mut s, "Foot Soldier", 1, 7, Region::Surface);
    s.units.reverse();
    let ally = put(&mut s, "Bosk Troll", 0, 7, Region::Surface);
    carry(&mut s, ally, "The Rack", 0);
    cast_spell(&mut s, "Leap Attack");
    act(&mut s, 0, pick(ally));
    act(&mut s, 0, STOP);
    let stretch = Action::ChooseEntityAt { entity_id: victim, at: surface(12) };
    assert!(actions(&s, 0).contains(&stretch));
    assert!(!in_cemetery(&s, 0, "Leap Attack"));
    act(&mut s, 0, stretch);
    assert!(in_cemetery(&s, 0, "Leap Attack"));
    assert!(!pending(&s));
}

#[cfg(feature = "serde")]
#[test]
fn two_prevention_prompts_keep_the_same_lance_and_spell_until_both_are_done() {
    use sorcery_engine::engine::DamagePrevention;
    let mut s = realm();
    let ally = put(&mut s, "Sir Gaheris", 0, 7, Region::Surface);
    let [first, second] = [(); 2].map(|_| {
        let t = put(&mut s, "Tufted Turtles", 1, 7, Region::Surface);
        unit_mut(&mut s, t).ward = true;
        t
    });
    let other = put(&mut s, "Pudge Butcher", 1, 7, Region::Surface);
    cast_spell(&mut s, "Leap Attack");
    act(&mut s, 0, pick(ally));
    act(&mut s, 0, STOP);
    for effect in [DamagePrevention::Ward, DamagePrevention::Spend(PreventionKind::Printed)] {
        let mut branch = s.clone();
        act(&mut branch, 1, Action::ChooseDamagePrevention { unit_id: first, effect });
        assert_eq!(unit(&branch, other).damage, 0);
        assert!(branch.artifacts.iter().any(|a| a.carried_by == Some(ally)));
        assert!(!in_cemetery(&branch, 0, "Leap Attack"));
        for done in prevention_branches(&branch, second) {
            assert_eq!(unit(&done, first).ward, effect == DamagePrevention::Spend(PreventionKind::Printed));
            assert_eq!(unit(&done, other).damage, 4);
            assert!(!done.artifacts.iter().any(|a| a.carried_by == Some(ally)));
            assert_eq!(done.players[0].cemetery.iter().filter(|&&c| c == card("Leap Attack")).count(), 1);
        }
    }
}

#[test]
fn detached_equipment_cannot_be_destroyed_by_a_stale_choice() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let orb = carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    carry(&mut state, enemy, "Orb of Ba'al Berith", 1);
    cast_spell(&mut state, "Shatter Strike");
    assert!(actions(&state, 0).contains(&pick(orb)));
    state.artifacts.iter_mut().find(|a| a.id == orb).unwrap().carried_by = None;
    act(&mut state, 0, pick(orb));
    assert!(state.artifacts.iter().any(|a| a.id == orb));
    assert_eq!(unit(&state, enemy).damage, 0);
    assert!(in_cemetery(&state, 0, "Shatter Strike"));
    assert!(!pending(&state));
}

#[test]
fn replaced_site_cannot_take_the_offered_artifact_from_hand() {
    let mut state = sparse_realm();
    state.players[0].hand.push(card("Scarecrow"));
    play_site(&mut state, "Dozmary Pool", 6);
    assert!(actions(&state, 0).contains(&pick_card("Scarecrow")));
    state.sites[6] = Some(Site::played(card("Valley"), 1, 6));
    act(&mut state, 0, pick_card("Scarecrow"));
    assert!(state.players[0].hand.contains(&card("Scarecrow")));
    assert!(artifact_at(&state, "Scarecrow", 6).is_none());
    assert!(!pending(&state));
}

#[test]
fn moved_target_does_not_spend_ward_after_leaving_the_selection_domain() {
    let mut state = realm();
    put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Brown Bears", 1, 8, Region::Surface);
    put(&mut state, "Pudge Butcher", 1, 6, Region::Surface);
    unit_mut(&mut state, enemy).ward = true;
    cast_spell(&mut state, "Shatter Strike");
    assert!(actions(&state, 0).contains(&pick(enemy)));
    unit_mut(&mut state, enemy).sq = 19;
    act(&mut state, 0, pick(enemy));
    assert!(unit(&state, enemy).ward);
    assert!(in_cemetery(&state, 0, "Shatter Strike"));
    assert!(!pending(&state));
}

fn copy_target(id: u16) -> Action {
    Action::ChooseCast {
        declaration: CastDeclaration::New {
            origin: None, target: sorcery_engine::engine::CastTarget::Magic { target_sq: None, target_unit: Some(id) },
        },
    }
}

#[test]
fn copied_pair_binds_both_participants_without_consuming_the_parent() {
    let mut state = realm();
    let a = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let b = put(&mut state, "Pudge Butcher", 1, 8, Region::Surface);
    let c = put(&mut state, "Bosk Troll", 1, 12, Region::Surface);
    let d = put(&mut state, "Pudge Butcher", 0, 13, Region::Surface);
    for victim in [b, d] {
        unit_mut(&mut state, victim).tapped = true;
    }
    ground_artifact(&mut state, "Orb of Ba'al Berith", 1);
    state.players[0].hand.insert(0, card("Backstab"));
    let cast = backstab_cast(&state, a);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(b));
    let mut invalid = state.clone();
    unit_mut(&mut invalid, b).tapped = false;
    act(&mut invalid, 0, Action::ChooseCast { declaration: CastDeclaration::KeepTargets });
    assert_eq!(damage_at(&invalid, b), 0);
    assert!(!pending(&invalid));
    let mut inherited = state.clone();
    act(&mut inherited, 0, Action::ChooseCast { declaration: CastDeclaration::KeepTargets });
    assert!(!alive(&inherited, b));
    assert!(actions(&state, 0).contains(&copy_target(c)));
    assert!(apply(&mut state, 1, copy_target(c)).is_err());
    act(&mut state, 0, copy_target(c));
    let choices = actions(&state, 0);
    assert!(choices.contains(&copy_target(d)));
    assert!(apply(&mut state, 0, copy_target(a)).is_err());
    assert_eq!(actions(&state, 0), choices);
    act(&mut state, 0, copy_target(d));
    assert_eq!((sq_of(&state, a), sq_of(&state, c)), (8, 13));
    assert_eq!((damage_at(&state, b), damage_at(&state, d)), (3, 3));
    assert_eq!(state.players[0].cemetery.iter().filter(|&&id| id == card("Backstab")).count(), 1);
    assert!(!pending(&state));
}

#[test]
fn copied_chain_retains_paid_length_without_spending_again() {
    let mut state = realm();
    let [a,b,c,d] = [1,2,5,6].map(|sq| put(&mut state, "Pudge Butcher", 1, sq, Region::Surface));
    ground_artifact(&mut state, "Orb of Ba'al Berith", 0);
    state.players[0].hand.insert(0, card("Chain Lightning"));
    let cast = cast_action(&state, Some(1), Some(a));
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(b));
    let done = Action::ChooseCost { choice: CostChoice::Finish };
    act(&mut state, 0, done);
    let paid = state.available_mana(0);
    let pick_c = Action::ChooseCast {
        declaration: CastDeclaration::New {
            origin: None, target: sorcery_engine::engine::CastTarget::Magic { target_sq: Some(5), target_unit: Some(c) },
        },
    };
    act(&mut state, 0, pick_c);
    act(&mut state, 0, copy_target(d));
    assert_eq!(state.available_mana(0), paid);
    assert_eq!([a,b,c,d].map(|id|damage_at(&state,id)), [2;4]);
    assert!(!pending(&state));
}

#[test]
fn genesis_tracks_the_site_across_movement_but_rejects_an_identical_replacement() {
    for replaced in [false, true] {
        let mut state = sparse_realm();
        state.players[0].hand.push(card("Scarecrow"));
        play_site(&mut state, "Dozmary Pool", 6);
        assert!(actions(&state, 0).contains(&pick_card("Scarecrow")));
        let mut site = state.sites[6].take().unwrap();
        assert_ne!(site.entered_at, 0);
        state.sites[11] = Some(Site::played(card("Dozmary Pool"), 0, 11));
        site.controller = 1;
        if replaced {
            site.entered_at += 1;
        } else {
            site.sq = 7;
        }
        state.sites[usize::from(site.sq)] = Some(site);
        act(&mut state, 0, pick_card("Scarecrow"));
        assert_eq!(state.players[0].hand.contains(&card("Scarecrow")), replaced);
        assert_eq!(artifact_at(&state, "Scarecrow", 7).is_some(), !replaced);
        assert!(!pending(&state));
    }
}
