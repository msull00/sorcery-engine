use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{conjure_treasure_at, grant_ward, summon_token_at};
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckSpec, apply_action_with, check_state_based_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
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
    state.unit_index(id).is_some()
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

/// A full realm owned by player 0 except square 19, with two of each threshold on row 3.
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
        let name = match sq {
            15 => "Mountain Peaks",
            16 => "Active Volcano",
            17 => "Deep Sea",
            _ => "Valley",
        };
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

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

fn token(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn cast_minion(state: &mut GameState, name: &str, sq: u8) -> u16 {
    state.players[0].hand.push(card(name));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    apply(state, 0, Action::CastMinion { hand_idx, sq, region: Region::Surface }).unwrap();
    state.units.iter().find(|u| u.card == card(name) && u.sq == sq).unwrap().id
}

fn genesis_targets(state: &GameState) -> Vec<Action> {
    actions(state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::ChooseGenesisTarget { .. }))
        .collect()
}

fn target_unit(id: u16) -> Action {
    Action::ChooseGenesisTarget { id: Some(id), at: None }
}

const DECLINE: Action = Action::ChooseGenesisTarget { id: None, at: None };

fn activate(state: &mut GameState, source_id: u16, target_unit: Option<u16>) -> Result<(), &'static str> {
    apply(state, 0, Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit },
    })
}

fn offers_ability(state: &GameState, source_id: u16) -> bool {
    actions(state, 0)
        .iter()
        .any(|a| matches!(a, Action::ActivateAbility { source_id: s, .. } if *s == source_id))
}

#[test]
fn a_yeti_so_shy_costs_four_mana() {
    let mut state = realm();
    let hand_idx = state.players[0].hand.len() as u8;
    state.players[0].hand.push(card("A Yeti So Shy"));
    let cast = Action::CastMinion { hand_idx, sq: 5, region: Region::Surface };
    set_mana(&mut state, 0, 3);
    assert!(!actions(&state, 0).contains(&cast));
    set_mana(&mut state, 0, 4);
    assert!(actions(&state, 0).contains(&cast));
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn a_yeti_so_shy_is_disabled_off_the_outer_squares() {
    let mut state = realm();
    let edge = token(&mut state, "A Yeti So Shy", 0, 5);
    let inner = token(&mut state, "A Yeti So Shy", 0, 7);
    settle(&mut state);
    assert!(!unit(&state, edge).is_disabled());
    assert!(unit(&state, edge).stealth, "Stealth mark on entry");
    assert!(unit(&state, inner).is_disabled(), "Outerbound disables an inner Yeti");
    assert!(!unit(&state, inner).stealth, "a disabled minion loses its Stealth mark");

    // Moving out to the edge ends the disable.
    sorcery_engine::effects::move_unit_to(&mut state, inner, 9, Region::Surface);
    settle(&mut state);
    assert!(state.unit_index(inner).is_some_and(|i| !state.units[i].is_disabled()));
}

#[test]
fn arctic_fox_cannot_be_disabled_and_frozen_horror_disables_other_nearby_minions() {
    let mut state = realm();
    let horror = token(&mut state, "Frozen Horror", 0, 6);
    let fox = token(&mut state, "Arctic Fox", 1, 7);
    let ally = token(&mut state, "Foot Soldier", 0, 11);
    let enemy = token(&mut state, "Foot Soldier", 1, 12);
    let far = token(&mut state, "Foot Soldier", 1, 8);
    settle(&mut state);
    assert!(unit(&state, horror).stealth && unit(&state, fox).stealth);

    assert!(offers_ability(&state, horror));
    activate(&mut state, horror, None).unwrap();
    let horror_now = unit(&state, horror);
    assert!(!horror_now.stealth, "Break Stealth spends the mark");
    assert!(!horror_now.is_disabled());
    assert!(unit(&state, ally).is_disabled() && unit(&state, enemy).is_disabled());
    assert!(!unit(&state, far).is_disabled());
    assert!(!unit(&state, fox).is_disabled(), "Arctic Fox can't be disabled");
    assert!(unit(&state, fox).stealth, "and so keeps its Stealth mark");
    assert!(!offers_ability(&state, horror), "no Stealth mark, no Break Stealth");

    // A minion that moves nearby later is not disabled.
    sorcery_engine::effects::move_unit_to(&mut state, far, 7, Region::Surface);
    settle(&mut state);
    assert!(!unit(&state, far).is_disabled());

    // The disable lasts until the Horror's controller starts a turn.
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert_eq!(state.active_player, 1);
    assert!(unit(&state, enemy).is_disabled());
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    assert_eq!(state.active_player, 0);
    assert!(!unit(&state, enemy).is_disabled() && !unit(&state, ally).is_disabled());
}

#[test]
fn aria_wraith_destroys_nearby_artifacts_and_disabled_minions() {
    let mut state = realm();
    let wraith = token(&mut state, "Aria Wraith", 0, 6);
    let disabled = token(&mut state, "Foot Soldier", 1, 12);
    unit_mut(&mut state, disabled).disabled = true;
    let active = token(&mut state, "Foot Soldier", 1, 7);
    let far_disabled = token(&mut state, "Foot Soldier", 1, 8);
    unit_mut(&mut state, far_disabled).disabled = true;
    conjure_treasure_at(&mut state, 1, 11, Region::Surface);
    conjure_treasure_at(&mut state, 1, 13, Region::Surface);
    settle(&mut state);
    let near_artifact = state.artifacts.iter().find(|a| a.sq == 11).unwrap().id;
    let far_artifact = state.artifacts.iter().find(|a| a.sq == 13).unwrap().id;

    activate(&mut state, wraith, None).unwrap();
    settle(&mut state);
    assert!(!state.artifacts.iter().any(|a| a.id == near_artifact));
    assert!(state.artifacts.iter().any(|a| a.id == far_artifact), "artifacts must be nearby too");
    assert!(!alive(&state, disabled));
    assert!(alive(&state, active), "only disabled minions are destroyed");
    assert!(alive(&state, far_disabled));
    assert!(!unit(&state, wraith).stealth);
    assert!(!offers_ability(&state, wraith));
}

#[test]
fn angry_mob_must_kill_a_visible_adjacent_unique_or_elite_minion() {
    let mut state = realm();
    let hidden = token(&mut state, "A Yeti So Shy", 1, 5);
    let exposed = token(&mut state, "A Yeti So Shy", 1, 7);
    let ordinary = token(&mut state, "Eltham Townsfolk", 1, 11);
    settle(&mut state);
    assert!(unit(&state, hidden).stealth && !unit(&state, exposed).stealth);
    cast_minion(&mut state, "Angry Mob", 6);
    assert_eq!(genesis_targets(&state), vec![target_unit(exposed)], "no decline, no Stealth, no Ordinary");
    assert!(apply(&mut state, 0, target_unit(ordinary)).is_err());
    apply(&mut state, 0, target_unit(exposed)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, exposed));
    assert!(alive(&state, hidden) && alive(&state, ordinary));
}

#[test]
fn bane_widow_may_kill_a_minion_here() {
    let mut state = realm();
    let enemy = token(&mut state, "Amazon Warriors", 1, 7);
    let adjacent = token(&mut state, "Foot Soldier", 1, 8);
    let widow = cast_minion(&mut state, "Bane Widow", 7);
    let choices = genesis_targets(&state);
    assert!(choices.contains(&target_unit(enemy)) && choices.contains(&DECLINE));
    assert!(!choices.contains(&target_unit(adjacent)));

    let mut declined = state.clone();
    apply(&mut declined, 0, DECLINE).unwrap();
    settle(&mut declined);
    assert!(alive(&declined, enemy));

    apply(&mut state, 0, target_unit(enemy)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, enemy) && alive(&state, widow));
}

#[test]
fn demon_hunter_and_giant_killer_check_subtype_and_range() {
    let mut state = realm();
    let demon = token(&mut state, "Hellhounds", 1, 7);
    let diagonal_demon = token(&mut state, "Hellhounds", 1, 12);
    let undead = token(&mut state, "Ghoul", 1, 11);
    cast_minion(&mut state, "Demon Hunter", 6);
    assert_eq!(genesis_targets(&state), vec![target_unit(demon)]);
    assert!(apply(&mut state, 0, target_unit(diagonal_demon)).is_err());
    apply(&mut state, 0, target_unit(demon)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, demon) && alive(&state, undead));

    // Giant Killer reaches a diagonal Giant; a warded enemy breaks its Ward instead.
    let giant = token(&mut state, "A Yeti So Shy", 1, 3);
    settle(&mut state);
    assert!(unit(&state, giant).stealth);
    unit_mut(&mut state, giant).stealth = false;
    grant_ward(&mut state, giant);
    cast_minion(&mut state, "Giant Killer", 7);
    assert_eq!(genesis_targets(&state), vec![target_unit(giant)]);
    apply(&mut state, 0, target_unit(giant)).unwrap();
    settle(&mut state);
    assert!(alive(&state, giant) && !unit(&state, giant).ward);
}

#[test]
fn bitten_strikes_a_nearby_evil_minion_and_gravedigger_burrows_undead() {
    let mut state = realm();
    let demon = token(&mut state, "Hellhounds", 1, 12);
    let mortal = token(&mut state, "Eltham Townsfolk", 1, 7);
    let bitten = cast_minion(&mut state, "Bitten", 6);
    assert_eq!(genesis_targets(&state), vec![target_unit(demon)]);
    apply(&mut state, 0, target_unit(demon)).unwrap();
    assert_eq!(unit(&state, demon).damage, 2);
    assert_eq!(unit(&state, bitten).damage, 0, "a strike is one-sided");
    assert_eq!(unit(&state, mortal).damage, 0);

    let ghoul = token(&mut state, "Ghoul", 1, 9);
    cast_minion(&mut state, "Gravedigger", 8);
    assert_eq!(genesis_targets(&state), vec![target_unit(ghoul)]);
    apply(&mut state, 0, target_unit(ghoul)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, ghoul), "an Undead without Burrowing dies underground");
    assert!(state.players[1].cemetery.contains(&card("Ghoul")));
}

#[test]
fn frost_elemental_disables_an_adjacent_unit_and_casts_only_air_or_water() {
    let mut state = realm();
    let enemy = token(&mut state, "Foot Soldier", 1, 7);
    let warded = token(&mut state, "Foot Soldier", 1, 11);
    grant_ward(&mut state, warded);
    let frost = cast_minion(&mut state, "Frost Elemental", 6);
    let choices = genesis_targets(&state);
    assert!(choices.contains(&target_unit(enemy)) && choices.contains(&target_unit(warded)));
    assert!(!choices.contains(&DECLINE));

    let mut ward_branch = state.clone();
    apply(&mut ward_branch, 0, target_unit(warded)).unwrap();
    assert!(!unit(&ward_branch, warded).ward && !unit(&ward_branch, warded).is_disabled());

    apply(&mut state, 0, target_unit(enemy)).unwrap();
    assert!(unit(&state, enemy).is_disabled());
    let mut spells = state.clone();
    // Air and Water Spellcaster.
    unit_mut(&mut spells, frost).entered_turn = 1;
    spells.players[0].hand = vec![card("Arc Lightning"), card("Incinerate")];
    set_mana(&mut spells, 0, 20);
    let casts = |index: u8| {
        actions(&spells, 0).iter().any(|a| {
            matches!(a, Action::CastMagic { hand_idx, caster_id, .. } if *hand_idx == index && *caster_id == frost)
        })
    };
    assert!(casts(0), "Air spell");
    assert!(!casts(1), "no Fire spell");
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(unit(&state, enemy).is_disabled(), "still disabled on the opponent's turn");
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    assert!(!unit(&state, enemy).is_disabled());
}

#[test]
fn hailstriker_damages_and_disables_each_minion_at_an_adjacent_location() {
    let mut state = realm();
    let bitten = token(&mut state, "Bitten", 1, 7);
    unit_mut(&mut state, bitten).damage = 1;
    let soldier = token(&mut state, "Amazon Warriors", 1, 7);
    let elsewhere = token(&mut state, "Foot Soldier", 1, 11);
    let skeletons = state.units.iter().filter(|u| u.card == card("Skeleton")).count();
    let hail = cast_minion(&mut state, "Hailstriker", 6);
    let choices = genesis_targets(&state);
    let at = |sq| Action::ChooseGenesisTarget { id: None, at: Some(Loc { sq, region: Region::Surface }) };
    for sq in [1, 5, 6, 7, 11] {
        assert!(choices.contains(&at(sq)), "adjacent location {sq}");
    }
    assert!(!choices.contains(&at(12)) && !choices.contains(&DECLINE));
    apply(&mut state, 0, at(7)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, bitten));
    assert_eq!(
        state.units.iter().filter(|u| u.card == card("Skeleton")).count(),
        skeletons,
        "a disabled minion's Deathrite does not trigger"
    );
    assert_eq!(unit(&state, soldier).damage, 1);
    assert!(unit(&state, soldier).is_disabled());
    assert_eq!(unit(&state, elsewhere).damage, 0);
    assert!(!unit(&state, hail).is_disabled());

    // Printed Ranged.
    unit_mut(&mut state, hail).entered_turn = 1;
    apply(&mut state, 0, Action::ShootRanged { unit_id: hail, direction: CardinalDirection::North }).unwrap();
    settle(&mut state);
    assert!(!alive(&state, elsewhere));
}

#[test]
fn fey_changeling_summons_to_any_site_and_may_return_a_minion_here() {
    let mut state = realm();
    state.sites[18].as_mut().unwrap().controller = 1;
    let enemy = token(&mut state, "Amazon Warriors", 1, 18);
    let hand = state.players[1].hand.len();
    let fey = cast_minion(&mut state, "Fey Changeling", 18);
    let choices = genesis_targets(&state);
    assert!(choices.contains(&target_unit(enemy)) && choices.contains(&target_unit(fey)));
    assert!(choices.contains(&DECLINE));
    apply(&mut state, 0, target_unit(enemy)).unwrap();
    assert!(!alive(&state, enemy));
    assert_eq!(state.players[1].hand.len(), hand + 1);
    assert_eq!(state.players[1].hand.last(), Some(&card("Amazon Warriors")));

    // Without the printed permission a minion can't be cast to an enemy site.
    state.players[0].hand.push(card("Foot Soldier"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    assert!(apply(&mut state, 0, Action::CastMinion { hand_idx, sq: 18, region: Region::Surface }).is_err());
}

#[test]
fn abaddon_succubus_lures_an_adjacent_enemy_once_per_turn() {
    let mut state = realm();
    let succubus = token(&mut state, "Abaddon Succubus", 0, 6);
    let enemy = token(&mut state, "Amazon Warriors", 1, 7);
    let ally = token(&mut state, "Foot Soldier", 0, 11);
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).life = 15;
    let offered: Vec<Action> = actions(&state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == succubus))
        .collect();
    assert_eq!(offered.len(), 1);
    assert!(activate(&mut state, succubus, Some(ally)).is_err());
    activate(&mut state, succubus, Some(enemy)).unwrap();
    assert_eq!(unit(&state, enemy).sq, 6);
    assert_eq!(unit(&state, enemy).damage, 2);
    assert_eq!(unit(&state, avatar).life, 17);
    assert!(!offers_ability(&state, succubus), "once on your turn");
}

#[test]
fn abaddon_succubus_heals_even_when_the_lured_enemy_shares_her_location_and_is_warded() {
    let mut state = realm();
    let succubus = token(&mut state, "Abaddon Succubus", 0, 6);
    let here = token(&mut state, "Amazon Warriors", 1, 6);
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).life = 15;
    let mut warded = state.clone();
    activate(&mut state, succubus, Some(here)).unwrap();
    assert_eq!((unit(&state, here).damage, unit(&state, avatar).life), (2, 17));

    grant_ward(&mut warded, here);
    activate(&mut warded, succubus, Some(here)).unwrap();
    assert!(!unit(&warded, here).ward);
    assert_eq!((unit(&warded, here).damage, unit(&warded, avatar).life), (0, 15));
}

#[test]
fn frog_tokens_submerge_in_water() {
    let mut state = realm();
    for name in ["Frog (Blue)", "Frog (Green)", "Frog (Red)"] {
        let frog = token(&mut state, name, 0, 17);
        let reach = state.reachable_by(&unit(&state, frog), state.terrain_masks(), 1);
        assert_ne!(reach[Region::Underwater as usize] & bit(17), 0, "{name} can submerge");
        let soldier = token(&mut state, "Foot Soldier", 0, 17);
        let reach = state.reachable_by(&unit(&state, soldier), state.terrain_masks(), 1);
        assert_eq!(reach[Region::Underwater as usize] & bit(17), 0);
    }
}

#[test]
fn apprentice_wizard_genesis_draws_a_spell() {
    let mut state = realm();
    let spells = state.players[0].spellbook.len();
    cast_minion(&mut state, "Apprentice Wizard", 6);
    assert_eq!(state.players[0].spellbook.len(), spells - 1);
    assert_eq!(state.players[0].hand, vec![card("Foot Soldier")]);
}

#[test]
fn lacuna_drags_only_a_weaker_adjacent_minion_across_regions() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Deep Sea"), 0, 7));
    // Codex, Rubble: "treated the same as any other site".
    state.sites[5].as_mut().unwrap().is_rubble = true;
    let weak = summon_token_at(&mut state, "Coy Nixie", 1, 7, Region::Underwater).unwrap();
    let other = token(&mut state, "Foot Soldier", 0, 5);
    let equal = token(&mut state, "Hounds of Ondaros", 1, 11);
    let far = token(&mut state, "Foot Soldier", 1, 18);
    cast_minion(&mut state, "Lacuna Entity", 6);
    let choices = genesis_targets(&state);
    assert_eq!(choices.len(), 2);
    assert!(choices.contains(&target_unit(weak)) && choices.contains(&target_unit(other)));
    for invalid in [DECLINE, target_unit(equal), target_unit(far)] {
        assert!(apply(&mut state, 0, invalid).is_err());
    }
    let mut warded = state.clone();
    grant_ward(&mut warded, weak);
    apply(&mut warded, 0, target_unit(weak)).unwrap();
    let blocked = unit(&warded, weak);
    assert_eq!((blocked.sq, blocked.region, blocked.ward), (7, Region::Underwater, false));

    let mut stale = state.clone();
    unit_mut(&mut stale, other).sq = 18;
    assert!(apply(&mut stale, 0, target_unit(other)).is_err());
    apply(&mut state, 0, target_unit(weak)).unwrap();
    let moved = unit(&state, weak);
    assert_eq!((moved.sq, moved.region, moved.damage), (6, Region::Surface, 0));
}

#[test]
fn clamor_of_harpies_teleports_a_weaker_minion_and_may_strike_it() {
    let mut state = realm();
    let weak = token(&mut state, "Foot Soldier", 1, 18);
    let equal = token(&mut state, "Hellhounds", 1, 13);
    let harpies = cast_minion(&mut state, "Clamor of Harpies", 6);
    let here = Loc { sq: 6, region: Region::Surface };
    let choices = genesis_targets(&state);
    let strike = Action::ChooseGenesisTarget { id: Some(weak), at: Some(here) };
    assert!(choices.contains(&target_unit(weak)) && choices.contains(&strike));
    assert!(!choices.contains(&target_unit(equal)), "only weaker minions");
    assert!(!choices.contains(&DECLINE));

    let mut no_strike = state.clone();
    apply(&mut no_strike, 0, target_unit(weak)).unwrap();
    assert_eq!((unit(&no_strike, weak).sq, unit(&no_strike, weak).damage), (6, 0));

    apply(&mut state, 0, strike).unwrap();
    settle(&mut state);
    assert!(!alive(&state, weak));
    assert_eq!(unit(&state, harpies).damage, 0);
}

#[test]
fn gloam_toads_tap_to_drag_in_an_adjacent_unit_and_may_strike_it() {
    let mut state = realm();
    let fresh = summon_token_at(&mut state, "Gloam Toads", 0, 11, Region::Surface).unwrap();
    assert!(!offers_ability(&state, fresh), "summoning sickness blocks the tap cost");
    let toads = token(&mut state, "Gloam Toads", 0, 6);
    let enemy = token(&mut state, "Amazon Warriors", 1, 7);
    let diagonal = token(&mut state, "Foot Soldier", 1, 12);
    let drag = |strike: bool| Action::ActivateAbility {
        source_id: toads,
        ability: Activation::Printed {
            slot: 0,
            target_sq: strike.then_some(6),
            target_unit: Some(enemy),
        },
    };
    let offered = actions(&state, 0);
    assert!(offered.contains(&drag(true)) && offered.contains(&drag(false)));
    assert!(activate(&mut state.clone(), toads, Some(diagonal)).is_err());

    let mut no_strike = state.clone();
    apply(&mut no_strike, 0, drag(false)).unwrap();
    assert_eq!((unit(&no_strike, enemy).sq, unit(&no_strike, enemy).damage), (6, 0));
    assert!(unit(&no_strike, toads).tapped);

    apply(&mut state, 0, drag(true)).unwrap();
    settle(&mut state);
    assert!(!alive(&state, enemy));
    assert!(!offers_ability(&state, toads), "tapped");
}
