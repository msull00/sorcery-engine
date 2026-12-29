use sorcery_engine::engine::PreventionKind;
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::card_by_name;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckSpec, WardBearer, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Elementalist").unwrap(),
        spellbook: vec![card_by_name("Zap!").unwrap(); 10],
        atlas: vec![card_by_name("Valley").unwrap(); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name(spell).unwrap());
    state.gain_mana(0, 15);
    let pond = card_by_name("Pond").unwrap();
    let obs = card_by_name("Observatory").unwrap();
    let vol = card_by_name("Active Volcano").unwrap();
    let valley = card_by_name("Valley").unwrap();
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let card = match square {
            0..=3 => pond,
            4..=6 => obs,
            7..=9 => vol,
            _ => valley,
        };
        *slot = Some(Site::played(card, 0, square as u8));
    }
    place_avatar(&mut state, 0, 0);
    place_avatar(&mut state, 1, 19);
    state
}

fn place_avatar(state: &mut GameState, player: u8, sq: u8) {
    let id = state.players[usize::from(player)].avatar_unit_id;
    place(state, id, sq);
}

fn place(state: &mut GameState, id: u16, sq: u8) {
    let index = state.unit_index(id).unwrap();
    state.units[index].sq = sq;
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
}

fn legal(state: &GameState, player: u8, action: Action) -> bool {
    expand_actions_without_hooks(state, player).contains(&action)
}

fn cast_by(state: &mut GameState, caster_id: u16, target_sq: Option<u8>, target_unit: Option<u16>) {
    let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq, target_unit };
    assert!(legal(state, 0, action), "expected {action:?} to be legal");
    apply(state, 0, action).unwrap();
}

fn cast(state: &mut GameState, target_sq: Option<u8>, target_unit: Option<u16>) {
    let caster = state.players[0].avatar_unit_id;
    cast_by(state, caster, target_sq, target_unit);
}

fn choose(state: &mut GameState, action: Action) {
    assert!(legal(state, 0, action), "expected {action:?} to be offered");
    apply(state, 0, action).unwrap();
}

fn direction(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

fn spawn(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    summon_token_at(state, name, owner, sq, Region::Surface).unwrap()
}

fn damage(state: &GameState, id: u16) -> i16 {
    state.units[state.unit_index(id).unwrap()].damage
}

fn life(state: &GameState, player: u8) -> i16 {
    state.avatar_of(player).unwrap().life
}

fn end_turn(state: &mut GameState, player: u8) {
    if state.phase == sorcery_engine::state::Phase::Start {
        apply(state, player, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    }
    apply(state, player, Action::EndTurn).unwrap();
}

fn card_named(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card_by_name(name).unwrap())
}

#[test]
fn flame_wave_flows_from_the_chosen_edge_and_only_hits_units_atop_sites() {
    let mut state = realm("Flame Wave");
    place_avatar(&mut state, 1, 5);
    let columns = [6, 7, 8, 9].map(|sq| spawn(&mut state, "Ten-tonne Slug", 1, sq));
    let buried = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    cast(&mut state, None, None);
    let offered: Vec<_> = expand_actions_without_hooks(&state, 0);
    assert!(offered.contains(&direction(CardinalDirection::East)));
    assert!(offered.contains(&direction(CardinalDirection::West)));
    assert!(!offered.contains(&direction(CardinalDirection::North)), "Flame Wave cannot be rotated");
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(life(&state, 1), 13);
    assert_eq!(life(&state, 0), 13, "the caster's own column takes 7");
    assert_eq!(damage(&state, columns[0]), 5);
    assert_eq!(damage(&state, columns[1]), 3);
    assert_eq!(damage(&state, columns[2]), 1);
    assert_eq!(damage(&state, columns[3]), 0);
    assert_eq!(damage(&state, buried), 0);
    assert!(card_named(&state, 0, "Flame Wave"));
}

#[test]
fn flame_wave_reflected_starts_at_the_east_edge() {
    let mut state = realm("Flame Wave");
    let east = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    let second = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::West));
    assert!(state.unit_index(east).is_none());
    assert_eq!(damage(&state, second), 5);
    assert_eq!(life(&state, 1), 13);
    assert_eq!(life(&state, 0), 20);
}

#[test]
fn frost_breath_is_cast_by_an_allied_beast_and_disables_until_the_casters_next_turn() {
    let mut state = realm("Frost Breath");
    let bears = spawn(&mut state, "Brown Bears", 0, 7);
    let soldier = spawn(&mut state, "Foot Soldier", 0, 2);
    let front = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let flank = spawn(&mut state, "Ten-tonne Slug", 1, 11);
    let far = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    let outside = spawn(&mut state, "Ten-tonne Slug", 1, 16);
    place_avatar(&mut state, 1, 13);
    assert!(!legal(&state, 0, Action::CastMagic { hand_idx: 0, caster_id: soldier, target_sq: None, target_unit: None }));
    cast_by(&mut state, bears, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(life(&state, 1), 19);
    assert!(!state.avatar_of(1).unwrap().is_disabled(), "an Avatar can't be disabled");
    assert_eq!(damage(&state, front), 2);
    assert_eq!(damage(&state, flank), 1);
    assert_eq!(damage(&state, far), 1);
    assert_eq!(damage(&state, outside), 0);
    for id in [front, flank, far] {
        assert!(state.units[state.unit_index(id).unwrap()].is_disabled());
    }
    assert!(!state.units[state.unit_index(outside).unwrap()].is_disabled());
    end_turn(&mut state, 0);
    assert!(state.units[state.unit_index(front).unwrap()].is_disabled(), "still disabled on the opponent's turn");
    end_turn(&mut state, 1);
    assert!(!state.units[state.unit_index(front).unwrap()].is_disabled());
}

#[test]
fn lava_flow_starts_at_the_casters_site_and_spares_the_caster() {
    let mut state = realm("Lava Flow");
    let here = spawn(&mut state, "Ten-tonne Slug", 1, 0);
    let next = spawn(&mut state, "Ten-tonne Slug", 1, 5);
    let last = spawn(&mut state, "Ten-tonne Slug", 1, 10);
    let beyond = spawn(&mut state, "Ten-tonne Slug", 1, 15);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(life(&state, 0), 20);
    assert_eq!(damage(&state, here), 5);
    assert_eq!(damage(&state, next), 4);
    assert_eq!(damage(&state, last), 2);
    assert_eq!(damage(&state, beyond), 0);
}

#[test]
fn lava_flow_skips_void_locations() {
    let mut state = realm("Lava Flow");
    state.sites[5] = None;
    let walker = summon_token_at(&mut state, "Ten-tonne Slug", 1, 5, Region::Void);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    if let Some(id) = walker.filter(|&id| state.unit_index(id).is_some()) {
        assert_eq!(damage(&state, id), 0);
    }
    assert!(card_named(&state, 0, "Lava Flow"));
}

#[test]
fn cone_of_flame_widens_away_from_the_caster() {
    let mut state = realm("Cone of Flame");
    place_avatar(&mut state, 0, 2);
    let first = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let second = spawn(&mut state, "Ten-tonne Slug", 1, 11);
    let wide = spawn(&mut state, "Ten-tonne Slug", 1, 15);
    let beside = spawn(&mut state, "Ten-tonne Slug", 1, 6);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(damage(&state, first), 5);
    assert_eq!(damage(&state, second), 3);
    assert_eq!(damage(&state, wide), 1);
    assert_eq!(damage(&state, beside), 0);
    assert_eq!(life(&state, 1), 19);
    assert_eq!(life(&state, 0), 20);
}

#[test]
fn flame_strike_and_firebreathing_use_their_grids() {
    let mut state = realm("Flame Strike");
    let ahead = spawn(&mut state, "Ten-tonne Slug", 1, 1);
    let row = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let beyond = spawn(&mut state, "Ten-tonne Slug", 1, 3);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(damage(&state, ahead), 3);
    assert_eq!(damage(&state, row), 1);
    assert_eq!(damage(&state, beyond), 0);

    let mut state = realm("Firebreathing");
    let dragon = spawn(&mut state, "Brown Bears", 0, 7);
    let front = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let side = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    let far = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    cast_by(&mut state, dragon, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(damage(&state, front), 4);
    assert_eq!(damage(&state, side), 1);
    assert_eq!(damage(&state, far), 1);
}

#[test]
fn burning_hands_needs_two_different_directions_from_an_allied_mortal() {
    let mut state = realm("Burning Hands");
    let mortal = spawn(&mut state, "Foot Soldier", 0, 12);
    let north = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    let east = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    let east_far = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    let west = spawn(&mut state, "Ten-tonne Slug", 1, 11);
    cast_by(&mut state, mortal, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    let expected: Vec<_> = CardinalDirection::ALL.into_iter()
        .filter(|d| *d != CardinalDirection::North).map(direction).collect();
    assert_eq!(expand_actions_without_hooks(&state, 0), expected);
    #[cfg(feature = "ecs-replay")]
    {
        use sorcery_engine::ecs::{observation::observe, snapshot::capture};
        let views = |s: &GameState| [0, 1].map(|p| observe(s, p.try_into().unwrap(), &StaticScriptRegistry::build()));
        let before = (capture(&state), views(&state));
        assert!(apply(&mut state, 0, direction(CardinalDirection::North)).is_err());
        assert!(apply(&mut state, 1, direction(CardinalDirection::East)).is_err());
        assert_eq!(before, (capture(&state), views(&state)));
    }
    assert!(!legal(&state, 0, direction(CardinalDirection::North)));
    assert_eq!(damage(&state, north), 0, "no damage before both directions are chosen");
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(damage(&state, north), 2);
    assert_eq!(damage(&state, east), 2);
    assert_eq!(damage(&state, east_far), 1);
    assert_eq!(damage(&state, west), 0);
}

#[test]
fn major_explosion_targets_a_location_within_two_steps() {
    let mut state = realm("Major Explosion");
    place_avatar(&mut state, 0, 2);
    let centre = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let edge = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let corner = spawn(&mut state, "Ten-tonne Slug", 1, 18);
    assert!(!legal(&state, 0, Action::CastMagic { hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(17), target_unit: None }));
    cast(&mut state, Some(12), None);
    assert!(state.unit_index(centre).is_none());
    assert_eq!(damage(&state, edge), 5);
    assert_eq!(damage(&state, corner), 3);
    assert_eq!(life(&state, 0), 20);
}

#[test]
fn wreathed_in_righteousness_wards_the_target_then_burns_minions_around_it() {
    let mut state = realm("Wreathed in Righteousness");
    place_avatar(&mut state, 1, 7);
    let shielded = spawn(&mut state, "Brown Bears", 1, 12);
    let monster = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let around = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 11);
    cast(&mut state, Some(12), None);
    let index = state.unit_index(shielded).unwrap();
    assert!(state.units[index].ward);
    assert_eq!(state.units[index].damage, 0);
    assert!(!state.units[state.unit_index(monster).unwrap()].ward);
    assert_eq!(damage(&state, monster), 0);
    assert_eq!(damage(&state, around), 2);
    assert_eq!(damage(&state, ally), 2);
    assert_eq!(life(&state, 1), 20, "Avatars are not minions");
}

#[test]
fn day_of_judgment_banishes_evil_before_damaging_the_cross() {
    let mut state = realm("Day of Judgment");
    place_avatar(&mut state, 0, 4);
    let ghoul = spawn(&mut state, "Ghoul", 1, 11);
    let bears = spawn(&mut state, "Brown Bears", 1, 13);
    let centre = spawn(&mut state, "Brown Bears", 1, 12);
    let deep = summon_token_at(&mut state, "Cave Trolls", 1, 2, Region::Underground).unwrap();
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, Action::ChooseSquare { sq: Some(0) }), "the cross must fit in the realm");
    choose(&mut state, Action::ChooseSquare { sq: Some(12) });
    choose(&mut state, direction(CardinalDirection::North));
    assert!(state.unit_index(ghoul).is_none());
    assert!(state.players[1].banished.contains(&card_by_name("Ghoul").unwrap()));
    assert_eq!(damage(&state, bears), 3);
    assert!(state.unit_index(centre).is_none(), "7 damage at the centre");
    assert!(state.unit_index(deep).is_none(), "affected squares include the subsurface");
}

#[test]
fn abyssal_assault_splits_a_monsters_power_into_simultaneous_points() {
    let mut state = realm("Abyssal Assault");
    let monster = spawn(&mut state, "Horrible Hybrids", 0, 7);
    let first = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let warded = spawn(&mut state, "Brown Bears", 1, 8);
    let far = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    let index = state.unit_index(warded).unwrap();
    state.units[index].ward = true;
    cast(&mut state, None, None);
    choose(&mut state, Action::ChooseUnit { unit_id: monster });
    assert!(!legal(&state, 0, Action::ChooseTarget { target_id: Some(far) }));
    choose(&mut state, Action::ChooseTarget { target_id: Some(first) });
    choose(&mut state, Action::ChooseTarget { target_id: Some(first) });
    assert_eq!(damage(&state, first), 0, "damage waits until every point is assigned");
    choose(&mut state, Action::ChooseTarget { target_id: Some(warded) });
    assert_eq!(damage(&state, first), 2);
    let index = state.unit_index(warded).unwrap();
    assert!(!state.units[index].ward);
    assert_eq!(state.units[index].damage, 0);
    assert!(card_named(&state, 0, "Abyssal Assault"));
    assert!(!state.has_pending_response());
}

#[test]
fn abyssal_assault_uses_the_whole_ring_and_panpipes_per_point() {
    for pipes in [false, true] {
        let mut s = realm("Abyssal Assault");
        let monster = spawn(&mut s, "Jormungand", 0, 0);
        let avatar = s.players[1].avatar_unit_id;
        let idx = s.unit_index(avatar).unwrap();
        s.units[idx].life = 30;
        let inside = spawn(&mut s, "Foot Soldier", 1, 13);
        if pipes {
            let id = s.alloc_id();
            s.artifacts.push(sorcery_engine::state::Artifact {
                id, card: card_by_name("Panpipes of Pnom").unwrap(), owner: 0, controller: 0,
                sq: 12, region: Region::Surface, carried_by: None, tapped: false, facing: 0,
            });
        }
        cast(&mut s, None, None);
        choose(&mut s, Action::ChooseUnit { unit_id: monster });
        let options = expand_actions_without_hooks(&s, 0);
        for id in [avatar, inside, monster] {
            let target = Action::ChooseTarget { target_id: Some(id) };
            assert_eq!(options.iter().filter(|a| **a == target).count(), 1);
        }
        for _ in 0..10 {
            choose(&mut s, Action::ChooseTarget { target_id: Some(avatar) });
        }
        assert_eq!(s.avatar_of(1).unwrap().life, if pipes { 10 } else { 20 });
    }
}

#[test]
fn abyssal_assault_may_stop_early() {
    let mut state = realm("Abyssal Assault");
    let monster = spawn(&mut state, "Horrible Hybrids", 0, 7);
    let enemy = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    cast(&mut state, None, None);
    choose(&mut state, Action::ChooseUnit { unit_id: monster });
    choose(&mut state, Action::ChooseTarget { target_id: Some(enemy) });
    choose(&mut state, Action::ChooseTarget { target_id: None });
    assert_eq!(damage(&state, enemy), 1);
}

#[test]
fn carrionette_summons_an_undead_from_any_cemetery_nearby() {
    let mut state = realm("Carrionette");
    state.players[1].cemetery.push(card_by_name("Ghoul").unwrap());
    state.players[1].cemetery.push(card_by_name("Brown Bears").unwrap());
    cast(&mut state, None, None);
    let offered = expand_actions_without_hooks(&state, 0);
    assert_eq!(
        offered.iter().filter(|a| matches!(a, Action::ChooseCemeteryCard { .. })).count(),
        1,
        "only the Undead is offered"
    );
    for owner in [0, 2] {
        let wrong = Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: 0 }) };
        assert!(state.apply(0, wrong).is_err());
        assert_eq!(expand_actions_without_hooks(&state, 0), offered);
    }
    choose(&mut state, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 0 }) });
    assert!(!legal(&state, 0, Action::ChooseStep { dest: Some(Loc { sq: 12, region: Region::Surface }) }));
    let destination = Action::ChooseStep { dest: Some(Loc { sq: 6, region: Region::Surface }) };
    assert_eq!(state.pending_choice_source(0, destination), card_by_name("Carrionette"));
    choose(&mut state, destination);
    let ghoul = state.units.iter().find(|u| u.card == card_by_name("Ghoul").unwrap()).unwrap();
    assert_eq!((ghoul.sq, ghoul.controller, ghoul.owner), (6, 0, 1));
    assert!(!state.players[1].cemetery.contains(&card_by_name("Ghoul").unwrap()));
    assert!(card_named(&state, 0, "Carrionette"));
}

#[test]
fn recall_teleports_only_the_chosen_allied_minions() {
    let mut state = realm("Recall");
    let chosen = spawn(&mut state, "Brown Bears", 0, 12);
    let left = spawn(&mut state, "Brown Bears", 0, 18);
    let enemy = spawn(&mut state, "Brown Bears", 1, 13);
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, Action::ChooseTarget { target_id: Some(enemy) }));
    choose(&mut state, Action::ChooseTarget { target_id: Some(chosen) });
    assert!(!legal(&state, 0, Action::ChooseTarget { target_id: Some(chosen) }));
    choose(&mut state, Action::ChooseTarget { target_id: None });
    assert_eq!(state.units[state.unit_index(chosen).unwrap()].sq, 0);
    assert_eq!(state.units[state.unit_index(left).unwrap()].sq, 18);
}

#[test]
fn star_seeds_fills_only_the_chosen_voids_with_rubble() {
    let mut state = realm("Star-seeds of Uhr");
    state.sites[10] = None;
    state.sites[11] = None;
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, Action::ChooseSquare { sq: Some(12) }));
    choose(&mut state, Action::ChooseSquare { sq: Some(10) });
    choose(&mut state, Action::ChooseSquare { sq: None });
    assert!(state.sites[10].is_some_and(|site| site.is_rubble));
    assert!(state.sites[11].is_none());
}

#[test]
fn slide_moves_an_ally_or_disabled_enemy_as_far_as_possible_then_draws_a_spell() {
    let mut state = realm("Slide");
    let ally = spawn(&mut state, "Brown Bears", 0, 5);
    let enemy = spawn(&mut state, "Brown Bears", 1, 15);
    state.sites[9] = None;
    let caster = state.players[0].avatar_unit_id;
    assert!(!legal(&state, 0, Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: Some(enemy) }));
    let hand = state.players[0].hand.len();
    cast(&mut state, None, Some(ally));
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, 8, "it stops before the void");
    assert_eq!(state.units[state.unit_index(ally).unwrap()].region, Region::Surface);
    assert_eq!(state.players[0].hand.len(), hand, "the spell left and a spell was drawn");

    let mut state = realm("Slide");
    let enemy = spawn(&mut state, "Brown Bears", 1, 17);
    let index = state.unit_index(enemy).unwrap();
    state.units[index].disabled = true;
    cast(&mut state, None, Some(enemy));
    assert!(legal(&state, 0, direction(CardinalDirection::North)), "as far as possible can be nowhere");
    choose(&mut state, direction(CardinalDirection::West));
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].sq, 15);
}

fn sq_of_unit(state: &GameState, id: u16) -> u8 {
    state.units[state.unit_index(id).unwrap()].sq
}

#[test]
fn forbidden_edge_shift_still_draws_after_the_attempt() {
    let mut state = realm("Polar Shift");
    spawn(&mut state, "Flat Realm Society", 1, 7);
    let before = state.sites.map(|site| site.map(|s| (s.card, s.controller)));
    let hand = state.players[0].hand.len();
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(state.sites.map(|site| site.map(|s| (s.card, s.controller))), before);
    assert_eq!(sq_of_unit(&state,state.players[0].avatar_unit_id),0);
    assert_eq!(state.players[0].hand.len(), hand);
}

#[test]
fn polar_shift_wraps_columns_and_leaves_sites_behind_bedrock_stuck() {
    let mut state = realm("Polar Shift");
    let bedrock = card_by_name("Bedrock").unwrap();
    let volcano = state.sites[7].unwrap().card;
    let valley = state.sites[12].unwrap().card;
    // Column x=2 has a void at the top; column x=4 has Bedrock above a void at the bottom.
    state.sites[17] = None;
    state.sites[4] = None;
    state.sites[14] = Some(Site::played(bedrock, 0, 14));
    let low = spawn(&mut state, "Ten-tonne Slug", 1, 7);
    let high = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let stuck = spawn(&mut state, "Ten-tonne Slug", 1, 9);
    let hand = state.players[0].hand.len();
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, direction(CardinalDirection::East)), "only north or south");
    choose(&mut state, direction(CardinalDirection::North));

    assert!(state.sites[2].is_none(), "the bottom of the column is left void");
    assert_eq!(state.sites[12].unwrap().card, volcano);
    assert_eq!(state.sites[17].unwrap().card, valley);
    assert_eq!((sq_of_unit(&state, low), sq_of_unit(&state, high)), (12, 17), "units ride their sites");
    assert_eq!(sq_of_unit(&state, state.players[0].avatar_unit_id), 5, "a full column cycles");
    assert_eq!(state.sites[0].unwrap().sq, 0);

    assert_eq!(state.sites[14].unwrap().card, bedrock, "Bedrock does not move");
    assert_eq!(sq_of_unit(&state, stuck), 9, "the site behind Bedrock is stuck");
    assert!(state.sites[9].is_some());
    assert_eq!(sq_of_unit(&state, state.players[1].avatar_unit_id), 4, "the top site wraps to the bottom");
    assert!(state.sites[19].is_none());
    assert_eq!(state.players[0].hand.len(), hand, "the spell left and a spell was drawn");
    assert!(card_named(&state, 0, "Polar Shift"));
}

// FAQ: "Cards in the void do not move." The site that moves onto 7 puts the Slug and what it carries on its surface.
#[test]
fn polar_shift_raises_an_artifact_carried_in_the_void_with_its_carrier() {
    let mut state = realm("Polar Shift");
    state.sites[7] = None;
    let avatar = state.players[1].avatar_unit_id;
    place_avatar(&mut state, 1, 7);
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].region = Region::Void;
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Amethyst Core", 1, 7, Region::Void, Some(avatar));
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert!(state.sites[7].is_some());
    let core = &state.artifacts[0];
    assert_eq!((core.sq, core.region, core.carried_by), (7, Region::Surface, Some(avatar)));
    assert_eq!(state.units[state.unit_index(avatar).unwrap()].region, Region::Surface);
}

// "All units, even the really big ones, can carry artifacts" (Codex, Oversized Units Carrying Artifacts). FAQ: Polar Shift
// moves "sites and normal sized cards on them", so the Giant and the Hook stay, now partly over a void.
#[test]
fn polar_shift_leaves_an_oversized_unit_and_its_artifact_over_the_new_void() {
    for name in ["Mountain Giant", "Jormungand"] {
        let mut state = realm("Polar Shift");
        // South leaves a void on 12, above the Giant's top left part, or on 17, part of the ring.
        let (empty, void, at) = if name == "Jormungand" { (2, 17, 0) } else { (17, 12, 7) };
        state.sites[empty] = None;
        let giant = spawn(&mut state, name, 0, at);
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 0, void, Region::Surface, Some(giant));
        cast(&mut state, None, None);
        choose(&mut state, direction(CardinalDirection::South));
        assert!(state.sites[usize::from(void)].is_none());
        if name == "Mountain Giant" {
            // "Whether in whole or in part" (rulebook, The Void), a minion there is banished. Codex, Carry: the artifact stays.
            assert!(state.unit_index(giant).is_none());
        }
        let hook = state.artifacts.iter().find(|artifact| artifact.card == card_by_name("Meat Hook").unwrap()).unwrap();
        assert_eq!((hook.sq, hook.region), (void, Region::Void), "{name}");
        if name == "Mountain Giant" {
            assert_eq!(hook.carried_by, None);
        }
    }
}

// Codex, Oversized Units: they "occupy multiple locations". Megamoeba on 1 square has normal size, also while it's disabled,
// so it moves with its site. Its FAQ says the same.
#[test]
fn polar_shift_moves_a_disabled_megamoeba_with_its_site() {
    for (disabled, silenced) in [(true, false), (false, true), (false, false)] {
        let mut state = realm("Polar Shift");
        state.sites[2] = None;
        let amoeba = spawn(&mut state, "Megamoeba", 0, 7);
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 0, 7, Region::Surface, Some(amoeba));
        let slot = state.unit_index(amoeba).unwrap();
        state.units[slot].disabled = disabled;
        state.units[slot].silenced = silenced;
        cast(&mut state, None, None);
        choose(&mut state, direction(CardinalDirection::South));
        assert_eq!(sq_of_unit(&state, amoeba), 2);
        let hook = state.artifacts[0];
        assert_eq!((hook.sq, hook.region, hook.carried_by), (2, Region::Surface, Some(amoeba)));
    }
}

// A disabled Megamoeba on several squares is oversized, so it stays. What it holds underground stays there too.
#[test]
fn polar_shift_keeps_a_disabled_megamoebas_buried_artifact_underground() {
    let mut state = realm("Polar Shift");
    let amoeba = spawn(&mut state, "Megamoeba", 0, 7);
    for (sq, region) in [(8, Region::Underground), (7, Region::Surface)] {
        sorcery_engine::effects::move_unit_to(&mut state, amoeba, sq, region);
    }
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 0, 8, Region::Underground, Some(amoeba));
    let slot = state.unit_index(amoeba).unwrap();
    state.units[slot].disabled = true;
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::South));
    let hook = state.artifacts[0];
    assert_eq!((hook.sq, hook.region, hook.carried_by), (8, Region::Underground, Some(amoeba)));
}

#[test]
fn snowball_rolls_up_every_other_unit_on_its_path_and_damages_them_by_its_size() {
    let mut state = realm("Snowball");
    place_avatar(&mut state, 0, 10);
    let ally = spawn(&mut state, "Ten-tonne Slug", 0, 10);
    let hidden = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let index = state.unit_index(hidden).unwrap();
    state.units[index].stealth = true;
    let last = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    let buried = summon_token_at(&mut state, "Cave Trolls", 1, 11, Region::Underground).unwrap();
    let aside = spawn(&mut state, "Ten-tonne Slug", 1, 15);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::East));
    for id in [ally, hidden, last] {
        assert_eq!(sq_of_unit(&state, id), 14);
        assert_eq!(damage(&state, id), 3, "three units are in the snowball");
    }
    assert_eq!(sq_of_unit(&state, state.players[0].avatar_unit_id), 10, "the caster is not rolled up");
    assert_eq!(life(&state, 0), 20);
    assert_eq!((sq_of_unit(&state, buried), damage(&state, buried)), (11, 0));
    assert_eq!(damage(&state, aside), 0);

    let mut state = realm("Snowball");
    place_avatar(&mut state, 0, 10);
    state.sites[13] = None;
    let near = spawn(&mut state, "Ten-tonne Slug", 1, 11);
    let beyond = spawn(&mut state, "Ten-tonne Slug", 1, 14);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!((sq_of_unit(&state, near), damage(&state, near)), (12, 1), "it stops before the void");
    assert_eq!(damage(&state, beyond), 0);
}

#[test]
fn when_the_peaks_fell_rolls_snow_forward_from_chosen_sites() {
    let mut state = realm("When the Peaks Fell");
    let start = spawn(&mut state, "Ten-tonne Slug", 1, 6);
    let middle = spawn(&mut state, "Ten-tonne Slug", 0, 11);
    let end = spawn(&mut state, "Ten-tonne Slug", 1, 16);
    let buried = summon_token_at(&mut state, "Cave Trolls", 1, 11, Region::Underground).unwrap();
    let top = spawn(&mut state, "Ten-tonne Slug", 1, 18);
    state.sites[12] = None;
    let short = spawn(&mut state, "Ten-tonne Slug", 1, 2);
    let past_void = spawn(&mut state, "Ten-tonne Slug", 1, 17);
    state.sites[3].as_mut().unwrap().controller = 1;
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, Action::ChooseSquare { sq: Some(3) }), "only allied sites");
    assert_eq!(state.pending_choice_source(0, Action::ChooseSquare { sq: Some(6) }),
        card_by_name("When the Peaks Fell"));
    // The second path overlaps the first. Each passenger still takes damage once.
    for sq in [6, 11, 18, 2] {
        choose(&mut state, Action::ChooseSquare { sq: Some(sq) });
    }
    assert!(!legal(&state, 0, Action::ChooseSquare { sq: Some(6) }), "each site once");
    choose(&mut state, Action::ChooseSquare { sq: None });

    for id in [start, middle, end] {
        let unit = &state.units[state.unit_index(id).unwrap()];
        assert_eq!((unit.sq, unit.damage), (16, 3));
        assert!(unit.is_disabled());
    }
    assert_eq!((sq_of_unit(&state, buried), damage(&state, buried)), (11, 0), "only surface units");
    let top = &state.units[state.unit_index(top).unwrap()];
    assert_eq!(top.damage, 0, "snow that never moves never stops");
    assert!(!top.is_disabled());
    assert_eq!((sq_of_unit(&state, short), damage(&state, short)), (7, 3), "snow stops before a void");
    assert_eq!(damage(&state, past_void), 0);
    end_turn(&mut state, 0);
    assert!(state.units[state.unit_index(end).unwrap()].is_disabled());
    end_turn(&mut state, 1);
    assert!(!state.units[state.unit_index(end).unwrap()].is_disabled());
}

#[test]
fn when_the_peaks_fell_carries_and_damages_an_avatar_without_disabling_it() {
    let mut state = realm("When the Peaks Fell");
    place_avatar(&mut state, 1, 11);
    let life = state.avatar_of(1).unwrap().life;
    cast(&mut state, None, None);
    choose(&mut state, Action::ChooseSquare { sq: Some(6) });
    choose(&mut state, Action::ChooseSquare { sq: None });
    let avatar = state.avatar_of(1).unwrap();
    assert_eq!((avatar.sq, life - avatar.life), (16, 3));
    assert!(!avatar.is_disabled(), "an Avatar can't be disabled");
}

#[test]
fn divine_lance_breaks_chosen_allied_wards_to_raise_one_damage_instance() {
    let mut state = realm("Divine Lance");
    let broken = spawn(&mut state, "Brown Bears", 0, 3);
    let kept = spawn(&mut state, "Brown Bears", 0, 4);
    let enemy_ward = spawn(&mut state, "Brown Bears", 1, 5);
    for id in [broken, kept, enemy_ward] {
        let index = state.unit_index(id).unwrap();
        state.units[index].ward = true;
    }
    let surface = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let below = summon_token_at(&mut state, "Cave Trolls", 1, 12, Region::Underground).unwrap();
    place_avatar(&mut state, 1, 12);
    let outside = spawn(&mut state, "Ten-tonne Slug", 1, 13);
    cast(&mut state, Some(12), None);
    let spend = |damage, id| Action::BoostSiteDamage { site: 12, damage, ward: Some(WardBearer::Unit(id)) };
    assert!(!legal(&state, 0, spend(1, enemy_ward)));
    assert_eq!(state.pending_choice_source(0, spend(1, broken)), card_by_name("Divine Lance"));
    choose(&mut state, spend(1, broken));
    assert!(!legal(&state, 0, spend(2, broken)));
    choose(&mut state, Action::BoostSiteDamage { site: 12, damage: 2, ward: None });
    assert_eq!(damage(&state, surface), 2, "one instance of 1 + 1 per broken Ward");
    assert_eq!(damage(&state, below), 2, "every minion at the site");
    assert_eq!(life(&state, 1), 20, "only minions");
    assert_eq!(damage(&state, outside), 0);
    assert!(!state.units[state.unit_index(broken).unwrap()].ward);
    assert!(state.units[state.unit_index(kept).unwrap()].ward);
    assert!(card_named(&state, 0, "Divine Lance"));
}

#[test]
fn chorus_of_condemnation_makes_each_player_discard_a_card_of_their_choice() {
    let mut state = realm("Chorus of Condemnation");
    let zap = card_by_name("Zap!").unwrap();
    let valley = card_by_name("Valley").unwrap();
    state.players[0].hand.extend([zap, valley]);
    state.players[1].hand = vec![valley, zap];
    cast(&mut state, None, None);
    assert!(!legal(&state, 1, Action::discard(0)), "the caster discards first");
    choose(&mut state, Action::discard(1));
    assert_eq!(state.players[0].hand, vec![zap]);
    let discard = Action::discard(0);
    assert!(legal(&state, 1, discard));
    assert!(!legal(&state, 0, discard));
    apply(&mut state, 1, discard).unwrap();
    assert_eq!(state.players[1].hand, vec![zap]);
    assert!(state.players[1].cemetery.contains(&valley));
    assert!(state.players[0].cemetery.contains(&valley));
    assert!(!state.has_pending_response());

    let mut state = realm("Chorus of Condemnation");
    state.players[1].hand = vec![zap];
    cast(&mut state, None, None);
    assert!(!legal(&state, 0, Action::discard(0)), "an empty hand is skipped");
    apply(&mut state, 1, Action::discard(0)).unwrap();
    assert!(state.players[1].hand.is_empty());
}

#[test]
fn return_to_nature_returns_up_to_three_cards_from_one_cemetery_to_their_decks() {
    let mut state = realm("Return to Nature");
    let zap = card_by_name("Zap!").unwrap();
    let valley = card_by_name("Valley").unwrap();
    let bears = card_by_name("Brown Bears").unwrap();
    state.players[1].cemetery.extend([bears, valley, zap]);
    state.players[0].cemetery.push(bears);
    let hand = state.players[0].hand.len();
    cast(&mut state, None, None);
    choose(&mut state, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 1 }) });
    assert!(!legal(&state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) }), "one cemetery only");
    assert!(!legal(&state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 1 }) }), "each card once");
    choose(&mut state, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 2 }) });
    choose(&mut state, Action::ChooseCemeteryCard { card: None });
    assert_eq!(state.players[1].cemetery.as_slice(), &[bears]);
    assert_eq!(state.players[1].atlas[0], valley, "sites go to the bottom of the atlas");
    assert_eq!(state.players[1].spellbook[0], zap, "spells go to the bottom of the spellbook");
    assert_eq!(state.players[0].cemetery.as_slice(), &[bears, card_by_name("Return to Nature").unwrap()]);
    assert_eq!(state.players[0].hand.len(), hand, "the spell left and a spell was drawn");
}

#[test]
fn border_militia_summons_foot_soldiers_only_at_sites_bordering_enemy_sites() {
    let mut state = realm("Border Militia");
    for sq in 15..20 {
        state.sites[sq].as_mut().unwrap().controller = 1;
    }
    cast(&mut state, None, None);
    let soldier = card_by_name("Foot Soldier").unwrap();
    let mut squares: Vec<u8> = state
        .units
        .iter()
        .filter(|unit| unit.card == soldier)
        .inspect(|unit| assert_eq!((unit.controller, unit.region), (0, Region::Surface)))
        .map(|unit| unit.sq)
        .collect();
    squares.sort_unstable();
    assert_eq!(squares, vec![10, 11, 12, 13, 14]);
    assert!(card_named(&state, 0, "Border Militia"));
}

#[test]
fn release_the_hounds_summons_two_hellhounds_at_the_avatar_with_charge_this_turn() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm("Release the Hounds");
    let hellhounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection = vec![hellhounds; 3];
    place_avatar(&mut state, 0, 7);
    cast(&mut state, None, None);
    let hounds: Vec<u16> = state.units.iter().filter(|unit| unit.card == hellhounds).map(|unit| unit.id).collect();
    assert_eq!(hounds.len(), 2);
    assert_eq!(state.players[0].collection.len(), 1);
    for &id in &hounds {
        let unit = &state.units[state.unit_index(id).unwrap()];
        assert_eq!((unit.sq, unit.region), (7, Region::Surface));
        assert!(state.unit_keywords(unit).has(Keywords::CHARGE));
    }
    end_turn(&mut state, 0);
    let unit = &state.units[state.unit_index(hounds[0]).unwrap()];
    assert!(!state.unit_keywords(unit).has(Keywords::CHARGE), "only this turn");
}

#[test]
fn divine_lance_accepts_a_site_ward_and_can_stop_without_breaking_it() {
    let mut state = realm("Divine Lance");
    let target = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    state.sites[3].as_mut().unwrap().ward = true;
    cast(&mut state, Some(12), None);
    let offers = expand_actions_without_hooks(&state, 0);
    assert_eq!(offers.len(), 2, "break the only allied site Ward or stop");
    assert_eq!(damage(&state, target), 0);
    assert!(!card_named(&state, 0, "Divine Lance"));
    for (index, expected) in [(0, 2), (1, 1)] {
        let mut branch = state.clone();
        choose(&mut branch, offers[index]);
        assert_eq!(damage(&branch, target), expected);
        assert_eq!(branch.sites[3].unwrap().ward, index == 1);
        assert!(card_named(&branch, 0, "Divine Lance"));
    }
}

#[test]
fn divine_lance_waits_for_the_recipient_to_choose_prevention() {
    use sorcery_engine::engine::DamagePrevention;
    let mut state = realm("Divine Lance");
    let turtle = spawn(&mut state, "Tufted Turtles", 1, 12);
    let slug = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let index = state.unit_index(turtle).unwrap();
    state.units[index].ward = true;
    cast(&mut state, Some(12), None);
    let prevent = Action::ChooseDamagePrevention { unit_id: turtle, effect: DamagePrevention::Spend(PreventionKind::Printed) };
    assert!(legal(&state, 1, prevent));
    assert_eq!(damage(&state, slug), 0);
    assert!(!card_named(&state, 0, "Divine Lance"));
    assert!(apply(&mut state, 0, prevent).is_err());
    apply(&mut state, 1, prevent).unwrap();
    assert_eq!(damage(&state, slug), 1);
    assert_eq!(damage(&state, turtle), 0);
    assert!(state.units[index].ward);
    assert!(card_named(&state, 0, "Divine Lance"));
}

#[test]
fn divine_lance_breaks_mixed_wards_once_and_deals_three_in_one_batch() {
    use sorcery_engine::ecs::observation::observe_for_policy;
    let mut state = realm("Divine Lance");
    let marks = spawn(&mut state, "Brown Bears", 0, 3);
    let victim = spawn(&mut state, "Ten-tonne Slug", 1, 12);
    let protected = spawn(&mut state, "Brown Bears", 1, 12);
    for id in [marks, protected] {
        let index = state.unit_index(id).unwrap();
        state.units[index].ward = true;
    }
    for (sq, controller) in [(3, 0), (4, 1)] {
        let site = state.sites[sq].as_mut().unwrap();
        site.ward = true;
        site.controller = controller;
    }
    cast(&mut state, Some(12), None);
    let spend = |damage, bearer| Action::BoostSiteDamage { site: 12, damage, ward: Some(bearer) };
    let first = spend(1, WardBearer::Site(3));
    let second = spend(2, WardBearer::Unit(marks));
    let view = |s: &GameState, p: u8| observe_for_policy(s, p.try_into().unwrap(), &StaticScriptRegistry::build());
    assert!(view(&state, 0).visible_choices.contains(&first));
    assert!(view(&state, 1).visible_choices.is_empty());
    let before = format!("{state:?}");
    for (player, reply) in [(1, first), (0, second), (0, spend(1, WardBearer::Site(4))),
        (0, spend(1, WardBearer::Unit(protected))), (0, spend(1, WardBearer::Site(255)))] {
        assert!(apply(&mut state, player, reply).is_err());
        assert_eq!(format!("{state:?}"), before);
    }
    choose(&mut state, first);
    assert!(!state.sites[3].unwrap().ward);
    assert!(state.sites[4].unwrap().ward);
    assert!(!legal(&state, 0, spend(2, WardBearer::Site(3))));
    assert_eq!(damage(&state, victim), 0);
    let mut replay = state.clone();
    for branch in [&mut state, &mut replay] {
        choose(branch, second);
        assert_eq!(damage(branch, victim), 3);
        assert_eq!(damage(branch, protected), 0);
        assert!(!branch.units[branch.unit_index(protected).unwrap()].ward);
        assert_eq!(branch.players[0].cemetery.iter().filter(|c| c.def().name == "Divine Lance").count(), 1);
    }
    assert_eq!(format!("{state:?}"), format!("{replay:?}"));
}

#[test]
fn frost_waits_for_prevention_before_disabling_the_original_occupants() {
    use sorcery_engine::engine::DamagePrevention;
    let mut state = realm("Frost Breath");
    let bears = spawn(&mut state, "Brown Bears", 0, 7);
    let turtles = spawn(&mut state, "Tufted Turtles", 1, 12);
    let slot = state.unit_index(turtles).unwrap();
    state.units[slot].ward = true;
    let spell = card_by_name("Frost Breath").unwrap();
    cast_by(&mut state, bears, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    let options = [DamagePrevention::Spend(PreventionKind::Printed), DamagePrevention::Ward]
        .map(|effect| Action::ChooseDamagePrevention { unit_id: turtles, effect });
    assert_eq!(expand_actions_without_hooks(&state, 1), options);
    assert!(!state.units[slot].is_disabled());
    assert!(!state.players[0].cemetery.contains(&spell));
    assert!(apply(&mut state, 0, options[0]).is_err());
    assert_eq!(expand_actions_without_hooks(&state, 1), options);
    apply(&mut state, 1, options[0]).unwrap();
    assert!(state.units[slot].is_disabled());
    assert!(!state.units[slot].ward, "the subsequent disable removes the unspent Ward");
    assert_eq!(damage(&state, turtles), 0);
    assert_eq!(state.players[0].cemetery.iter().filter(|&&id| id == spell).count(), 1);
}

#[test]
fn ordinary_grid_respects_immunity_and_doubles_only_eligible_hits() {
    let mut state = realm("Flame Strike");
    let earl = spawn(&mut state, "Earl of the Ivory Towers", 1, 1);
    let slug = spawn(&mut state, "Ten-tonne Slug", 1, 1);
    spawn(&mut state, "Doomsday Prophet", 1, 6);
    cast(&mut state, None, None);
    choose(&mut state, direction(CardinalDirection::East));
    assert_eq!(damage(&state, earl), 0);
    assert_eq!(damage(&state, slug), 6);
}

#[test]
fn generic_frog_token_can_cast_frost_breath_as_a_beast() {
    let mut state = realm("Frost Breath");
    let frog = spawn(&mut state, "Frog", 0, 7);
    let target = spawn(&mut state, "Brown Bears", 1, 12);
    cast_by(&mut state, frog, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert_eq!(damage(&state, target), 2);
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());
}

// Star-seeds of Uhr: "Fill up to thirteen voids with Rubble." What was in the void is atop the Rubble, as when a site
// is played there. Jormungand's anchor is on 0, so the artifact it holds on 18 needs its own update.
#[test]
fn a_void_filled_with_rubble_brings_its_occupants_to_the_surface() {
    let mut state = realm("Star-seeds of Uhr");
    state.sites[18] = None;
    let worm = spawn(&mut state, "Jormungand", 0, 0);
    let walker = summon_token_at(&mut state, "Ten-tonne Slug", 1, 18, Region::Void);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Blightstone", 0, 18, Region::Void, Some(worm));
    cast(&mut state, None, None);
    choose(&mut state, Action::ChooseSquare { sq: Some(18) });
    if legal(&state, 0, Action::ChooseSquare { sq: None }) {
        choose(&mut state, Action::ChooseSquare { sq: None });
    }
    assert!(state.sites[18].is_some());
    let stone = &state.artifacts[0];
    assert_eq!((stone.sq, stone.region, stone.carried_by), (18, Region::Surface, Some(worm)));
    if let Some(slot) = walker.and_then(|id| state.unit_index(id)) {
        assert_eq!(state.units[slot].region, Region::Surface);
    }
    sorcery_engine::ecs::query::validate_world(sorcery_engine::ecs::query::View::new(&state)).unwrap();
}

// Codex, Disabled: a disabled minion loses Stealth marks.
#[test]
fn a_minion_disabled_by_frost_breath_loses_its_stealth() {
    let mut state = realm("Frost Breath");
    let frog = spawn(&mut state, "Frog", 0, 7);
    let target = spawn(&mut state, "Brown Bears", 1, 12);
    let slot = state.unit_index(target).unwrap();
    state.units[slot].stealth = true;
    cast_by(&mut state, frog, None, None);
    choose(&mut state, direction(CardinalDirection::North));
    assert!(state.units[slot].is_disabled() && !state.units[slot].stealth);
}
