use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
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

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn realm(avatar: &str) -> GameState {
    let deck = |avatar| DeckSpec {
        collection: vec![],
        avatar: card(avatar),
        spellbook: vec![],
        atlas: vec![],
    };
    let mut state = create_game_in_format(
        [deck(avatar), deck("Sorcerer")],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Pond"), u8::from(sq >= 10), sq as u8));
    }
    for (player, sq) in [(0, 5), (1, 19)] {
        let avatar = state.players[player].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = sq;
        state.units[index].region = Region::Surface;
    }
    state
}

fn play(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    apply_action_with::<true, _>(state, player, action, registry, &mut Vec::new()).unwrap();
}

fn choose(artifact_id: Option<u16>) -> Action {
    Action::ChooseArtifact { artifact_id }
}

fn cast_hand() -> Action {
    Action::CastMinion {
        hand_idx: 0,
        sq: 5,
        region: Region::Surface,
    }
}

fn artifact_at(hand_idx: u8, sq: u8) -> Action {
    Action::CastArtifact {
        hand_idx,
        sq,
        region: Region::Surface,
    }
}

#[test]
fn mimic_transforms_an_enemy_carried_artifact_in_place_and_keeps_its_age() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let toolbox = card("Toolbox");
    let mimic = card("Mimic");
    state.active_player = 1;
    state.gain_mana(1, 10);
    state.players[1]
        .hand
        .extend([toolbox, card("Algor Omphalos")]);
    state.players[1].spellbook.push(card("Toolbox"));
    let bearer = state.players[1].avatar_unit_id;
    play(
        &mut state,
        &registry,
        1,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: bearer,
        },
    );
    let old = state.artifacts[0];
    assert_eq!(old.carried_by, Some(bearer));
    let entered = state.turn;
    state.artifacts[0].tapped = true;
    play(&mut state, &registry, 1, artifact_at(0, 19));
    let monument = state.artifacts[1].id;
    state.players[0].atlas.push(card("Pond"));
    play(&mut state, &registry, 1, Action::EndTurn);
    play(
        &mut state,
        &registry,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    );
    state.players[0].hand.insert(0, mimic);
    state.gain_mana(0, 4);

    play(&mut state, &registry, 0, cast_hand());
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [choose(None), choose(Some(old.id))]
    );
    for (player, choice) in [
        (0, choose(Some(monument))),
        (0, choose(Some(u16::MAX))),
        (1, choose(Some(old.id))),
        (0, Action::ChooseEntity { entity_id: None }),
    ] {
        assert!(
            apply_action_with::<false, _>(&mut state, player, choice, &registry, &mut vec![])
                .is_err()
        );
    }
    let next_id = state.next_id;
    let mut decline = state.clone();
    play(&mut decline, &registry, 0, choose(None));
    let normal = decline
        .units
        .iter()
        .find(|unit| unit.card == mimic)
        .unwrap();
    assert_eq!((normal.sq, normal.entered_turn), (5, state.turn));
    assert!(
        decline
            .artifacts
            .iter()
            .any(|artifact| artifact.id == old.id)
    );

    play(&mut state, &registry, 0, choose(Some(old.id)));
    let transformed = state.units[state.unit_index(old.id).unwrap()];
    assert_eq!(
        (transformed.card, transformed.owner, transformed.controller),
        (mimic, 0, 0)
    );
    assert_eq!(
        (transformed.sq, transformed.region, transformed.carried_by),
        (old.sq, old.region, None)
    );
    assert_eq!(transformed.entered_turn, entered);
    assert!(transformed.entered_turn < state.turn);
    assert!(transformed.tapped);
    assert_eq!(state.next_id, next_id);
    assert_eq!(state.players[1].banished.as_slice(), &[toolbox]);
    assert_eq!(state.artifacts.len(), 1);
    assert!(!state.has_pending_response());
}

#[cfg(feature = "ecs-replay")]
#[test]
fn mimic_preserves_same_turn_sickness_and_frame_choices_after_replay() {
    use sorcery_engine::ecs::snapshot::attempt;
    let registry = StaticScriptRegistry::build();
    let [first, replay] = [(); 2].map(|()| {
        let mut state = realm("Sorcerer");
        let toolbox = card("Toolbox");
        state.players[0].hand.extend([toolbox, card("Mimic")]);
        state.gain_mana(0, 8);
        play(&mut state, &registry, 0, artifact_at(0, 6));
        let artifact = state.artifacts[0].id;
        let cast = attempt(&mut state, 0, 0, cast_hand(), &registry);
        assert_eq!(cast["result"]["variant"], "Advanced");
        assert_eq!(cast["boundary"], "waiting");
        assert_eq!(cast["snapshot"]["entry_copy"]["dest"]["sq"], 5);
        let copy = attempt(&mut state, 1, 0, choose(Some(artifact)), &registry);
        assert_eq!(copy["result"]["variant"], "Advanced");
        assert_eq!(copy["boundary"], "action");
        let mimic = state.units[state.unit_index(artifact).unwrap()];
        assert_eq!(mimic.entered_turn, state.turn);
        assert!(!mimic.tapped);
        assert_eq!(state.players[0].banished.as_slice(), &[toolbox]);
        [cast, copy]
    });
    assert_eq!(first, replay);
}

#[test]
fn deathspeaker_mimic_banishes_both_physical_sources_and_leaves_no_copy() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Deathspeaker");
    let toolbox = card("Toolbox");
    let mimic = card("Mimic");
    state.players[0].hand.push(toolbox);
    state.players[1].cemetery.push(mimic);
    state.gain_mana(0, 8);
    play(&mut state, &registry, 0, artifact_at(0, 6));
    let old = state.artifacts[0].id;
    let caster_id = state.players[0].avatar_unit_id;
    play(
        &mut state,
        &registry,
        0,
        Action::CastSpell {
            source: CastSource::BanishForCopy { owner: 1, index: 0 },
            caster_id,
            target: CastTarget::minion(surface(5)),
        },
    );
    play(&mut state, &registry, 0, choose(Some(old)));
    assert!(state.unit_index(old).is_none());
    assert!(state.artifacts.is_empty());
    assert!(
        state
            .players
            .iter()
            .all(|player| player.cemetery.is_empty())
    );
    assert_eq!(state.players[0].banished.as_slice(), &[toolbox]);
    assert_eq!(state.players[1].banished.as_slice(), &[mimic]);
    assert!(!state.has_pending_response());
}

#[test]
fn algor_omphalos_casts_its_held_mimic_which_transforms_a_remote_artifact() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let mimic = card("Mimic");
    let toolbox = card("Toolbox");
    state.players[0].hand.push(card("Algor Omphalos"));
    state.players[0].spellbook.extend([toolbox, mimic]);
    state.players[0].atlas.push(card("Pond"));
    state.players[1].hand.push(toolbox);
    state.players[1].spellbook.push(card("Toolbox"));
    state.gain_mana(0, 8);
    play(&mut state, &registry, 0, artifact_at(0, 5));
    let holder = state.artifacts[0].id;
    play(&mut state, &registry, 0, Action::EndTurn);
    play(
        &mut state,
        &registry,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
    play(&mut state, &registry, 1, artifact_at(0, 19));
    let old = state.artifacts[1].id;
    play(&mut state, &registry, 1, Action::EndTurn);
    play(
        &mut state,
        &registry,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    );
    assert_eq!(state.private_spell_at(holder, 0, 0), Some(mimic));
    play(
        &mut state,
        &registry,
        0,
        Action::CastSpell {
            source: CastSource::Private(0),
            caster_id: holder,
            target: CastTarget::minion(surface(5)),
        },
    );
    assert_eq!(state.private_spell_at(holder, 0, 0), None);
    play(&mut state, &registry, 0, choose(Some(old)));
    let copy = state.units[state.unit_index(old).unwrap()];
    assert_eq!(
        (copy.card, copy.owner, copy.controller, copy.sq),
        (mimic, 0, 0, 19)
    );
    assert_eq!(state.players[1].banished.as_slice(), &[toolbox]);
    assert!(!state.has_pending_response());
}

fn cast_magic(state: &GameState) -> Action {
    Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    }
}

#[test]
fn raise_dead_mimic_claims_a_remote_artifact_without_casting_or_arriving() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let mimic = card("Mimic");
    let toolbox = card("Toolbox");
    state.players[0].hand.extend([toolbox, card("Raise Dead")]);
    state.players[1].cemetery.push(mimic);
    for sq in [0, 1] {
        state.sites[sq as usize] = Some(Site::played(card("Spire"), 0, sq));
    }
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 0, 6));
    state.gain_mana(0, 8);
    play(&mut state, &registry, 0, artifact_at(0, 6));
    let old = state.artifacts[0].id;
    let cast = cast_magic(&state);
    play(&mut state, &registry, 0, cast);
    let mana = state.available_mana(0);
    play(
        &mut state,
        &registry,
        0,
        Action::RaiseMinion { dest: surface(5) },
    );
    assert_eq!(state.players[1].cemetery.as_slice(), &[mimic]);
    let mut decline = state.clone();
    play(&mut decline, &registry, 0, choose(None));
    assert_eq!(decline.artifacts[0].id, old);
    let unit = decline
        .units
        .iter()
        .find(|unit| unit.card == mimic)
        .unwrap();
    assert_eq!((unit.owner, unit.controller, unit.sq), (1, 0, 5));

    play(&mut state, &registry, 0, choose(Some(old)));
    let unit = state.units[state.unit_index(old).unwrap()];
    assert_eq!(
        (unit.card, unit.owner, unit.controller, unit.sq),
        (mimic, 1, 0, 6)
    );
    assert_eq!(state.players[0].banished.as_slice(), &[toolbox]);
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.available_mana(0), mana);
    assert!(!state.has_pending_response());
}

#[test]
fn boneyard_mimics_reserve_distinct_artifacts_before_committing_together() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let mimic = card("Mimic");
    let toolbox = card("Toolbox");
    state.players[0]
        .hand
        .extend([toolbox, toolbox, card("Boneyard")]);
    state.players[0].cemetery.push(mimic);
    state.players[1].cemetery.push(mimic);
    state.sites[8] = None;
    state.gain_mana(0, 8);
    play(&mut state, &registry, 0, artifact_at(0, 6));
    play(&mut state, &registry, 0, artifact_at(0, 7));
    let [first, second] = [state.artifacts[0].id, state.artifacts[1].id];
    play(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite { hand_idx: 0, sq: 8 },
    );
    let select_mimic = Action::ChoosePlacement {
        placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
    };
    play(&mut state, &registry, 1, select_mimic);
    play(&mut state, &registry, 0, select_mimic);
    assert_eq!(state.action_player(), 1);
    play(&mut state, &registry, 1, choose(Some(first)));
    assert_eq!(state.action_player(), 0);
    assert_eq!(state.artifacts.len(), 2);
    assert!(
        state
            .players
            .iter()
            .all(|seat| seat.cemetery.as_slice() == [mimic])
    );
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [choose(None), choose(Some(second))]
    );
    assert!(
        apply_action_with::<false, _>(
            &mut state,
            0,
            choose(Some(first)),
            &registry,
            &mut Vec::new()
        )
        .is_err()
    );
    play(&mut state, &registry, 0, choose(Some(second)));
    for (id, owner, sq) in [(first, 1, 6), (second, 0, 7)] {
        let unit = state.units[state.unit_index(id).unwrap()];
        assert_eq!(
            (unit.card, unit.owner, unit.controller, unit.sq),
            (mimic, owner, owner, sq)
        );
    }
    assert_eq!(state.players[0].banished.as_slice(), &[toolbox, toolbox]);
    assert!(state.players.iter().all(|seat| seat.cemetery.is_empty()));
    assert!(!state.has_pending_response());
}

#[test]
fn golden_dawn_waits_for_mimic_then_resolves_the_normal_entry_batch() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let [mimic, dawn, toolbox, apprentice, laborers] = [
        "Mimic",
        "Golden Dawn",
        "Toolbox",
        "Apprentice Wizard",
        "Field Laborers",
    ]
    .map(card);
    state.players[0].hand.extend([toolbox, dawn]);
    state.players[0].spellbook.extend([
        card("Zap!"),
        card("Blink"),
        card("Lash"),
        laborers,
        apprentice,
        mimic,
    ]);
    for sq in 0..5 {
        state.sites[sq as usize] = Some(Site::played(card("Valley"), 0, sq));
    }
    state.gain_mana(0, 12);
    play(&mut state, &registry, 0, artifact_at(0, 6));
    let old = state.artifacts[0].id;
    let cast = cast_magic(&state);
    play(&mut state, &registry, 0, cast);
    deal(&mut state, &registry);
    assert_eq!(state.units.len(), 2);
    assert!(state.players[0].cemetery.is_empty());
    play(&mut state, &registry, 0, choose(Some(old)));
    let actions = expand_actions_with(&state, 0, &registry);
    assert_eq!(actions.len(), 2);
    assert!(actions.iter().all(
        |action| matches!(action, Action::OrderPassiveEntry { unit_id } if *unit_id != old)
    ));
    assert!(state.players[0].hand.is_empty());
    play(&mut state, &registry, 0, actions[0]);
    let unit = state.units[state.unit_index(old).unwrap()];
    assert_eq!((unit.card, unit.sq), (mimic, 6));
    for (card, sq) in [(apprentice, 1), (laborers, 2)] {
        assert!(
            state
                .units
                .iter()
                .any(|unit| unit.card == card && unit.sq == sq)
        );
    }
    assert_eq!(state.players[0].hand.as_slice(), &[card("Zap!")]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[dawn]);
    assert_eq!(state.players[0].banished.as_slice(), &[toolbox]);
    assert!(!state.has_pending_response());
}

#[test]
fn golden_dawn_declares_two_simulacrum_copies_before_placing_either() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let [simulacrum, dawn, surveyor] = ["Selfsame Simulacrum", "Golden Dawn", "Land Surveyor"].map(card);
    for sq in 0..5 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let source = summon_token_at(&mut state, "Land Surveyor", 0, 5, Region::Surface).unwrap();
    state.players[0].hand = vec![dawn];
    state.players[0].spellbook.extend([card("Zap!"), card("Blink"), card("Lash"), simulacrum, simulacrum]);
    state.players[0].atlas.clear();
    state.players[0].atlas.extend([card("Pond"), card("Spire")]);
    state.gain_mana(0, 12);
    let cast = cast_magic(&state);
    play(&mut state, &registry, 0, cast);
    deal(&mut state, &registry);
    let copy = Action::ChooseEntity { entity_id: Some(source) };
    let decline = Action::ChooseEntity { entity_id: None };
    for _ in 0..2 {
        assert_eq!(expand_actions_with(&state, 0, &registry), [decline, copy]);
        assert!(state.units.iter().all(|unit| unit.physical_card() != simulacrum));
        assert!(state.players[0].cemetery.is_empty());
        play(&mut state, &registry, 0, copy);
    }
    let copies: Vec<_> = state.units.iter().filter(|unit| unit.physical_card() == simulacrum).collect();
    assert_eq!(copies.iter().map(|unit| (unit.card, unit.sq)).collect::<Vec<_>>(), [(surveyor, 0), (surveyor, 1)]);
    let copies = [copies[0].id, copies[1].id];
    assert_eq!(state.players[0].atlas.as_slice(), &[card("Pond"), card("Spire")]);
    play(&mut state, &registry, 0, Action::OrderPassiveEntry { unit_id: copies[1] });
    assert_eq!(expand_actions_with(&state, 0, &registry), copies.map(|unit_id| Action::OrderGenesis { unit_id }));
    play(&mut state, &registry, 0, Action::OrderGenesis { unit_id: copies[0] });
    assert_eq!(state.players[0].hand.as_slice(), &[card("Spire"), card("Pond")]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[dawn]);
    assert!(!state.has_pending_response());
}

#[test]
fn raise_dead_simulacrum_copies_the_nearby_form_and_keeps_its_original_owner() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm("Sorcerer");
    let [simulacrum, raised_form, raise_dead] = ["Selfsame Simulacrum", "Hellhounds", "Raise Dead"].map(card);
    let source = summon_token_at(&mut state, "Hellhounds", 1, 6, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Bosk Troll", 1, 19, Region::Surface).unwrap();
    state.players[0].hand = vec![raise_dead];
    state.players[1].cemetery.push(simulacrum);
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    state.gain_mana(0, 8);
    let cast = cast_magic(&state);
    play(&mut state, &registry, 0, cast);
    let mana = state.available_mana(0);
    play(&mut state, &registry, 0, Action::RaiseMinion { dest: surface(5) });
    assert_eq!(state.players[1].cemetery.as_slice(), &[simulacrum]);
    let choose = |source| Action::ChooseEntity { entity_id: source };
    assert_eq!(expand_actions_with(&state, 0, &registry), [choose(None), choose(Some(source))]);
    assert!(apply_action_with::<false, _>(&mut state, 0, choose(Some(far)), &registry, &mut vec![]).is_err());
    assert!(apply_action_with::<false, _>(&mut state, 1, choose(Some(source)), &registry, &mut vec![]).is_err());
    let mut decline = state.clone();
    play(&mut decline, &registry, 0, choose(None));
    assert!(decline.units.iter().any(|unit| unit.card == simulacrum && unit.owner == 1));
    play(&mut state, &registry, 0, choose(Some(source)));
    let copy = state.units.iter().find(|unit| unit.physical_card() == simulacrum).unwrap();
    assert_eq!((copy.card, copy.owner, copy.controller, copy.sq), (raised_form, 1, 0, 5));
    assert_eq!(state.available_mana(0), mana);
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), &[raise_dead]);
    assert!(!state.has_pending_response());
}

#[cfg(feature = "ecs-replay")]
#[test]
fn simultaneous_copies_keep_their_source_domains_and_physical_owners() {
    use sorcery_engine::ecs::{observation::observe, snapshot::{attempt, capture}};
    let registry = StaticScriptRegistry::build();
    let mut s = realm("Sorcerer");
    let near = summon_token_at(&mut s, "Foot Soldier", 0, 7, Region::Surface).unwrap();
    let remote = summon_token_at(&mut s, "Bosk Troll", 1, 18, Region::Surface).unwrap();
    let initial = s.units.len();
    let originals = [card("Evil Twin"), card("Selfsame Simulacrum")];
    for (player, original) in originals.into_iter().enumerate() {
        s.players[player].cemetery.push(original);
    }
    s.sites[8] = None;
    s.players[0].hand.push(card("Boneyard"));
    play(&mut s, &registry, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 8 });
    for player in [1, 0] {
        play(&mut s, &registry, player, Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) });
    }
    let pick = |source| Action::ChooseEntity { entity_id: source };
    assert_eq!(expand_actions_with(&s, 1, &registry), [pick(None), pick(Some(near))]);
    play(&mut s, &registry, 1, pick(Some(near)));
    assert_eq!(s.units.len(), initial);
    assert_eq!(expand_actions_with(&s, 0, &registry), [pick(Some(remote))]);
    let view = |s: &GameState| (capture(s), [0, 1].map(|p| observe(s, p.try_into().unwrap(), &registry)));
    let waiting = view(&s);
    for (seat, choice) in [(1, Some(near)), (0, Some(near)), (0, None)] {
        let refusal = attempt(&mut s, 0, seat, pick(choice), &registry);
        assert_eq!(refusal["result"]["variant"], "Refused");
        assert!(refusal["random"].as_array().unwrap().is_empty());
        assert_eq!(view(&s), waiting);
    }
    let mut replay = s.clone();
    for branch in [&mut s, &mut replay] {
        play(branch, &registry, 0, pick(Some(remote)));
        assert_eq!(branch.units.len(), initial + 2);
        for (owner, original) in originals.into_iter().enumerate() {
            let copy = branch.units.iter().find(|u| u.physical_card() == original).unwrap();
            assert_eq!((copy.owner, copy.controller, copy.sq), (owner as u8, owner as u8, 8));
            assert_eq!(copy.card, [card("Bosk Troll"), card("Foot Soldier")][owner]);
            assert!(branch.players[owner].cemetery.is_empty());
        }
    }
    assert_eq!(view(&s), view(&replay));
}

#[test]
fn boneyard_skips_blocked_copy_sources_and_ordinary_entrants() {
    let registry = StaticScriptRegistry::build();
    for (source, blocked) in [("Evil Twin", true), ("Selfsame Simulacrum", true), ("Foot Soldier", false)] {
        let mut s = realm("Sorcerer");
        summon_token_at(&mut s, if blocked { "Order of the White Wing" } else { "Wild Boars" },
            0, 7, Region::Surface).unwrap();
        s.players[1].cemetery.push(card(source));
        s.players[0].hand.push(card("Boneyard"));
        s.sites[8] = None;
        play(&mut s, &registry, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 8 });
        play(&mut s, &registry, 1, Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) });
        if expand_actions_with(&s, 0, &registry).contains(&Action::ChoosePlacement { placement: None }) {
            play(&mut s, &registry, 0, Action::ChoosePlacement { placement: None });
        }
        assert!(!s.has_pending_response(), "{source}");
        assert_eq!(s.players[1].banished.contains(&card(source)), blocked);
        assert_eq!(s.units.iter().any(|u| u.owner == 1 && u.card == card(source)), !blocked);
    }
}
