use sorcery_engine::engine::Placement;
use sorcery_engine::engine::PreventionKind;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{observation::observe_for_policy};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, DamagePrevention, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

/// Golden Dawn: deal each card to the first site offered.
fn deal<R: sorcery_engine::effects::ScriptRegistry>(state: &mut GameState, registry: &R) -> Vec<sorcery_engine::effects::TraceHit> {
    let mut trace = vec![];
    while let Some(site) = sorcery_engine::actions::expand_actions_with(state, 0, registry)
        .into_iter().find(|action| matches!(action, Action::ChooseSquare { .. }))
    {
        sorcery_engine::engine::apply_action_with::<true, _>(state, 0, site, registry, &mut trace).unwrap();
    }
    trace
}

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatar: &str) -> GameState {
    let deck = || DeckSpec {
        avatar: card(avatar),
        spellbook: vec![card("Bosk Troll"); 8],
        atlas: vec![card("Valley"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = match sq {
            0 | 1 => "Spire",
            2 | 3 => "Pond",
            _ => "Valley",
        };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    for (player, sq) in [(0, 0), (1, 19)] {
        let index = state
            .unit_index(state.players[player].avatar_unit_id)
            .unwrap();
        state.units[index].sq = sq;
    }
    state
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, action: Action) -> Vec<TraceHit> {
    let player = state.action_player();
    let offers = expand_actions_with(state, player, registry);
    assert!(offers.contains(&action), "{action:?} among {offers:?}");
    let mut trace = vec![];
    apply_action_with::<true, _>(state, player, action, registry, &mut trace).unwrap();
    trace
}

fn cast_aura(
    state: &mut GameState,
    registry: &StaticScriptRegistry,
    name: &str,
    anchor: u8,
) -> u16 {
    state.players[0].hand = vec![card(name)];
    act(
        state,
        registry,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: anchor,
        },
    );
    state.auras.last().unwrap().id
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn spawn(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, player, sq, region).unwrap()
}

fn counters(state: &GameState, registry: &StaticScriptRegistry, id: u16) -> Option<u8> {
    observe_for_policy(state, 0.try_into().unwrap(), registry)
        .auras
        .iter()
        .find(|aura| aura.id == id)
        .unwrap()
        .turn_counters
}

fn start_main(state: &mut GameState, registry: &StaticScriptRegistry) {
    act(
        state,
        registry,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
}

fn opponent_turn(state: &mut GameState, registry: &StaticScriptRegistry) {
    assert_eq!(state.active_player, 1);
    start_main(state, registry);
    act(state, registry, Action::EndTurn);
    assert_eq!(state.active_player, 0);
    start_main(state, registry);
}

#[test]
fn invasion_checks_enemy_control_and_every_occupied_portion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
    for sq in [6, 7, 9, 12] {
        state.sites[sq].as_mut().unwrap().controller = 1;
    }
    spawn(&mut state, "Hounds of Ondaros", 1, 6, Region::Underground);
    spawn(&mut state, "Mountain Giant", 0, 11, Region::Surface);
    let id = cast_aura(&mut state, &registry, "Invasion", 6);
    let token = card("Foot Soldier");
    assert!(state.units.iter().all(|unit| unit.card != token));
    act(&mut state, &registry, Action::EndTurn);
    let soldiers: Vec<_> = state.units.iter().filter(|unit| unit.card == token)
        .map(|unit| (unit.sq, unit.region, unit.owner, unit.controller, unit.tapped))
        .collect();
    assert_eq!(soldiers, [(7, Region::Surface, 0, 0, false)]);
    assert_eq!(state.sites[7].unwrap().owner, 0);
    assert_eq!(state.sites[7].unwrap().controller, 1);
    assert_eq!(counters(&state, &registry, id), Some(1));
    opponent_turn(&mut state, &registry);
    assert_eq!(counters(&state, &registry, id), Some(1));
    assert_eq!(state.units.iter().filter(|unit| unit.card == token).count(), 1);
}

#[test]
fn invasion_places_its_batch_before_arrivals_and_expires_after_third_settlement() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 1, 6));
    state.sites[7].as_mut().unwrap().controller = 1;
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].life = 10;
    for sq in [5, 10] {
        let bearer = spawn(&mut state, "Bosk Troll", 0, sq, Region::Surface);
        state.players[0].hand = vec![card("Alabaster Box")];
        act(&mut state, &registry, Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer });
    }
    let id = cast_aura(&mut state, &registry, "Invasion", 6);
    let token = card("Foot Soldier");
    let mut survivor_id = None;
    for turn in 1..=3 {
        act(&mut state, &registry, Action::EndTurn);
        let offered = expand_actions_with(&state, 0, &registry);
        assert_eq!(offered.len(), 2);
        let Action::OrderArtifactDeathTrigger { victim_id, .. } = offered[0] else {
            panic!("expected Alabaster Box to trigger during arrival");
        };
        assert!(offered.iter().all(|action| matches!(action,
            Action::OrderArtifactDeathTrigger { victim_id: victim, .. } if *victim == victim_id
        )));
        let survivor = state.units.iter().find(|unit| unit.card == token && unit.sq == 7).unwrap();
        assert_eq!(*survivor_id.get_or_insert(survivor.id), survivor.id);
        assert_eq!(counters(&state, &registry, id), (turn > 1).then_some(turn - 1));
        act(&mut state, &registry, offered[0]);
        assert!(state.unit_index(victim_id).is_none());
        assert_eq!(state.avatar_of(0).unwrap().life, i16::from(10 + turn * 2));
        if turn < 3 {
            assert_eq!(counters(&state, &registry, id), Some(turn));
            opponent_turn(&mut state, &registry);
        }
    }
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Invasion")]);
    assert_eq!(state.units.iter().filter(|unit| unit.card == token).count(), 1);
}

#[test]
fn thunderstorm_waits_for_random_prevention_and_death_before_its_step() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[7] = None;
    state.players[0].hand = vec![card("Kythera Mechanism")];
    let avatar = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: avatar,
        },
    );
    let turtle = spawn(&mut state, "Tufted Turtles", 1, 11, Region::Surface);
    let pigs = spawn(&mut state, "Muddy Pigs", 0, 12, Region::Surface);
    let below = spawn(&mut state, "Hounds of Ondaros", 1, 6, Region::Underground);
    let far = spawn(&mut state, "Bosk Troll", 1, 9, Region::Surface);
    let turtle_index = state.unit_index(turtle).unwrap();
    state.units[turtle_index].ward = true;
    let id = cast_aura(&mut state, &registry, "Thunderstorm", 6);
    assert_eq!(unit(&state, turtle).damage, 0);
    assert_eq!(unit(&state, far).damage, 0);
    let seed = state.seed;
    act(&mut state, &registry, Action::EndTurn);
    let choose = |outcome| Action::ChooseRandomOutcome { outcome };
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [choose(turtle), choose(pigs)]
    );
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    assert_eq!(state.seed, seed);
    let decline = Action::ChooseStep { dest: None };
    assert_eq!(state.pending_choice_source(0, decline), None, "random selection still pending");
    let mut surviving = state.clone();
    let slot = surviving.unit_index(pigs).unwrap();
    surviving.units[slot].power_mod = 8;
    act(&mut surviving, &registry, choose(pigs));
    assert_eq!(unit(&surviving, pigs).damage, 3);
    assert!(expand_actions_with(&surviving, 0, &registry)
        .contains(&Action::ChooseStep { dest: None }));

    assert_eq!(surviving.pending_choice_source(0, decline), Some(card("Thunderstorm")));
    assert_eq!(surviving.pending_choice_source(1, decline), None);
    act(&mut surviving, &registry, decline);
    assert_eq!(surviving.pending_choice_source(0, decline), None, "already answered");

    let mut death = state.clone();
    let trace = act(&mut death, &registry, choose(pigs));
    assert!(
        trace.iter().any(|hit| {
            hit.card == card("Muddy Pigs") && hit.hook_kind == HookKind::Deathrite
        })
    );
    assert!(death.unit_index(pigs).is_none());
    assert!(
        expand_actions_with(&death, 0, &registry)
            .contains(&Action::ChooseStep { dest: None })
    );

    act(&mut state, &registry, choose(turtle));
    let prevention = [DamagePrevention::Spend(PreventionKind::Printed), DamagePrevention::Ward].map(|effect| {
        Action::ChooseDamagePrevention {
            unit_id: turtle,
            effect,
        }
    });
    let offered = expand_actions_with(&state, 1, &registry);
    assert_eq!(offered.len(), 2);
    assert!(prevention.iter().all(|option| offered.contains(option)));
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    act(&mut state, &registry, prevention[1]);
    assert!(!unit(&state, turtle).ward);
    assert_eq!(unit(&state, turtle).damage, 0);
    assert_eq!(unit(&state, below).damage, 0);
    assert_eq!(counters(&state, &registry, id), None);
    #[cfg(feature = "ecs-replay")]
    {
        let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
        assert_eq!(snapshot["end_triggers"]["aura"]["Step"], id);
        assert!(snapshot.get("aura_turn_counters").is_none());
    }
    let bypass = Action::ChooseStep {
        dest: Some(Loc {
            sq: 8,
            region: Region::Surface,
        }),
    };
    assert!(
        apply_action_with::<false, _>(&mut state, 0, bypass, &registry, &mut vec![]).is_err()
    );
    let step = Action::ChooseStep {
        dest: Some(Loc {
            sq: 7,
            region: Region::Void,
        }),
    };
    assert!(
        apply_action_with::<false, _>(&mut state, 1, step, &registry, &mut vec![]).is_err()
    );
    act(&mut state, &registry, step);
    assert_eq!(state.auras[0].id, id);
    assert_eq!(state.auras[0].sq_mask, bit(7) | bit(8) | bit(12) | bit(13));
    assert_eq!(counters(&state, &registry, id), Some(1));
    #[cfg(feature = "ecs-replay")]
    {
        let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
        assert_eq!(snapshot["aura_turn_counters"][0][0], id);
        assert_eq!(snapshot["aura_turn_counters"][0][1], 1);
    }
    assert_eq!(state.active_player, 1);
}

#[test]
fn thunderstorm_expires_on_its_third_controller_end_even_without_any_hit() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let id = cast_aura(&mut state, &registry, "Thunderstorm", 6);
    let seed = state.seed;
    for turn in 1..=3 {
        act(&mut state, &registry, Action::EndTurn);
        let before = (turn > 1).then_some(turn - 1);
        assert_eq!(counters(&state, &registry, id), before);
        act(&mut state, &registry, Action::ChooseStep { dest: None });
        if turn < 3 {
            assert_eq!(counters(&state, &registry, id), Some(turn));
            opponent_turn(&mut state, &registry);
            assert_eq!(counters(&state, &registry, id), Some(turn));
        }
    }
    assert_eq!(state.seed, seed);
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Thunderstorm")]);
}

#[test]
fn entangle_terrain_reaches_below_affected_sites_and_ends_with_its_third_counter() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[12] = None;
    let surface = spawn(&mut state, "Hounds of Ondaros", 0, 7, Region::Surface);
    let below = spawn(&mut state, "Hounds of Ondaros", 1, 6, Region::Underground);
    let in_void = spawn(&mut state, "Hounds of Ondaros", 0, 12, Region::Void);
    let id = cast_aura(&mut state, &registry, "Entangle Terrain", 6);
    for victim in [surface, below] {
        let keywords = state.unit_keywords(unit(&state, victim));
        assert!(!keywords.has(Keywords::AIRBORNE));
        assert!(keywords.has(Keywords::IMMOBILE));
    }
    assert!(
        state
            .unit_keywords(unit(&state, in_void))
            .has(Keywords::AIRBORNE)
    );
    assert!(
        !state
            .unit_keywords(unit(&state, in_void))
            .has(Keywords::IMMOBILE)
    );
    for turn in 1..=3 {
        act(&mut state, &registry, Action::EndTurn);
        if turn < 3 {
            assert_eq!(counters(&state, &registry, id), Some(turn));
            opponent_turn(&mut state, &registry);
        }
    }
    for victim in [surface, below] {
        let keywords = state.unit_keywords(unit(&state, victim));
        assert!(keywords.has(Keywords::AIRBORNE));
        assert!(!keywords.has(Keywords::IMMOBILE));
    }
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        [card("Entangle Terrain")]
    );
}

/// "If none remain": the locations count, not whether an animated Wildfire can move there.
#[test]
fn an_animated_wildfire_that_cannot_move_stays() {
    let registry = StaticScriptRegistry::build();
    for held in [true, false] {
        let mut state = realm("Enchantress");
        state.sites[19] = Some(Site::played(card("Bonfire"), 0, 19));
        let id = cast_aura(&mut state, &registry, "Wildfire", 6);
        cast_aura(&mut state, &registry, "Entangle Terrain", if held { 6 } else { 13 });
        act(&mut state, &registry, Action::AnimateAura { aura_id: Some(id) });
        act(&mut state, &registry, Action::EndTurn);
        act(&mut state, &registry, Action::OrderEndTrigger { source_id: id });
        let steps = expand_actions_with(&state, state.action_player(), &registry)
            .into_iter()
            .filter(|action| matches!(action, Action::ChooseStep { .. }))
            .count();
        assert_eq!(steps, if held { 0 } else { 4 });
        assert!(state.unit_index(id).is_some());
    }
}

#[test]
fn an_animated_aura_skips_its_counter_while_silenced() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Enchantress");
    spawn(&mut state, "Sisters of Silence", 1, 5, Region::Surface);
    let id = cast_aura(&mut state, &registry, "Entangle Terrain", 6);
    let avatar = state.players[0].avatar_unit_id;
    state.players[0].hand = vec![card("Kythera Mechanism")];
    act(
        &mut state,
        &registry,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: avatar,
        },
    );
    act(
        &mut state,
        &registry,
        Action::AnimateAura { aura_id: Some(id) },
    );
    assert!(unit(&state, id).silenced);

    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(counters(&state, &registry, id), None);
    opponent_turn(&mut state, &registry);
    assert!(state.unit_index(id).is_none());
    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(counters(&state, &registry, id), Some(1));
}

#[test]
fn invasion_owner_orders_site_triggers_before_each_deathrite_wave() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 1, 6));
    state.sites[7] = Some(Site::played(card("Briar Patch"), 1, 7));
    for sq in [1, 2] {
        let bearer = spawn(&mut state, "Bosk Troll", 0, sq, Region::Surface);
        state.players[0].hand = vec![card("Alabaster Box")];
        act(&mut state, &registry, Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer });
    }
    let aura = cast_aura(&mut state, &registry, "Invasion", 6);
    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(state.action_player(), 1);
    let tokens = [6, 7].map(|sq| state.units.iter().find(|u| u.sq == sq).unwrap().id);
    let orders = [6, 7].map(|sq| Action::OrderSummonSite {
        unit_id: tokens[usize::from(sq - 6)], sq, granted: false,
    });
    assert_eq!(expand_actions_with(&state, 1, &registry), orders);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    let mut trace = Vec::new();
    assert!(apply_action_with::<true, _>(&mut state, 0, orders[0], &registry, &mut trace).is_err());
    assert_eq!(expand_actions_with(&state, 1, &registry), orders);

    for first in [0, 1] {
        let mut branch = state.clone();
        act(&mut branch, &registry, orders[first]);
        let first_death = tokens[first];
        let death_orders = expand_actions_with(&branch, 0, &registry);
        assert_eq!(death_orders.len(), 2);
        assert!(death_orders.iter().all(|order| matches!(
            order, Action::OrderArtifactDeathTrigger { victim_id, .. } if *victim_id == first_death
        )));
        assert!(branch.unit_index(tokens[1 - first]).is_some());
        assert_eq!(counters(&branch, &registry, aura), None);
        act(&mut branch, &registry, death_orders[0]);
        assert!(branch.unit_index(first_death).is_none());
        let next_death = tokens[1 - first];
        let next_orders = expand_actions_with(&branch, 0, &registry);
        assert_eq!(next_orders.len(), 2);
        assert!(next_orders.iter().all(|order| matches!(
            order, Action::OrderArtifactDeathTrigger { victim_id, .. } if *victim_id == next_death
        )));
        act(&mut branch, &registry, next_orders[0]);
        assert!(branch.unit_index(next_death).is_none());
        assert_eq!(counters(&branch, &registry, aura), Some(1));
    }
}

#[test]
fn golden_dawn_orders_nonactive_site_triggers_before_active_genesis() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[0] = Some(Site::played(card("Bottomless Pit"), 1, 0));
    state.sites[1] = Some(Site::played(card("Briar Patch"), 1, 1));
    state.sites[2] = Some(Site::played(card("Spire"), 0, 2));
    state.sites[3] = Some(Site::played(card("Spire"), 0, 3));
    state.sites[4] = Some(Site::played(card("Spire"), 0, 4));
    state.players[0].spellbook.clear();
    state.players[0].spellbook.extend([card("Land Surveyor"), card("Apprentice Wizard")]);
    state.players[0].hand = vec![card("Golden Dawn")];
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, &registry, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    deal(&mut state, &registry);
    let ids = [0, 1].map(|sq| state.units.iter().find(|u| !u.is_avatar && u.sq == sq).unwrap().id);
    act(&mut state, &registry, Action::OrderPassiveEntry { unit_id: ids[0] });
    assert_eq!(state.action_player(), 1);
    let site = Action::OrderSummonSite { unit_id: ids[1], sq: 1, granted: false };
    assert!(expand_actions_with(&state, 1, &registry).contains(&site));
    act(&mut state, &registry, site);
    assert_eq!(state.action_player(), 0);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(expand_actions_with(&state, 0, &registry), ids.map(|unit_id| Action::OrderGenesis { unit_id }));
    let trace = act(&mut state, &registry, Action::OrderGenesis { unit_id: ids[0] });
    assert!(!trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis));
    assert!(state.unit_index(ids[0]).is_none());
    assert!(state.unit_index(ids[1]).is_none());
    assert!(state.players[0].cemetery.contains(&card("Golden Dawn")));
    assert_ne!(state.phase, Phase::Over);
}

#[test]
fn apprentice_wizard_orders_its_genesis_against_its_summoning_sites_trigger() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let sq = 6;
    state.sites[sq as usize] = Some(Site::played(card("Bottomless Pit"), 0, sq));
    state.players[0].hand = vec![card("Chains of Prometheus")];
    act(
        &mut state,
        &registry,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 8,
            region: Region::Surface,
        },
    );
    let strongest = [7, 8].map(|sq| spawn(&mut state, "Bosk Troll", 0, sq, Region::Surface));
    state.players[0].hand = vec![card("Apprentice Wizard")];
    let spells = state.players[0].spellbook.len();
    act(
        &mut state,
        &registry,
        Action::CastMinion {
            hand_idx: 0,
            sq,
            region: Region::Surface,
        },
    );

    let unit_id = state
        .units
        .iter()
        .find(|unit| unit.card == card("Apprentice Wizard"))
        .unwrap()
        .id;
    let genesis = Action::OrderGenesis { unit_id };
    let site = Action::OrderSummonSite {
        unit_id,
        sq,
        granted: false,
    };
    assert_eq!(state.action_player(), 0);
    assert_eq!(expand_actions_with(&state, 0, &registry), [genesis, site]);
    assert_eq!(state.players[0].spellbook.len(), spells);

    let mut draw_then_die = state.clone();
    let trace = act(&mut draw_then_die, &registry, genesis);
    assert!(trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis));
    assert_eq!(draw_then_die.players[0].spellbook.len(), spells - 1);
    assert!(draw_then_die.unit_index(unit_id).is_some());
    let options = strongest.map(|unit_id| Action::ChooseUnit { unit_id });
    assert_eq!(expand_actions_with(&draw_then_die, 0, &registry), options);
    act(&mut draw_then_die, &registry, options[0]);
    assert!(draw_then_die.unit_index(unit_id).is_none());
    assert!(draw_then_die.players[0].cemetery.contains(&card("Apprentice Wizard")));

    let trace = act(&mut state, &registry, site);
    assert!(!trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis));
    assert!(state.unit_index(unit_id).is_none());
    assert_eq!(state.players[0].spellbook.len(), spells);
    assert!(state.players[0].cemetery.contains(&card("Apprentice Wizard")));
}

#[test]
fn opposing_summoning_site_trigger_resolves_before_a_single_entrants_genesis() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[0] = Some(Site::played(card("Bottomless Pit"), 1, 0));
    for sq in [1, 2, 3, 4] {
        state.sites[sq as usize] = Some(Site::played(card("Spire"), 0, sq));
    }
    state.players[0].hand = vec![card("Golden Dawn")];
    state.players[0].spellbook.clear();
    state.players[0].spellbook.push(card("Apprentice Wizard"));
    let caster_id = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
    let trace = deal(&mut state, &registry);
    assert!(!trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis));
    assert!(state.players[0].cemetery.contains(&card("Apprentice Wizard")));
    assert!(state.players[0].cemetery.contains(&card("Golden Dawn")));
    assert_ne!(state.phase, Phase::Over);
}

#[test]
fn oversized_summon_orders_site_triggers_from_its_other_occupied_squares() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[7] = Some(Site::played(card("Bottomless Pit"), 1, 7));
    state.sites[11] = Some(Site::played(card("Briar Patch"), 1, 11));
    state.players[0].hand = vec![card("Mountain Giant")];
    let cast = Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface };
    let mut sole = state.clone();
    sole.sites[11] = Some(Site::played(card("Valley"), 0, 11));
    act(&mut sole, &registry, cast);
    assert_eq!(sole.players[0].cemetery.as_slice(), &[card("Mountain Giant")]);
    assert!(!sole.has_pending_response());
    act(&mut state, &registry, cast);
    let unit_id = state.units.iter().find(|u| u.card == card("Mountain Giant")).unwrap().id;
    assert_eq!(state.action_player(), 1);
    let orders = [7, 11].map(|sq| Action::OrderSummonSite { unit_id, sq, granted: false });
    assert_eq!(expand_actions_with(&state, 1, &registry), orders);
    let mut hazard_first = state.clone();
    let trace = act(&mut hazard_first, &registry, orders[1]);
    let sites: Vec<_> = trace.iter().filter(|hit| hit.hook_kind == HookKind::SiteEntry)
        .map(|hit| hit.card).collect();
    assert_eq!(sites, ["Briar Patch", "Bottomless Pit"].map(card));
    let trace = act(&mut state, &registry, orders[0]);
    assert!(trace.iter().all(|hit| hit.card != card("Briar Patch")));
    for branch in [&state, &hazard_first] {
        assert!(branch.unit_index(unit_id).is_none());
        assert_eq!(branch.players[0].cemetery.as_slice(), &[card("Mountain Giant")]);
    }
}

#[test]
fn a_declared_druid_site_trigger_survives_the_granting_sites_move_out_of_range() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Druid");
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].sq = 6;
    state.units[avatar].flipped = true;
    state.sites[7] = None;
    state.players[0].hand = vec![card("Boneyard")];
    let atlas = card("Atlas Wanderers");
    state.players[1].cemetery.push(atlas);

    act(&mut state, &registry, Action::AvatarPlaySite { hand_idx: 0, sq: 7 });
    act(&mut state, &registry, Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) });
    let decline = Action::ChoosePlacement { placement: None };
    if expand_actions_with(&state, state.action_player(), &registry).contains(&decline) {
        act(&mut state, &registry, decline);
    }
    let witness = state.units.iter().find(|unit| unit.card == atlas).unwrap().id;
    assert_eq!(state.units[state.unit_index(witness).unwrap()].damage, 0);
    let trace = act(&mut state, &registry, Action::ChooseSiteGenesisTarget { source_sq: 7, target_sq: 8 });

    assert_eq!(state.sites[8].unwrap().card, card("Boneyard"));
    assert_eq!(state.units[avatar].sq, 6);
    let witness = state.units[state.unit_index(witness).unwrap()];
    assert_eq!(witness.sq, 8);
    assert_eq!(witness.damage, 1);
    assert!(trace.iter().any(|event| event.card == card("Boneyard") && event.hook_kind == HookKind::SiteEntry));
    assert!(!state.has_pending_response());
}

#[test]
fn a_druid_grant_gained_during_genesis_does_not_trigger_for_an_earlier_entrant() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Druid");
    let caster = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[caster].sq = 5;
    let avatar = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[avatar].sq = 1;
    state.units[avatar].flipped = true;
    state.sites[0] = None;
    state.sites[4] = None;
    for (sq, face, owner) in [(1, "Valley", 1), (2, "Spire", 0), (3, "Valley", 1)] {
        let mut site = Site::played(card(face), owner, sq);
        site.entered_at = u32::from(sq) + 20;
        state.sites[sq as usize] = Some(site);
    }
    state.players[0].spellbook = ["Bosk Troll", "Field Laborers", "Atlas Wanderers", "Firebolts"]
        .into_iter().map(card).collect();
    state.players[0].hand = vec![card("Golden Dawn")];
    let caster_id = state.units[caster].id;
    act(&mut state, &registry, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: None,
    });
    deal(&mut state, &registry);
    let atlas = state.units.iter().find(|unit| unit.card == card("Atlas Wanderers")).unwrap().id;
    let witness = state.units.iter().find(|unit| unit.card == card("Field Laborers")).unwrap().id;
    act(&mut state, &registry, Action::OrderPassiveEntry { unit_id: atlas });
    assert_eq!(state.units[avatar].sq, 1);
    assert_eq!(state.units[state.unit_index(witness).unwrap()].damage, 0);
    let trace = act(&mut state, &registry, Action::ChooseSiteGenesisTarget { source_sq: 2, target_sq: 1 });

    assert_eq!(state.units[avatar].sq, 2);
    let witness = state.units[state.unit_index(witness).unwrap()];
    assert_eq!(witness.sq, 3);
    assert_eq!(witness.damage, 0);
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(!state.has_pending_response());
}

#[test]
fn golden_dawn_offers_atlas_wanderers_alongside_another_native_genesis() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    state.sites[1] = Some(Site::played(card("Valley"), 0, 1));
    for sq in 2..5 {
        state.sites[sq] = None;
    }
    state.players[0].spellbook = ["Firebolts", "Apprentice Wizard", "Atlas Wanderers"]
        .into_iter().map(card).collect();
    state.players[0].hand = vec![card("Golden Dawn")];
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, &registry, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: None,
    });
    deal(&mut state, &registry);
    let atlas = state.units.iter().find(|unit| unit.card == card("Atlas Wanderers")).unwrap().id;
    let wizard = state.units.iter().find(|unit| unit.card == card("Apprentice Wizard")).unwrap().id;
    act(&mut state, &registry, Action::OrderPassiveEntry { unit_id: atlas });

    let atlas_first = Action::OrderGenesis { unit_id: atlas };
    let wizard_first = Action::OrderGenesis { unit_id: wizard };
    let offers = expand_actions_with(&state, 0, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&atlas_first) && offers.contains(&wizard_first));
    let trace = act(&mut state, &registry, wizard_first);
    assert!(trace.iter().any(|event| event.card == card("Apprentice Wizard") && event.hook_kind == HookKind::Genesis));
    assert_eq!(state.players[0].hand.as_slice(), &[card("Firebolts")]);
    act(&mut state, &registry, Action::ChooseSiteGenesisTarget { source_sq: 0, target_sq: 1 });
    assert!(state.players[0].cemetery.contains(&card("Golden Dawn")));
    assert!(!state.has_pending_response());
}
