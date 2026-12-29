use sorcery_engine::cards::card_by_name;
use sorcery_engine::engine::{DeckSpec, create_game_in_format};
use sorcery_engine::state::{GameFormat, Phase, Site};

#[test]
fn native_opening_draws_follow_avatar_rules_in_each_format_and_seat() {
    let card = |name| card_by_name(name).unwrap();
    let avatars = [
        ("Magician", 0, 7),
        ("Pathfinder", 0, 3),
        ("Duplicator", 2, 2),
        ("Spellslinger", 3, 4),
    ];
    for format in [
        GameFormat::Constructed,
        GameFormat::Limited,
        GameFormat::Casual,
    ] {
        for first in [0, 1] {
            for (avatar, sites, spells) in avatars {
                for seat in [0, 1] {
                    let depths = [0, 1].map(|player| {
                        let name = if player == seat {
                            avatar
                        } else {
                            "Avatar of Earth"
                        };
                        let atlas = match name {
                            "Magician" => vec![],
                            "Pathfinder" => {
                                ["Valley", "Spire", "Pond", "Stream"].map(card).to_vec()
                            }
                            "Duplicator" => ["Avalon", "Avalon", "Boneyard", "Boneyard"]
                                .map(card)
                                .to_vec(),
                            _ => vec![card("Valley"); 4],
                        };
                        let spellbook = match name {
                            "Duplicator" => [
                                "Yog-Sothoth",
                                "Yog-Sothoth",
                                "The Great Famine",
                                "The Great Famine",
                            ]
                            .map(card)
                            .to_vec(),
                            "Magician" => vec![card("Bone Spear"); 4]
                                .into_iter()
                                .chain([card("Valley"); 4])
                                .collect(),
                            _ => vec![card("Bone Spear"); 4],
                        };
                        let counts = (atlas.len(), spellbook.len());
                        (
                            DeckSpec {
                                avatar: card(name),
                                atlas,
                                spellbook,
                                collection: vec![],
                            },
                            counts,
                        )
                    });
                    let [(left, left_counts), (right, right_counts)] = depths;
                    let state = create_game_in_format(
                        [left, right],
                        17,
                        first,
                        format,
                    );
                    assert_eq!(state.phase, Phase::Mulligan);
                    let expected = [left_counts, right_counts];
                    for (player, starting) in expected.into_iter().enumerate() {
                        let (sites, spells) = if player == seat {
                            (sites, spells)
                        } else {
                            (3, 3)
                        };
                        let player = &state.players[player];
                        assert_eq!(
                            player.hand.len(),
                            sites + spells,
                            "{avatar} {format:?} Frames"
                        );
                        assert_eq!(player.atlas.len(), starting.0 - sites);
                        assert_eq!(player.spellbook.len(), starting.1 - spells);
                    }
                }
            }
        }
    }
}

#[test]
fn magician_mulligan_start_draw_site_ability_and_atlas_draw_effects_respect_no_atlas() {
    use sorcery_engine::actions::expand_actions_with;
    use sorcery_engine::cards::CardType;
    use sorcery_engine::engine::{Action, DeckChoice, apply_action_with};
    use sorcery_engine::StaticScriptRegistry;

    let card = |name| card_by_name(name).unwrap();
    let registry = StaticScriptRegistry::build();
    let magician_deck = DeckSpec {
        avatar: card("Magician"),
        atlas: vec![],
        spellbook: vec![card("Valley"); 8]
            .into_iter()
            .chain(vec![card("Bone Spear"); 8])
            .collect(),
        collection: vec![],
    };
    let opponent_deck = DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Bone Spear"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format([magician_deck, opponent_deck], 42, 0, GameFormat::Constructed);
    assert_eq!(state.phase, Phase::Mulligan);
    assert_eq!(state.players[0].hand.len(), 7);
    assert!(state.players[0].atlas.is_empty());

    // Ensure at least one Site is in Magician's opening hand and mulligan 2 cards including a Site.
    let site_idx = state.players[0]
        .hand
        .iter()
        .position(|c| c.def().card_type == CardType::Site)
        .unwrap_or_else(|| {
            state.players[0].hand[0] = card("Valley");
            0
        }) as u8;
    let other_idx = if site_idx == 0 { 1 } else { 0 };
    let before_spellbook_len = state.players[0].spellbook.len();
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::Mulligan {
            count: 2,
            indices: [site_idx, other_idx, 0],
        },
        &registry,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(state.players[0].atlas.is_empty());
    assert_eq!(state.players[0].hand.len(), 7);
    assert_eq!(state.players[0].spellbook.len(), before_spellbook_len);

    // Opponent keeps hand -> Turn 1 starts for Player 0 (first player skips Turn 1 draw).
    apply_action_with::<false, _>(&mut state, 1, Action::KeepHand, &registry, &mut Vec::new()).unwrap();
    let home = expand_actions_with(&state, 0, &registry).into_iter()
        .find(|action| matches!(action, Action::AvatarPlaySite { .. })).expect("opening site");
    apply_action_with::<false, _>(&mut state, 0, home, &registry, &mut Vec::new()).unwrap();
    apply_action_with::<false, _>(&mut state, 0, Action::EndTurn, &registry, &mut Vec::new()).unwrap();
    apply_action_with::<false, _>(
        &mut state,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
        &registry,
        &mut Vec::new(),
    )
    .unwrap();
    apply_action_with::<false, _>(&mut state, 1, Action::EndTurn, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.phase, Phase::Start);

    // Start phase offers Spellbook draw, NOT Atlas draw.
    let start_actions = expand_actions_with(&state, 0, &registry);
    assert!(start_actions.contains(&Action::DrawChoice {
        deck: DeckChoice::Spellbook,
    }));
    assert!(!start_actions.contains(&Action::DrawChoice {
        deck: DeckChoice::Atlas,
    }));
    assert!(
        apply_action_with::<false, _>(
            &mut state,
            0,
            Action::DrawChoice {
                deck: DeckChoice::Atlas,
            },
            &registry,
            &mut Vec::new(),
        )
        .is_err()
    );

    // Draw from Spellbook -> Main phase; AvatarDrawSite is not offered and rejected.
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
        &registry,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(state.phase, Phase::Main);
    let main_actions = expand_actions_with(&state, 0, &registry);
    assert!(!main_actions.contains(&Action::AvatarDrawSite));
    assert!(
        apply_action_with::<false, _>(&mut state, 0, Action::AvatarDrawSite, &registry, &mut Vec::new())
            .is_err()
    );

    // An effect instructing Magician to draw sites (draw_atlas) does not draw and does not lose.
    let hand_before = state.players[0].hand.len();
    sorcery_engine::engine::draw_atlas(&mut state, 0, 3);
    assert_eq!(state.phase, Phase::Main);
    assert!(state.winner.is_none());
    assert_eq!(state.players[0].hand.len(), hand_before);
}

#[test]
fn standard_site_action_plays_or_draws_and_taps_for_each_avatar() {
    use sorcery_engine::engine::Action;

    let card = |name| card_by_name(name).unwrap();
    let avatars = [
        "Animist",
        "Archimago",
        "Avatar of Air",
        "Avatar of Earth",
        "Avatar of Fire",
        "Avatar of Water",
        "Battlemage",
        "Bladedancer",
        "Corruptor",
        "Deathspeaker",
        "Dragonlord",
        "Druid",
        "Elementalist",
        "Enchantress",
        "Flamecaller",
        "Frost Mage",
        "Geomancer",
        "Harbinger",
        "Imposter",
        "Ironclad",
        "Lavamancer",
        "Necromancer",
        "Persecutor",
        "Realm-Eater",
        "Savior",
        "Seer",
        "Sorcerer",
        "Sparkmage",
        "Spellslinger",
        "Templar",
        "Waveshaper",
        "Witch",
    ];
    for name in avatars {
        for seat in [0, 1] {
            let decks = [0, 1].map(|player| DeckSpec {
                avatar: card(if player == seat { name } else { "Avatar of Earth" }),
                atlas: vec![card("Stream"); 8],
                spellbook: vec![card("Bone Spear"); 8],
                collection: vec![],
            });
            let mut state = create_game_in_format(decks, 17, seat, GameFormat::Constructed);
            state.phase = Phase::Main;
            state.turn = 5;
            state.active_player = seat;
            let player = seat as usize;
            let home = state.avatar_of(seat).unwrap().sq;
            let sq = home + 1;
            let stream = card("Stream");
            let pond = card("Pond");
            // An avatar with no site under it must play one there before anything else.
            state.sites[usize::from(home)] = Some(Site::played(pond, seat, home));
            state.players[player].hand = vec![stream, stream];
            state.players[player].atlas = vec![stream, pond].into();
            let play = Action::AvatarPlaySite { hand_idx: 0, sq };
            let actions = state.actions(seat);
            let mut empty = state.clone();
            empty.players[player].atlas.clear();
            assert!(!empty.actions(seat).contains(&Action::AvatarDrawSite));
            assert!(empty.apply(seat, Action::AvatarDrawSite).is_err(), "{name} seat {seat}");
            assert!(!empty.avatar_of(seat).unwrap().tapped);
            assert_eq!(empty.players[player].hand, [stream, stream]);
            for action in [play, Action::AvatarDrawSite] {
                assert!(actions.contains(&action), "{name} seat {seat} {action:?}");
                let mut next = state.clone();
                next.apply(seat, action).unwrap();
                let owner = &next.players[player];
                if action == play {
                    assert_eq!(owner.hand, [stream], "{name}");
                    assert_eq!(owner.atlas.as_slice(), [stream, pond], "{name}");
                    assert_eq!(next.sites[sq as usize].as_ref().unwrap().card, stream);
                } else {
                    assert_eq!(owner.hand, [stream, stream, pond], "{name}");
                    assert_eq!(owner.atlas.as_slice(), [stream], "{name}");
                    assert!(next.sites[sq as usize].is_none());
                }
                assert!(next.avatar_of(seat).unwrap().tapped, "{name}");
                assert!(!next.actions(seat).iter().any(|a| matches!(
                    a, Action::AvatarPlaySite { .. } | Action::AvatarDrawSite
                )), "{name}");
                assert!(next.apply(seat, Action::AvatarDrawSite).is_err(), "{name}");
            }
        }
    }
}
