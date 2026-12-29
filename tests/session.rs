use sorcery_engine::session::*;

fn config() -> GameConfig {
    let deck = DeckSpec {
        avatar: card_by_name("Sorcerer").unwrap(),
        atlas: sorcery_engine::generated_cards::CARDS
            .iter()
            .filter(|c| !c.is_token && c.card_type == sorcery_engine::cards::CardType::Site)
            .take(30)
            .map(|c| CardId(c.id))
            .collect(),
        spellbook: vec![card_by_name("Grey Wolves").unwrap(); 60],
        collection: vec![],
    };
    GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        seed: 17,
        first_player: 0,
        format: GameFormat::Constructed,
    }
}

#[test]
fn reject_malformed_deals_before_spawn() {
    let mut bad = config();
    bad.first_player = 2;
    assert!(matches!(bad.deal(), Err(SetupError::InvalidSeat(2))));
    for avatar in [CardId(u16::MAX), card_by_name("Valley").unwrap()] {
        let mut bad = config();
        bad.decks[1].avatar = avatar;
        assert!(matches!(
            bad.deal(),
            Err(SetupError::IllegalDeck { seat: 1, .. })
        ));
    }
    assert!(config().deal().is_ok());
}

#[test]
fn sorcerer_projection_covers_opening_and_first_turns() {
    use sorcery_engine::{StaticScriptRegistry, ecs::observation::observe_for_policy};
    let rules = StaticScriptRegistry::build();
    let mut state = config().deal().unwrap();
    let mut taps = 0;
    // Each player's first move has to be the first site, so the ability is offered from turn 3.
    for step in 0..13 {
        let seat = if step < 2 {
            step
        } else {
            state.action_player()
        };
        let view = observe_for_policy(&state, seat.try_into().unwrap(), &rules);
        let actions = state.actions(seat);
        assert_eq!(view.visible_choices, actions);
        for &action in &actions {
            if matches!(action, Action::ActivateAbility { .. }) {
                state.clone().apply(seat, action).unwrap();
                taps += 1;
            }
        }
        state
            .apply(
                seat,
                if step < 2 {
                    Action::KeepHand
                } else {
                    actions[0]
                },
            )
            .unwrap();
    }
    assert!(taps >= 2);
}
fn keep(d: &Decision) -> Choice {
    Choice::Visible(
        d.observation()
            .visible_choices
            .iter()
            .position(|a| *a == Action::KeepHand)
            .unwrap(),
    )
}

#[test]
fn both_opening_orders_expire_delayed_and_foreign_replies() {
    for first in 0..2u8 {
        let mut game = Session::new(config()).unwrap();
        let p = Player::try_from(first).unwrap();
        let q = Player::try_from(1 - first).unwrap();
        assert_eq!(game.pending_players().count(), 2);
        let d = game.decision(p).unwrap();
        let delayed = game.decision(q).unwrap();
        assert_eq!(d.seat(), p);
        let mut other = Session::new(config()).unwrap();
        assert_eq!(other.submit(p, &d, keep(&d)), Err(SubmitError::Stale));
        assert_eq!(game.submit(q, &d, keep(&d)), Err(SubmitError::WrongViewer));
        assert_eq!(
            game.submit(p, &d, Choice::Visible(usize::MAX)),
            Err(SubmitError::InvalidChoice)
        );
        assert_eq!(
            game.submit(p, &d, Choice::Stolen(0)),
            Err(SubmitError::InvalidChoice)
        );
        assert_eq!(game.revision(), 0);
        assert_eq!(game.observe(p), *d.observation());
        game.submit(p, &d, keep(&d)).unwrap();
        assert_eq!(game.pending_players().collect::<Vec<_>>(), vec![q]);
        assert!(game.decision(p).is_none());
        assert_eq!(
            game.submit(q, &delayed, keep(&delayed)),
            Err(SubmitError::Stale)
        );
        let fresh = game.decision(q).unwrap();
        game.submit(q, &fresh, keep(&fresh)).unwrap();
        assert_eq!(game.revision(), 2);
        assert_eq!(game.pending_players().count(), 1);
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn replay_only_accepted_replies_with_pinned_rules() {
    let mut game = Session::recording(config(), "fixture").unwrap();
    for i in 0..10 {
        let p = game.pending_players().next().unwrap();
        let d = game.decision(p).unwrap();
        assert!(d.has_choices());
        let choice = if i < 2 { keep(&d) } else { Choice::Visible(0) };
        game.submit(p, &d, choice).unwrap();
        assert!(game.submit(p, &d, choice).is_err());
    }
    let json = serde_json::to_value(game.replay().unwrap()).unwrap();
    assert_eq!(json["steps"].as_array().unwrap().len(), 10);
    let decode = |v| serde_json::from_value::<Replay>(v).unwrap();
    let restored = decode(json.clone()).restore("fixture").unwrap();
    assert_eq!(
        sorcery_engine::ecs::snapshot::capture(game.state()),
        sorcery_engine::ecs::snapshot::capture(restored.state())
    );
    assert!(decode(json.clone()).restore("other").is_err());
    for (path, n) in [
        ("/schema", 2),
        ("/steps/0/revision", 1),
        ("/steps/1/viewer", 2),
        ("/steps/2/choice/Visible", 999),
    ] {
        let mut bad = json.clone();
        *bad.pointer_mut(path).unwrap() = n.into();
        assert!(decode(bad).restore("fixture").is_err());
    }
}

#[test]
fn blind_atlas_locks_before_placement_and_expires_other_replies() {
    let p = 0.try_into().unwrap();
    let mut prior = None;
    for name in ["Valley", "Mirror Realm", "Rift Valley"] {
        let mut c = config();
        c.decks[0].avatar = card_by_name("Pathfinder").unwrap();
        c.decks[0].atlas = vec![card_by_name(name).unwrap()];
        let mut game = Session::for_study(c).unwrap();
        for n in 0..2u8 {
            let player = n.try_into().unwrap();
            let d = game.decision(player).unwrap();
            game.submit(player, &d, keep(&d)).unwrap();
        }
        let d = game.decision(p).unwrap();
        assert!(matches!(
            d.special_choices(),
            [SpecialChoice::CommitAtlas { .. }]
        ));
        assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
        let observed = (d.observation().clone(), d.special_choices().to_vec());
        if let Some(old) = prior {
            assert_eq!(observed, old);
        }
        prior = Some(observed);
        game.submit(p, &d, Choice::Special(0)).unwrap();
        assert_eq!(
            game.submit(p, &d, Choice::Special(0)),
            Err(SubmitError::Stale)
        );
        let placement = game.decision(p).unwrap();
        assert_eq!(game.unrepresented_actions(&placement), Ok(vec![]));
        assert!(placement.special_choices().is_empty());
        assert!(!placement.observation().visible_choices.is_empty());
        assert_eq!(
            game.submit(p, &placement, Choice::Special(0)),
            Err(SubmitError::InvalidChoice)
        );
        game.submit(p, &placement, Choice::Visible(0)).unwrap();
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn wire_request_excludes_the_host_mapping_and_replays_atlas_commitment() {
    let mut c = config();
    c.decks[0].avatar = card_by_name("Pathfinder").unwrap();
    let mut game = Session::recording(c, "test").unwrap();
    for n in 0..2u8 {
        let p = n.try_into().unwrap();
        let d = game.decision(p).unwrap();
        game.submit(p, &d, keep(&d)).unwrap();
    }
    let p = 0.try_into().unwrap();
    let d = game.decision(p).unwrap();
    let json = serde_json::to_value(&d).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 4);
    assert_eq!(json["revision"], 2);
    assert_eq!(json["view"]["viewer"], 0);
    assert_eq!(json["seat"], 0);
    assert!(json["special"][0]["CommitAtlas"].is_object());
    game.submit(p, &d, Choice::Special(0)).unwrap();
    let stored = serde_json::to_string(game.replay().unwrap()).unwrap();
    let mut restored = serde_json::from_str::<Replay>(&stored)
        .unwrap()
        .restore("test")
        .unwrap();
    assert_eq!(restored.observe(p), game.observe(p));
    let placement = restored.decision(p).unwrap();
    assert!(placement.special_choices().is_empty());
    restored.submit(p, &placement, Choice::Visible(0)).unwrap();
}

fn with_dragon(seat: usize) -> GameConfig {
    let mut setup = config();
    let dragon = card_by_name("Ignis Rex").unwrap();
    setup.decks[seat].avatar = card_by_name("Dragonlord").unwrap();
    setup.decks[seat].spellbook[0] = dragon;
    setup.references[seat] = Some(dragon);
    setup
}

#[test]
fn public_references_are_checked_outside_the_deck_and_shown_to_both_seats() {
    for seat in 0..2 {
        let setup = with_dragon(seat);
        let dragon = setup.references[seat].unwrap();
        setup.validate().unwrap();
        let session = Session::new(setup.clone()).unwrap();
        for viewer in 0..2u8 {
            let seen = session.observe(viewer.try_into().unwrap());
            assert_eq!(seen.players[seat].reference, Some(dragon));
            assert_eq!(seen.players[1 - seat].reference, None);
            assert_eq!(seen.players[seat].collection_count, 0);
        }
        let state = session.state();
        let p = &state.players[seat];
        assert_eq!(p.spellbook.iter().chain(p.hand.iter()).filter(|&&c| c == dragon).count(), 1);
        for reference in [None, card_by_name("Wyvern"), card_by_name("Valley"), Some(CardId(u16::MAX))] {
            let mut bad = setup.clone();
            bad.references[seat] = reference;
            assert!(matches!(bad.validate(), Err(SetupError::InvalidDeck { seat: failed, .. }) if failed == seat as u8));
            assert!(Session::new(bad.clone()).is_err());
            assert!(Session::for_study(bad).is_err());
        }
        let mut unexpected = setup;
        unexpected.references[1 - seat] = Some(dragon);
        assert!(unexpected.deal().is_err());
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn replay_rechecks_and_restores_the_registered_reference() {
    let mut legacy = serde_json::to_value(config()).unwrap();
    assert!(legacy.get("references").is_none());
    let restored: GameConfig = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(restored.references, [None; 2]);
    legacy["decks"][0]["avatar"] = serde_json::json!(card_by_name("Dragonlord").unwrap());
    assert!(Session::new(serde_json::from_value(legacy).unwrap()).is_err());

    let setup = with_dragon(1);
    let mut game = Session::recording(setup, "dragon").unwrap();
    let viewer = 1u8.try_into().unwrap();
    let d = game.decision(viewer).unwrap();
    game.submit(viewer, &d, keep(&d)).unwrap();
    let mut encoded = serde_json::to_value(game.replay().unwrap()).unwrap();
    let stored: Replay = serde_json::from_value(encoded.clone()).unwrap();
    let recovered = stored.restore("dragon").unwrap();
    assert_eq!(recovered.observe(viewer), game.observe(viewer));
    assert_eq!(recovered.revision(), 1);
    encoded["config"]["references"][1] = serde_json::Value::Null;
    let malformed: Replay = serde_json::from_value(encoded).unwrap();
    assert!(malformed.restore("dragon").is_err());
}

#[cfg(feature = "ecs-replay")]
#[test]
fn public_reference_data_must_be_plain_card_definitions() {
    use serde_json::{from_value, json};
    use sorcery_engine::deck::DeckRules;

    let setup = with_dragon(1);
    let avatar = setup.decks[1].avatar;
    let dragon = setup.references[1].unwrap();
    let recording = Session::recording(setup.clone(), "reference").unwrap();
    for (serial, mark) in [(0, 6), (15, 0), (15, 6)] {
        let annotated = |card: CardId| from_value::<CardId>(json!([card.0, serial, mark])).unwrap();
        let reference = Some(annotated(dragon));
        assert!(DeckRules::validate_reference(avatar, reference).is_err());
        assert!(DeckRules::validate_reference(annotated(avatar), Some(dragon)).is_err());

        let mut bad = setup.clone();
        bad.references[1] = reference;
        assert!(matches!(
            bad.validate(),
            Err(SetupError::InvalidDeck { seat: 1, .. })
        ));
        assert!(Session::for_study(bad).is_err());
        let mut encoded = json!(recording.replay().unwrap());
        encoded["config"]["references"][1] = json!(reference);
        let log: Replay = from_value(encoded).unwrap();
        assert!(matches!(
            log.restore("reference"),
            Err(ReplayError::Setup(SetupError::InvalidDeck { seat: 1, .. }))
        ));
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn kairos_replay_regenerates_serials_without_accepting_them_in_deck_lists() {
    use serde_json::{from_value, json};
    use sorcery_engine::ecs::snapshot::capture;

    fn play(game: &mut Session, seat: u8, matches: impl Fn(&Action) -> bool) {
        let viewer = seat.try_into().unwrap();
        let decision = game.decision(viewer).unwrap();
        let index = decision
            .observation()
            .visible_choices
            .iter()
            .position(matches)
            .unwrap();
        game.submit(viewer, &decision, Choice::Visible(index))
            .unwrap();
    }

    // This seed deals both the Map and Kairos. Cast the Map on our second
    // turn and let Kairos record it after the seventh site is played.
    let mut setup = with_dragon(0);
    setup.seed = 300;
    let card = |name| card_by_name(name).unwrap();
    let map = card("Treasure Map [X=B2]");
    let deck = &mut setup.decks[0];
    deck.atlas = [
        "Valley",
        "Spire",
        "Stream",
        "Wasteland",
        "Blessed Village",
        "Blessed Well",
        "Autumn Bloom",
        "Desert Bloom",
    ]
    .map(card)
    .repeat(4);
    deck.spellbook[1] = card("Kairos the Archivist");
    deck.spellbook[2] = map;
    let mut game = Session::recording(setup.clone(), "archive").unwrap();
    for seat in [0, 1] {
        play(&mut game, seat, |a| *a == Action::KeepHand);
    }
    for turn in 1..=7 {
        play(&mut game, 0, |a| matches!(a, Action::AvatarPlaySite { .. }));
        if turn == 2 {
            play(&mut game, 0, |a| matches!(a, Action::CastArtifact { .. }));
        }
        if turn < 7 {
            play(&mut game, 0, |a| *a == Action::EndTurn);
            play(&mut game, 1, |a| {
                matches!(
                    a,
                    Action::DrawChoice {
                        deck: DeckChoice::Spellbook
                    }
                )
            });
            play(&mut game, 1, |a| *a == Action::EndTurn);
            play(&mut game, 0, |a| {
                matches!(
                    a,
                    Action::DrawChoice {
                        deck: DeckChoice::Atlas
                    }
                )
            });
        }
    }
    let hand = &game.state().players[0].hand;
    let slot = hand
        .iter()
        .position(|&c| c == card("Kairos the Archivist"))
        .unwrap() as u8;
    play(
        &mut game,
        0,
        |a| matches!(a, Action::CastMinion { hand_idx, .. } if *hand_idx == slot),
    );
    let tagged = game.state().artifacts[0].card;
    assert_ne!(json!(tagged), json!(map));
    assert_eq!(tagged.registered().to_string(), "Treasure Map [X=B2]");
    let decoded: CardId = from_value(json!(tagged)).unwrap();
    assert_eq!(json!(decoded), json!(tagged));

    let mut encoded = json!(game.replay().unwrap());
    let valid: Replay = from_value(encoded.clone()).unwrap();
    let replayed = valid.restore("archive").unwrap();
    assert_eq!(capture(replayed.state()), capture(game.state()));

    setup.decks[0].spellbook[2] = decoded;
    assert_eq!(
        setup.validate(),
        Err(SetupError::IllegalDeck {
            seat: 0,
            violations: vec![DeckViolation::RuntimeSerial(DeckZone::Spellbook, decoded)],
        })
    );
    assert!(setup.decks[0].validate_marks().is_err());
    assert!(setup.deal_for_study().is_err());
    encoded["config"]["decks"][0]["spellbook"][2] = json!(tagged);
    let forged: Replay = from_value(encoded).unwrap();
    assert!(matches!(
        forged.restore("archive"),
        Err(ReplayError::Setup(_))
    ));
}

fn blind_atlas_state(
    seat: u8,
    source_name: &str,
    top_name: &str,
    surrounded: bool,
) -> (GameState, u16) {
    use sorcery_engine::{
        effects::summon_token_at,
        engine::create_game_in_format,
        grid::Region,
        state::Site,
    };
    let card = |name: &str| card_by_name(name).unwrap_or_else(|| panic!("{name}"));
    let avatar_for = |q: u8| {
        if q == seat && source_name != "Frontier Settlers" {
            card(source_name)
        } else {
            card("Sorcerer")
        }
    };
    let deck = |q: u8| DeckSpec {
        avatar: avatar_for(q),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(0), deck(1)], 37, seat, GameFormat::Constructed);
    state.turn = 7;
    state.phase = Phase::Main;
    state.active_player = seat;
    for sq in 0..20u8 {
        let mut site = Site::played(card("Valley"), seat, sq);
        let isolated = [1u8, 5].contains(&sq);
        if !surrounded && source_name == "Geomancer" && isolated {
            site = Site { is_rubble: true, ..Site::played(card("Rubble"), seat, sq) };
        }
        state.sites[sq as usize] = if !surrounded && source_name != "Geomancer" && isolated {
            None
        } else {
            Some(site)
        };
    }
    for q in 0..2u8 {
        let i = usize::from(q);
        let av = state.unit_index(state.players[i].avatar_unit_id).unwrap();
        state.units[av].sq = if q == seat { 6 } else { 12 };
        state.units[av].tapped = false;
        state.players[i].kept_hand = true;
        state.players[i].hand.clear();
        state.players[i].atlas = vec![card("Observatory"), card(top_name)].into();
        state.players[i].spellbook = vec![card("Bosk Troll"); 10].into();
    }
    let source = if source_name == "Frontier Settlers" {
        let id = summon_token_at(&mut state, "Frontier Settlers", seat, 6, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].entered_turn = 1;
        id
    } else {
        state.players[usize::from(seat)].avatar_unit_id
    };
    (state, source)
}

#[test]
fn blind_atlas_pre_commit_hides_top_and_post_commit_reveals_for_both_viewers() {
    use sorcery_engine::engine::Activation;
    let card = |name: &str| card_by_name(name).unwrap();
    let tops = [
        "Pond",
        "Valley",
        "Edge of the World",
        "Mirror Realm",
        "Rift Valley",
        "Spike Trap",
    ];
    for source_name in ["Pathfinder", "Frontier Settlers", "Geomancer"] {
        let requires_reveal = source_name != "Geomancer";
        for seat in 0..2u8 {
            let viewer = Player::try_from(seat).unwrap();
            let waiting = Player::try_from(1 - seat).unwrap();
            let mut baseline_actor = None;
            let mut baseline_waiting = None;
            for top_name in tops {
                let top = card(top_name);
                let (state, source) = blind_atlas_state(seat, source_name, top_name, false);
                let mut host = Session::from_study_state(state);

                let before = host.decision(viewer).unwrap();
                let waiting_before = host.observe(waiting);
                assert_eq!(host.unrepresented_actions(&before), Ok(vec![]));
                assert_eq!(before.observation().players[usize::from(seat)].revealed_atlas_top, None);
                assert_eq!(waiting_before.players[usize::from(seat)].revealed_atlas_top, None);

                let actor_snapshot = (before.observation().clone(), before.special_choices().to_vec());
                if let Some(expected) = &baseline_actor {
                    assert_eq!(
                        &actor_snapshot, expected,
                        "pre-commit actor view leaked for {source_name} seat {seat} top {top_name}"
                    );
                } else {
                    baseline_actor = Some(actor_snapshot);
                }
                if let Some(expected) = &baseline_waiting {
                    assert_eq!(
                        &waiting_before, expected,
                        "pre-commit waiting view leaked for {source_name} seat {seat} top {top_name}"
                    );
                } else {
                    baseline_waiting = Some(waiting_before);
                }

                let commit_idx = before
                    .special_choices()
                    .iter()
                    .position(|c| *c == SpecialChoice::CommitAtlas { source })
                    .unwrap_or_else(|| {
                        panic!("missing CommitAtlas for {source_name} seat {seat} top {top_name}")
                    });

                // Rejections at pre-commit preserve state and revision.
                assert_eq!(
                    host.submit(waiting, &before, Choice::Special(commit_idx)),
                    Err(SubmitError::WrongViewer)
                );
                assert_eq!(
                    host.submit(viewer, &before, Choice::Special(usize::MAX)),
                    Err(SubmitError::InvalidChoice)
                );
                assert_eq!(host.revision(), 0);

                host.submit(viewer, &before, Choice::Special(commit_idx)).unwrap();
                assert_eq!(host.revision(), 1);
                assert_eq!(
                    host.submit(viewer, &before, Choice::Special(commit_idx)),
                    Err(SubmitError::Stale)
                );

                let after = host.decision(viewer).unwrap();
                let waiting_after = host.observe(waiting);
                assert_eq!(host.unrepresented_actions(&after), Ok(vec![]));
                assert!(after.special_choices().is_empty());
                assert!(
                    !after.observation().visible_choices.is_empty(),
                    "deadlock after CommitAtlas for {source_name} seat {seat} top {top_name}"
                );

                let expected_reveal = requires_reveal.then_some(top);
                assert_eq!(
                    after.observation().players[usize::from(seat)].revealed_atlas_top,
                    expected_reveal,
                    "actor post-commit reveal mismatch for {source_name} seat {seat} top {top_name}"
                );
                assert_eq!(
                    waiting_after.players[usize::from(seat)].revealed_atlas_top,
                    expected_reveal,
                    "opponent post-commit reveal mismatch for {source_name} seat {seat} top {top_name}"
                );

                // Rejections at post-commit preserve commitment and revision.
                assert_eq!(
                    host.submit(waiting, &after, Choice::Visible(0)),
                    Err(SubmitError::WrongViewer)
                );
                assert_eq!(
                    host.submit(viewer, &after, Choice::Visible(usize::MAX)),
                    Err(SubmitError::InvalidChoice)
                );
                assert_eq!(host.revision(), 1);

                if top_name == "Edge of the World" {
                    assert_eq!(
                        after.observation().visible_choices,
                        vec![Action::ActivateAbility {
                            source_id: source,
                            ability: Activation::RevealAtlas,
                        }],
                        "unplayable top should resolve via RevealAtlas for {source_name} seat {seat}"
                    );
                }

                host.submit(viewer, &after, Choice::Visible(0)).unwrap();
                assert_eq!(host.revision(), 2);

                if top_name == "Edge of the World" {
                    assert_eq!(
                        host.observe(viewer).players[usize::from(seat)].revealed_atlas_top,
                        Some(top)
                    );
                    assert_eq!(
                        host.observe(waiting).players[usize::from(seat)].revealed_atlas_top,
                        Some(top)
                    );
                } else if top_name == "Spike Trap" {
                    assert_eq!(
                        host.observe(viewer).players[usize::from(seat)].revealed_atlas_top,
                        None
                    );
                    let placed = host
                        .state()
                        .sites
                        .iter()
                        .flatten()
                        .find(|s| s.face_down == Some(top))
                        .expect("trap site placed");
                    assert_eq!(placed.trap_revealed, requires_reveal);
                }
            }
        }
    }
}

#[test]
fn blind_atlas_controls_cover_surrounded_empty_and_already_revealed() {
    use sorcery_engine::engine::Activation;
    let card = |name: &str| card_by_name(name).unwrap();

    // Surrounded Pathfinder still offers CommitAtlas, reveals to both viewers, then resolves RevealAtlas.
    let (state, source) = blind_atlas_state(0, "Pathfinder", "Pond", true);
    let mut host = Session::from_study_state(state);
    let p0 = Player::try_from(0).unwrap();
    let p1 = Player::try_from(1).unwrap();
    let before = host.decision(p0).unwrap();
    assert_eq!(before.special_choices(), &[SpecialChoice::CommitAtlas { source }]);
    host.submit(p0, &before, Choice::Special(0)).unwrap();
    let after = host.decision(p0).unwrap();
    assert_eq!(after.observation().players[0].revealed_atlas_top, Some(card("Pond")));
    assert_eq!(host.observe(p1).players[0].revealed_atlas_top, Some(card("Pond")));
    assert_eq!(
        after.observation().visible_choices,
        vec![Action::ActivateAbility {
            source_id: source,
            ability: Activation::RevealAtlas,
        }]
    );
    host.submit(p0, &after, Choice::Visible(0)).unwrap();
    assert!(host.state().units.iter().find(|u| u.id == source).unwrap().tapped);

    // Empty Atlas offers no CommitAtlas for any source.
    for source_name in ["Pathfinder", "Frontier Settlers", "Geomancer"] {
        let (mut state, _) = blind_atlas_state(0, source_name, "Pond", false);
        state.players[0].atlas.clear();
        let host = Session::from_study_state(state);
        let d = host.decision(p0).unwrap();
        assert!(
            !d.special_choices()
                .iter()
                .any(|c| matches!(c, SpecialChoice::CommitAtlas { .. })),
            "empty atlas should not offer CommitAtlas for {source_name}"
        );
    }

    // Already-revealed Atlas top skips CommitAtlas and offers direct placements.
    {
        let mut reveal_host = Session::from_study_state(blind_atlas_state(0, "Pathfinder", "Pond", true).0);
        let d = reveal_host.decision(p0).unwrap();
        reveal_host.submit(p0, &d, Choice::Special(0)).unwrap();
        let d = reveal_host.decision(p0).unwrap();
        reveal_host.submit(p0, &d, Choice::Visible(0)).unwrap();
        assert_eq!(reveal_host.state().players[0].atlas.last(), Some(&card("Pond")));
        let mut revealed_state = reveal_host.state().clone();
        revealed_state.sites[1] = None;
        let av = revealed_state.players[0].avatar_unit_id;
        revealed_state.units.iter_mut().find(|u| u.id == av).unwrap().tapped = false;
        let host = Session::from_study_state(revealed_state);
        let d = host.decision(p0).unwrap();
        assert!(
            !d.special_choices()
                .iter()
                .any(|c| matches!(c, SpecialChoice::CommitAtlas { .. })),
            "already-revealed top should not offer CommitAtlas"
        );
        assert!(
            d.observation()
                .visible_choices
                .iter()
                .any(|a| matches!(a, Action::AvatarPlayAtlasSite { sq: 1 })),
            "already-revealed top should offer direct placement"
        );
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn blind_atlas_commit_and_reveal_round_trip_through_replay() {
    use sorcery_engine::ecs::snapshot::capture;
    let card = |name: &str| card_by_name(name).unwrap();
    let pf_deck = DeckSpec {
        avatar: card("Pathfinder"),
        atlas: sorcery_engine::generated_cards::CARDS
            .iter()
            .filter(|c| !c.is_token && c.card_type == sorcery_engine::cards::CardType::Site)
            .take(30)
            .map(|c| CardId(c.id))
            .collect(),
        spellbook: vec![card("Grey Wolves"); 60],
        collection: vec![],
    };
    let setup = GameConfig {
        references: [None; 2],
        decks: [pf_deck.clone(), pf_deck],
        seed: 19,
        first_player: 0,
        format: GameFormat::Constructed,
    };
    let mut game = Session::recording(setup, "atlas-commit-replay").unwrap();
    let p0 = Player::try_from(0).unwrap();
    let p1 = Player::try_from(1).unwrap();
    for viewer in [p0, p1] {
        let d = game.decision(viewer).unwrap();
        let keep_idx = d
            .observation()
            .visible_choices
            .iter()
            .position(|a| *a == Action::KeepHand)
            .unwrap();
        game.submit(viewer, &d, Choice::Visible(keep_idx)).unwrap();
    }
    let before = game.decision(p0).unwrap();
    let commit_idx = before
        .special_choices()
        .iter()
        .position(|c| matches!(c, SpecialChoice::CommitAtlas { .. }))
        .unwrap();
    game.submit(p0, &before, Choice::Special(commit_idx)).unwrap();
    let after = game.decision(p0).unwrap();
    let expected_top = *game.state().players[0].atlas.last().unwrap();
    assert_eq!(after.observation().players[0].revealed_atlas_top, Some(expected_top));
    assert_eq!(game.observe(p1).players[0].revealed_atlas_top, Some(expected_top));

    // Restore replay right at the post-commit decision boundary.
    let encoded = serde_json::to_string(game.replay().unwrap()).unwrap();
    let decoded: Replay = serde_json::from_str(&encoded).unwrap();
    let mut restored = decoded.restore("atlas-commit-replay").unwrap();
    assert_eq!(restored.revision(), game.revision());
    assert_eq!(capture(restored.state()), capture(game.state()));
    let restored_after = restored.decision(p0).unwrap();
    assert_eq!(restored_after.observation(), after.observation());
    assert_eq!(restored_after.special_choices(), after.special_choices());
    assert_eq!(restored.observe(p1), game.observe(p1));

    // Finish placement on both sessions and confirm identical end state.
    game.submit(p0, &after, Choice::Visible(0)).unwrap();
    restored.submit(p0, &restored_after, Choice::Visible(0)).unwrap();
    assert_eq!(capture(restored.state()), capture(game.state()));
}

#[test]
fn local_decisions_follow_the_opening_and_clear_stale_offers() {
    use sorcery_engine::game::ActionError;
    let mut setup = config();
    setup.first_player = 1;
    let mut state = setup.deal().unwrap();
    let rules = sorcery_engine::StaticScriptRegistry::build();
    let pending = |s: &GameState| {
        s.pending_decisions()
            .map(|d| (d.player(), d.seat()))
            .collect::<Vec<_>>()
    };
    assert_eq!(pending(&state), [(0, 0), (1, 1)]);
    let mut offers = state.actions(0);
    assert!(offers.contains(&Action::KeepHand));
    assert_eq!(offers, state.actions_with(0, &rules));
    state.actions_into(2, &mut offers);
    assert!(offers.is_empty());
    assert_eq!(
        state.apply(2, Action::KeepHand),
        Err(ActionError::InvalidPlayer(2))
    );
    let err = state.clone().apply(0, Action::EndTurn).unwrap_err();
    assert!(matches!(err, ActionError::InvalidPhase(_)));
    assert_eq!(err.to_string(), "must mulligan or keep");
    state.apply_with(1, Action::KeepHand, &rules).unwrap();
    assert_eq!(pending(&state), [(0, 0)]);
    offers.push(Action::KeepHand);
    state.actions_into_with(1, &rules, &mut offers);
    assert!(offers.is_empty());
    assert!(matches!(
        state.clone().apply(1, Action::KeepHand),
        Err(ActionError::InvalidChoice(_))
    ));
    let mut direct = state.clone();
    direct.apply(0, Action::KeepHand).unwrap();
    state.apply_traced(0, Action::KeepHand, &rules, &mut Vec::new()).unwrap();
    assert_eq!(pending(&state), [(1, 1)]);
    assert_eq!(state.actions(1), direct.actions(1));
    state.phase = Phase::Over;
    assert!(pending(&state).is_empty());
}
