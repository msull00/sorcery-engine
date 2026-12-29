use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{observation::observe_for_policy};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, DamagePrevention, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

const DECLINE: Action = Action::ChoosePlacement { placement: None };

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        spellbook: vec![card("Zap!"); 12],
        atlas: vec![card("Valley"); 12],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()], 23, 0, GameFormat::Constructed,     );
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card(if sq < 2 { "Spire" } else { "Valley" }), 1, sq as u8));
    }
    state.sites[0].as_mut().unwrap().controller = 0;
    state.sites[1].as_mut().unwrap().controller = 0;
    for sq in [2, 3, 4, 5, 9, 10, 13, 14, 15, 16] {
        state.sites[sq].as_mut().unwrap().controller = 0;
    }
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].sq = 0;
    let other = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[other].sq = 19;
    state
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, action: Action) -> Vec<TraceHit> {
    let player = state.action_player();
    let offered = expand_actions_with(state, player, registry);
    assert!(offered.contains(&action), "{action:?} among {offered:?}");
    let mut trace = vec![];
    apply_action_with::<true, _>(state, player, action, registry, &mut trace).unwrap();
    trace
}

fn cast_star(state: &mut GameState, registry: &StaticScriptRegistry) -> u16 {
    state.players[0].hand = vec![card("Falling Star")];
    act(state, registry, Action::CastAura { hand_idx: 0, anchor_sq: 6 });
    state.auras.last().unwrap().id
}

fn counters(state: &GameState, registry: &StaticScriptRegistry, aura: u16) -> Option<u8> {
    observe_for_policy(state, 0.try_into().unwrap(), registry)
        .auras.iter().find(|source| source.id == aura)
        .and_then(|source| source.turn_counters)
}

fn reach_third_end(state: &mut GameState, registry: &StaticScriptRegistry, aura: u16) {
    for count in 1..=2 {
        act(state, registry, Action::EndTurn);
        assert_eq!(counters(state, registry, aura), Some(count));
        assert_eq!(state.active_player, 1);
        act(state, registry, Action::DrawChoice { deck: DeckChoice::Spellbook });
        act(state, registry, Action::EndTurn);
        assert_eq!(counters(state, registry, aura), Some(count));
        act(state, registry, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
}

fn spawn(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, player, sq, region).unwrap()
}

fn summon_at(anchor_sq: u8) -> Action {
    Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx: 0, sq: anchor_sq }) }
}

#[test]
fn falling_star_takes_critical_strike() {
    for critical in [false, true] {
        let registry = StaticScriptRegistry::build();
        let mut state = realm();
        let aura = cast_star(&mut state, &registry);
        reach_third_end(&mut state, &registry, aura);
        let targets = [0, 1].map(|_| spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface));
        for target in targets {
            let index = state.unit_index(target).unwrap();
            state.units[index].power_mod = 1;
        }
        if critical {
            state.players[0].hand = vec![card("Critical Strike")];
            for site in state.sites.iter_mut().flatten().filter(|site| site.controller == 0) {
                site.temporary_affinity.fire = 2;
            }
            let cast = expand_actions_with(&state, 0, &registry).into_iter()
                .find(|action| matches!(action, Action::CastMagic { .. })).expect("Critical Strike");
            act(&mut state, &registry, cast);
        }
        state.players[0].hand = vec![card("Apprentice Wizard")];
        act(&mut state, &registry, Action::EndTurn);
        act(&mut state, &registry, summon_at(6));
        for target in targets {
            assert_eq!(state.unit_index(target).is_none(), critical, "a 2-power minion dies only to Critical Strike");
        }
    }
}

#[test]
fn falling_star_waits_for_genesis_and_all_damage_prevention() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    state.players[0].hand = vec![card("Chains of Prometheus")];
    act(&mut state, &registry, Action::CastArtifact { hand_idx: 0, sq: 5, region: Region::Surface });
    let strongest = [0, 1].map(|sq| spawn(&mut state, "Hellhounds", 0, sq, Region::Surface));
    let target = spawn(&mut state, "Tufted Turtles", 1, 6, Region::Surface);
    let target_index = state.unit_index(target).unwrap();
    state.units[target_index].ward = true;
    let soldier = spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let below = spawn(&mut state, "Hounds of Ondaros", 1, 6, Region::Underground);
    let elsewhere = spawn(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Apprentice Wizard"), card("Zap!")];
    let mana = state.available_mana(0);

    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(counters(&state, &registry, aura), Some(3));
    #[cfg(feature = "ecs-replay")]
    {
        let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
        let summon = &snapshot["aura_expiry"]["Summon"];
        assert_eq!(summon["aura"], aura);
        assert_eq!(summon["program"]["candidates"]["minions"], true);
        assert_eq!(summon["program"]["strike"]["other"], true);
        assert_eq!(snapshot["aura_turn_counters"][0][1], 3);
    }
    let visible = observe_for_policy(&state, 0.try_into().unwrap(), &registry);
    let opponent = observe_for_policy(&state, 1.try_into().unwrap(), &registry);
    assert!(visible.visible_choices.contains(&summon_at(6)));
    assert!(opponent.visible_choices.is_empty());
    assert!(apply_action_with::<false, _>(&mut state, 1, summon_at(6), &registry, &mut vec![]).is_err());
    assert!(apply_action_with::<false, _>(&mut state, 0, summon_at(8), &registry, &mut vec![]).is_err());

    let trace = act(&mut state, &registry, summon_at(6));
    assert!(trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis && hit.card == card("Apprentice Wizard")));
    assert!(!trace.iter().any(|hit| hit.hook_kind == HookKind::Cast && hit.card == card("Apprentice Wizard")));
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(state.units[state.unit_index(soldier).unwrap()].damage, 0);
    assert_eq!(counters(&state, &registry, aura), Some(3));
    act(&mut state, &registry, Action::ChooseUnit { unit_id: strongest[0] });
    assert_eq!(state.action_player(), 1);
    assert_eq!(state.units[state.unit_index(soldier).unwrap()].damage, 0);
    assert_eq!(counters(&state, &registry, aura), Some(3));
    act(&mut state, &registry, Action::ChooseDamagePrevention { unit_id: target, effect: DamagePrevention::Ward });
    assert!(state.unit_index(soldier).is_none());
    assert!(state.unit_index(below).is_some());
    assert!(state.unit_index(elsewhere).is_some());
    let turtle = &state.units[state.unit_index(target).unwrap()];
    assert!(!turtle.ward);
    assert_eq!(turtle.damage, 0);
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert_eq!(state.active_player, 1);
}

#[test]
fn falling_star_oversized_summon_selects_one_site_and_waits_for_the_death_wave() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    state.players[0].hand = vec![card("Mountain Giant")];
    let first = spawn(&mut state, "Muddy Pigs", 1, 6, Region::Surface);
    let second = spawn(&mut state, "Muddy Pigs", 1, 6, Region::Surface);
    let neighbor = spawn(&mut state, "Muddy Pigs", 1, 11, Region::Surface);
    let outside = spawn(&mut state, "Muddy Pigs", 1, 5, Region::Surface);
    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(state.pending_choice_source(0, DECLINE), Some(card("Falling Star")));
    // Anchor 5 is outside the aura but the Giant covers affected sites 6 and 11.
    act(&mut state, &registry, summon_at(5));
    let strike = Action::ChooseSquare { sq: Some(6) };
    assert_eq!(state.pending_choice_source(0, strike), Some(card("Falling Star")));
    assert_eq!(expand_actions_with(&state, 0, &registry), [strike, Action::ChooseSquare { sq: Some(11) }]);
    #[cfg(feature = "ecs-replay")]
    {
        let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
        assert_eq!(snapshot["aura_expiry"]["Strike"]["landing"]["aura"], aura);
    }
    assert!(apply_action_with::<false, _>(
        &mut state, 0, Action::ChooseSquare { sq: Some(5) }, &registry, &mut vec![],
    ).is_err());
    act(&mut state, &registry, strike);
    let offers = expand_actions_with(&state, 1, &registry);
    for id in [first, second] {
        assert!(offers.contains(&Action::OrderDeathrite { unit_id: id }));
        assert_eq!(state.units[state.unit_index(id).unwrap()].damage, 8);
    }
    for id in [neighbor, outside] {
        assert_eq!(state.units[state.unit_index(id).unwrap()].damage, 0);
    }
    assert_eq!(counters(&state, &registry, aura), Some(3));
    assert_eq!(state.action_player(), 1);
    act(&mut state, &registry, Action::OrderDeathrite { unit_id: second });
    assert!(state.unit_index(first).is_none());
    assert!(state.unit_index(second).is_none());
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert_eq!(state.active_player, 1);
}

#[test]
fn falling_star_dispels_after_declining_or_when_no_summon_is_possible() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    let mut unavailable = state.clone();
    unavailable.players[0].hand = vec![card("Pond"), card("Zap!")];
    act(&mut unavailable, &registry, Action::EndTurn);
    assert!(unavailable.auras.is_empty());
    assert_eq!(unavailable.active_player, 1);
    assert_eq!(unavailable.players[0].cemetery.as_slice(), [card("Falling Star")]);
    state.players[0].hand = vec![card("Bosk Troll")];
    act(&mut state, &registry, Action::EndTurn);
    assert_eq!(counters(&state, &registry, aura), Some(3));
    act(&mut state, &registry, DECLINE);
    assert!(state.auras.is_empty());
    assert_eq!(state.active_player, 1);
    assert_eq!(state.players[0].hand, [card("Bosk Troll")]);
}

#[test]
fn falling_star_mimic_can_transform_remotely_without_striking_the_declared_landing() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    state.players[0].hand = vec![card("Alabaster Box")];
    act(&mut state, &registry, Action::CastArtifact { hand_idx: 0, sq: 3, region: Region::Surface });
    let artifact = state.artifacts.last().unwrap().id;
    let primary = spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let remote = spawn(&mut state, "Foot Soldier", 1, 3, Region::Surface);
    state.players[0].hand = vec![card("Mimic")];
    act(&mut state, &registry, Action::EndTurn);
    act(&mut state, &registry, summon_at(6));
    assert_eq!(counters(&state, &registry, aura), Some(3));
    act(&mut state, &registry, Action::ChooseArtifact { artifact_id: Some(artifact) });
    let mimic = &state.units[state.unit_index(artifact).unwrap()];
    assert_eq!(mimic.card, card("Mimic"));
    assert_eq!(mimic.sq, 3);
    assert!(state.unit_index(primary).is_some());
    assert!(state.unit_index(remote).is_some());
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert_eq!(state.players[0].banished, [card("Alabaster Box")]);
}

#[test]
fn falling_star_simulacrum_uses_copied_genesis_and_strikes_from_the_declared_landing() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    let source = spawn(&mut state, "Apprentice Wizard", 0, 11, Region::Surface);
    let victim = spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let simulacrum = card("Selfsame Simulacrum");
    state.players[0].hand = vec![simulacrum];
    act(&mut state, &registry, Action::EndTurn);
    act(&mut state, &registry, summon_at(6));
    assert_eq!(counters(&state, &registry, aura), Some(3));
    assert!(state.units.iter().all(|unit| unit.physical_card() != simulacrum));
    let trace = act(&mut state, &registry, Action::ChooseEntity { entity_id: Some(source) });
    assert!(trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis && hit.card == card("Apprentice Wizard")));
    assert!(!trace.iter().any(|hit| hit.hook_kind == HookKind::Cast));
    assert!(state.unit_index(victim).is_none());
    let copy = state.units.iter().find(|unit| unit.physical_card() == simulacrum).unwrap();
    assert_eq!((copy.card, copy.sq), (card("Apprentice Wizard"), 6));
    assert_eq!(state.players[0].hand, [card("Zap!")]);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert!(!state.has_pending_response());
}

#[test]
fn falling_star_simulacrum_places_the_copied_aura_then_settles_without_a_strike() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let star = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, star);
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].card = card("Enchantress");
    state.units[avatar].sq = 0;
    for sq in [2, 3] {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let physical = card("Selfsame Simulacrum");
    let abundance = card("Abundance");
    state.players[0].hand = vec![abundance, card("Toolbox"), physical];
    act(&mut state, &registry, Action::CastAura { hand_idx: 0, anchor_sq: 5 });
    if state.has_pending_response() {
        act(&mut state, &registry, Action::AnimateAura { aura_id: None });
    }
    let source = state.auras.iter().find(|aura| aura.card == abundance).unwrap().id;
    act(&mut state, &registry, Action::CastArtifact { hand_idx: 0, sq: 3, region: Region::Surface });
    act(&mut state, &registry, Action::AnimateAura { aura_id: Some(source) });
    let witness = spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    act(&mut state, &registry, Action::EndTurn);
    act(&mut state, &registry, summon_at(6));
    act(&mut state, &registry, Action::ChooseEntity { entity_id: Some(source) });
    assert_eq!(counters(&state, &registry, star), Some(3));
    let place = |anchor_sq| Action::PlaceAuraCopy { anchor_sq };
    assert_eq!(expand_actions_with(&state, 0, &registry), [0, 1, 5, 6].map(place));
    assert!(apply_action_with::<false, _>(&mut state, 0, place(7), &registry, &mut vec![]).is_err());
    act(&mut state, &registry, place(6));
    assert!(state.unit_index(witness).is_some());
    assert_eq!(state.auras.len(), 2);
    assert!(state.auras.iter().any(|aura| aura.id == source));
    let copy = state.auras.iter().find(|aura| aura.copied_from == Some(physical)).unwrap();
    assert_eq!((copy.card, copy.controller, copy.animation), (abundance, 0, None));
    assert_eq!(copy.sq_mask, (1 << 6) | (1 << 7) | (1 << 11) | (1 << 12));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert!(!state.has_pending_response());
}

#[test]
fn falling_star_genesis_deck_out_cancels_the_strikes_and_finalizes_the_aura() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    let witness = spawn(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    state.players[0].hand = vec![card("Apprentice Wizard")];
    state.players[0].spellbook.clear();
    act(&mut state, &registry, Action::EndTurn);
    let trace = act(&mut state, &registry, summon_at(6));
    assert!(trace.iter().any(|hit| hit.hook_kind == HookKind::Genesis && hit.card == card("Apprentice Wizard")));
    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.winner, Some(1));
    assert_eq!(state.units[state.unit_index(witness).unwrap()].damage, 0);
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Falling Star")]);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
}

#[test]
fn falling_star_heals_for_a_vampires_unprevented_scripted_strike_damage() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let aura = cast_star(&mut state, &registry);
    reach_third_end(&mut state, &registry, aura);
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].life = 10;
    let warded = spawn(&mut state, "Tufted Turtles", 1, 6, Region::Surface);
    let slot = state.unit_index(warded).unwrap();
    state.units[slot].ward = true;
    let exposed = spawn(&mut state, "Bosk Troll", 1, 6, Region::Surface);
    state.players[0].hand = vec![card("Daperyll Vampire")];

    act(&mut state, &registry, Action::EndTurn);
    act(&mut state, &registry, summon_at(6));
    assert_eq!(state.avatar_of(0).unwrap().life, 10);
    act(&mut state, &registry, Action::ChooseDamagePrevention {
        unit_id: warded,
        effect: DamagePrevention::Ward,
    });
    assert_eq!(state.avatar_of(0).unwrap().life, 14);
    assert!(state.unit_index(exposed).is_none());
    assert!(state.unit_index(warded).is_some());
}
