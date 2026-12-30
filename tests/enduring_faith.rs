use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DamageRedirect, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        spellbook: vec![card("Firebolts"); 8],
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
        let (name, owner) = if sq >= 13 {
            ("Bonfire", 1)
        } else {
            ("Valley", 0)
        };
        *site = Some(Site::played(card(name), owner, sq as u8));
    }
    for (player, sq) in [(0, 4), (1, 13)] {
        let slot = state
            .unit_index(state.players[player].avatar_unit_id)
            .unwrap();
        state.units[slot].sq = sq;
    }
    state.players[0].hand = vec![card("Enduring Faith")];
    state
}

fn minion(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, player, sq, region).unwrap()
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn action(state: &GameState, registry: &StaticScriptRegistry, player: u8, command: Action) {
    assert!(
        expand_actions_with(state, player, registry).contains(&command),
        "{command:?}"
    );
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, command: Action) {
    apply_action_with::<true, _>(state, player, command, registry, &mut vec![])
        .unwrap_or_else(|reason| panic!("{command:?}: {reason}"));
}

fn faith_cast(state: &GameState) -> Action {
    Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    }
}

fn choose(unit_id: u16) -> Action {
    Action::ChooseUnit { unit_id }
}

fn faith(state: &mut GameState, registry: &StaticScriptRegistry, guardian: u16) {
    act(state, registry, 0, faith_cast(state));
    act(state, registry, 0, choose(guardian));
}

fn next_phase(state: &mut GameState, registry: &StaticScriptRegistry, outgoing: u8) {
    act(state, registry, outgoing, Action::EndTurn);
    if state.phase == Phase::Start {
        act(
            state,
            registry,
            1 - outgoing,
            Action::DrawChoice {
                deck: DeckChoice::Spellbook,
            },
        );
    }
    assert_eq!(state.phase, Phase::Main);
}

fn blast(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, sq: u8) {
    state.players[usize::from(player)].hand = vec![card("Minor Explosion")];
    act(
        state,
        registry,
        player,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: state.players[usize::from(player)].avatar_unit_id,
            target_sq: Some(sq),
            target_unit: None,
        },
    );
}

#[test]
fn enduring_faith_wards_monks_of_kobalsa() {
    // "Can't be modified, except by Wards."
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let monks = minion(&mut state, "Monks of Kobalsa", 0, 6, Region::Surface);
    faith(&mut state, &registry, monks);
    assert!(unit(&state, monks).ward);
}

/// Redirecting damage changes the damage, not the unit (Codex, Modifying Damage).
#[test]
fn enduring_faith_redirects_damage_to_monks_of_kobalsa() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let monks = minion(&mut state, "Monks of Kobalsa", 0, 7, Region::Surface);
    let ally = minion(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    faith(&mut state, &registry, monks);
    next_phase(&mut state, &registry, 0);
    let slot = state.unit_index(monks).unwrap();
    state.units[slot].ward = false;
    blast(&mut state, &registry, 1, 8);
    assert_eq!((unit(&state, monks).damage, unit(&state, ally).damage), (3, 0));
}

#[test]
fn enduring_faith_is_untargeted_and_waits_to_ward_a_chosen_live_allied_minion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let cast = faith_cast(&state);
    let mut empty = state.clone();
    act(&mut empty, &registry, 0, cast);
    assert!(!empty.has_pending_response());
    assert_eq!(
        empty.players[0].cemetery.as_slice(),
        &[card("Enduring Faith")]
    );

    let recipient = minion(&mut state, "Root Spider", 0, 6, Region::Underground);
    let evil = minion(&mut state, "Hellhounds", 0, 6, Region::Surface);
    let opponent = minion(&mut state, "Bosk Troll", 1, 6, Region::Surface);
    let invalid = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: Some(recipient),
    };
    assert!(
        apply_action_with::<false, _>(&mut state, 0, invalid, &registry, &mut vec![]).is_err()
    );
    action(&state, &registry, 0, cast);
    act(&mut state, &registry, 0, cast);
    assert!(state.players[0].cemetery.is_empty());
    assert!(!unit(&state, recipient).ward);
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [choose(recipient), choose(evil)]
    );
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    for action in [choose(opponent), choose(state.players[0].avatar_unit_id)] {
        assert!(
            apply_action_with::<false, _>(&mut state, 0, action, &registry, &mut vec![])
                .is_err()
        );
    }
    let mut evil_branch = state.clone();
    act(&mut evil_branch, &registry, 0, choose(evil));
    assert!(!unit(&evil_branch, evil).ward);
    assert_eq!(
        evil_branch.players[0].cemetery.as_slice(),
        &[card("Enduring Faith")]
    );

    act(&mut state, &registry, 0, choose(recipient));
    assert!(unit(&state, recipient).ward);
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        &[card("Enduring Faith")]
    );
    assert!(!state.has_pending_response());
}

#[test]
fn enduring_faith_redirects_before_ward_and_expires_on_the_casters_next_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let guardian = minion(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let ally = minion(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    let ally_slot = state.unit_index(ally).unwrap();
    state.units[ally_slot].ward = true;
    faith(&mut state, &registry, guardian);
    let mut expiration = state.clone();

    next_phase(&mut state, &registry, 0);
    let guardian_slot = state.unit_index(guardian).unwrap();
    state.units[guardian_slot].silenced = true;
    blast(&mut state, &registry, 1, 8);
    assert!(!unit(&state, guardian).ward);
    assert_eq!(unit(&state, guardian).damage, 0);
    assert!(unit(&state, ally).ward);
    assert_eq!(unit(&state, ally).damage, 0);

    next_phase(&mut expiration, &registry, 0);
    next_phase(&mut expiration, &registry, 1);
    assert!(unit(&expiration, guardian).ward);
    expiration.sites[3] = Some(Site::played(card("Bonfire"), 0, 3));
    expiration.sites[4] = Some(Site::played(card("Bonfire"), 0, 4));
    blast(&mut expiration, &registry, 0, 8);
    assert!(unit(&expiration, guardian).ward);
    assert!(!unit(&expiration, ally).ward);
}

#[test]
fn enduring_faith_and_printed_redirection_offer_only_eligible_recipients() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let guardian = minion(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let gawain = minion(&mut state, "Sir Gawain", 0, 9, Region::Surface);
    let ally = minion(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    let enemy = minion(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let underground = minion(&mut state, "Hounds of Ondaros", 0, 8, Region::Underground);
    faith(&mut state, &registry, guardian);
    next_phase(&mut state, &registry, 0);
    blast(&mut state, &registry, 1, 8);

    let redirect = |choice| Action::ChooseDamageRedirect { from: ally, choice };
    let options = [
        redirect(Some(DamageRedirect::Granted {
            unit_id: guardian,
            caster: 0,
        })),
        redirect(Some(DamageRedirect::Printed { unit_id: gawain })),
    ];
    assert_eq!(expand_actions_with(&state, 0, &registry), options);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    for refused in [
        redirect(None),
        redirect(Some(DamageRedirect::Printed { unit_id: enemy })),
        redirect(Some(DamageRedirect::Granted {
            unit_id: underground,
            caster: 0,
        })),
    ] {
        assert!(
            apply_action_with::<false, _>(&mut state, 0, refused, &registry, &mut vec![])
                .is_err()
        );
    }
    assert!(state.players[1].cemetery.is_empty());

    for (pick, ward, gawain_damage) in [(options[0], false, 0), (options[1], true, 3)] {
        let mut branch = state.clone();
        act(&mut branch, &registry, 0, pick);
        assert_eq!(unit(&branch, guardian).ward, ward);
        assert_eq!(unit(&branch, gawain).damage, gawain_damage);
        assert_eq!(unit(&branch, ally).damage, 0);
        assert_eq!(unit(&branch, underground).damage, 0);
        assert!(branch.unit_index(enemy).is_none());
        assert_eq!(
            branch.players[1].cemetery.as_slice(),
            &[card("Bosk Troll"), card("Minor Explosion")]
        );
    }
}

#[test]
fn gawain_draws_only_when_his_printed_ability_redirected_the_fatal_hit() {
    let registry = StaticScriptRegistry::build();
    for square in [9, 14] {
        let mut state = realm();
        let gawain = minion(&mut state, "Sir Gawain", 0, square, Region::Surface);
        let ally = minion(&mut state, "Bosk Troll", 0, 8, Region::Surface);
        faith(&mut state, &registry, gawain);
        next_phase(&mut state, &registry, 0);
        let slot = state.unit_index(gawain).unwrap();
        state.units[slot].damage = 2;
        blast(&mut state, &registry, 1, square);
        assert!(!unit(&state, gawain).ward);
        assert_eq!(unit(&state, gawain).damage, 2);
        blast(&mut state, &registry, 1, 8);

        let hand_before = state.players[0].hand.len();
        if square == 9 {
            let options = [
                DamageRedirect::Printed { unit_id: gawain },
                DamageRedirect::Granted {
                    unit_id: gawain,
                    caster: 0,
                },
            ]
            .map(|choice| Action::ChooseDamageRedirect {
                from: ally,
                choice: Some(choice),
            });
            assert_eq!(expand_actions_with(&state, 0, &registry), options);
            let wrong_grant = Action::ChooseDamageRedirect {
                from: ally,
                choice: Some(DamageRedirect::Granted {
                    unit_id: gawain,
                    caster: 1,
                }),
            };
            assert!(
                apply_action_with::<false, _>(
                    &mut state,
                    0,
                    wrong_grant,
                    &registry,
                    &mut vec![]
                )
                .is_err()
            );
            assert_eq!(expand_actions_with(&state, 0, &registry), options);
            for (pick, extra_draws) in options.into_iter().zip([1, 0]) {
                let mut branch = state.clone();
                act(&mut branch, &registry, 0, pick);
                if extra_draws == 1 {
                    act(&mut branch, &registry, 0, Action::DeclareDrawSplit { sites: 0 });
                    act(&mut branch, &registry, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
                }
                assert!(branch.unit_index(gawain).is_none());
                assert_eq!(unit(&branch, ally).damage, 0);
                assert_eq!(branch.players[0].hand.len(), hand_before + extra_draws);
            }
        } else {
            // Diagonal proximity satisfies Faith alone, so the replacement is forced.
            assert!(state.unit_index(gawain).is_none());
            assert_eq!(unit(&state, ally).damage, 0);
            assert!(state.players[0].hand.is_empty());
        }
    }
}

#[test]
fn two_faith_grants_on_one_minion_can_each_redirect_the_same_hit_once() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let first = minion(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let second = minion(&mut state, "Bosk Troll", 0, 12, Region::Surface);
    let ally = minion(&mut state, "Bosk Troll", 0, 8, Region::Surface);
    state.players[0].hand = vec![card("Enduring Faith"); 3];
    for guardian in [first, first, second] {
        faith(&mut state, &registry, guardian);
    }
    next_phase(&mut state, &registry, 0);
    blast(&mut state, &registry, 1, 8);

    let options = [first, second].map(|unit_id| Action::ChooseDamageRedirect {
        from: ally,
        choice: Some(DamageRedirect::Granted { unit_id, caster: 0 }),
    });
    assert_eq!(expand_actions_with(&state, 0, &registry), options);
    act(&mut state, &registry, 0, options[0]);
    assert!(!unit(&state, first).ward);
    assert!(unit(&state, second).ward);
    assert_eq!(unit(&state, ally).damage, 0);
}

#[test]
fn enduring_faith_orb_copy_chooses_and_wards_before_the_original() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let first = minion(&mut state, "Bosk Troll", 0, 6, Region::Surface);
    let second = minion(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let orb = state.alloc_id();
    state.artifacts.push(Artifact {
        id: orb,
        card: card("Orb of Ba'al Berith"),
        owner: 1,
        controller: 1,
        sq: 8,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    let original = faith_cast(&state);
    #[cfg(feature = "ecs-replay")]
    {
        let record =
            sorcery_engine::ecs::snapshot::attempt(&mut state.clone(), 1, 0, original, &registry);
        assert!(
            record["clause_routes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|route| route["handler"] == "EnduringFaith::start")
        );
        assert_eq!(record["boundary"], "waiting");
    }
    act(&mut state, &registry, 0, original);
    assert!(!unit(&state, first).ward && !unit(&state, second).ward);
    act(&mut state, &registry, 0, choose(first));
    assert!(unit(&state, first).ward);
    assert!(!unit(&state, second).ward);
    assert!(state.players[0].cemetery.is_empty());
    action(&state, &registry, 0, choose(second));
    act(&mut state, &registry, 0, choose(second));
    assert!(unit(&state, second).ward);
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        &[card("Enduring Faith")]
    );
    assert!(!state.has_pending_response());
}
