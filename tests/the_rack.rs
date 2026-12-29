use sorcery_engine::engine::PreventionKind;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{
    geometry::occupied_squares,
    observation::observe_for_policy,
    query::{View, validate_world},
};
use sorcery_engine::effects::{
    HookKind, ScriptRegistry, SiteMovementHook, TraceHit, summon_token_at,
};
use sorcery_engine::engine::{
    Action, DamageRedirect, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state
}

fn equip(state: &mut GameState, controller: u8, bearer: u16, sq: u8, name: &str) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: controller,
        controller,
        sq,
        region: Region::Surface,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    id
}

fn act(state: &mut GameState, player: u8, action: Action) -> Vec<TraceHit> {
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    assert!(
        expand_actions_with(state, player, &registry).contains(&action),
        "missing {action:?}"
    );
    apply_action_with::<true, _>(state, player, action, &registry, &mut trace).unwrap();
    trace
}

fn attack(state: &mut GameState, attacker_id: u16, victim: u16) {
    act(
        state,
        0,
        Action::AttackUnit {
            attacker_id,
            target_id: victim,
        },
    );
    let decline = Action::Defend { units: 0 };
    if expand_actions_with(state, 1, &StaticScriptRegistry::build()).contains(&decline) {
        act(state, 1, decline);
    }
}

#[test]
fn rack_grows_a_live_asymmetric_avatar_and_movement_translates_every_portion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[5] = Some(Site::played(card("Bottomless Pit"), 0, 5));
    state.sites[11] = Some(Site::played(card("Vaults of Zul"), 0, 11));
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 6;
    let bearer = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let bearer_slot = state.unit_index(bearer).unwrap();
    state.units[bearer_slot].entered_turn = 0;
    equip(&mut state, 0, bearer, 6, "The Rack");

    attack(&mut state, bearer, victim);
    let grow = |sq| Action::ChooseEntityAt {
        entity_id: victim,
        at: surface(sq),
    };
    let choices = expand_actions_with(&state, 0, &registry);
    assert!(choices.contains(&grow(5)));
    assert!(choices.contains(&grow(11)));
    assert!(!choices.contains(&grow(6)));
    assert_eq!(state.action_player(), 0);
    assert_eq!(occupied_squares(&state.units[victim_slot]), bit(6));
    let observed = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert_eq!(observed.visible_choices, choices);
    assert_eq!(observed.choice_purpose, Some(sorcery_engine::engine::ChoicePurpose::ExtendFootprint));
    assert_eq!(state.pending_choice_source(0, grow(5)), Some(card("The Rack")));
    assert_eq!(state.pending_choice_source(1, grow(5)), None);
    assert_eq!(state.pending_choice_source(0, grow(6)), None);
    assert_eq!(observe_for_policy(&state, 1u8.try_into().unwrap(), &registry).choice_purpose, None);
    let recorded = sorcery_engine::ecs::observation::observe(&state, 0u8.try_into().unwrap(), &registry);
    assert!(recorded.visible_choices.is_empty());
    assert_eq!(recorded.choice_purpose, None);
    let before = format!("{state:?}");
    assert!(
        apply_action_with::<true, _>(&mut state, 1, grow(5), &registry, &mut vec![]).is_err()
    );
    assert!(
        apply_action_with::<true, _>(&mut state, 0, grow(19), &registry, &mut vec![]).is_err()
    );
    assert_eq!(format!("{state:?}"), before);

    let trace = act(&mut state, 0, grow(5));
    assert!(
        trace
            .iter()
            .any(|hit| hit.card == card("Bottomless Pit")
                && hit.hook_kind == HookKind::SiteEntry)
    );
    assert!(
        !trace
            .iter()
            .any(|hit| hit.hook_kind == HookKind::SiteMovement)
    );
    assert_eq!(occupied_squares(&state.units[victim_slot]), bit(5) | bit(6));

    let bearer_slot = state.unit_index(bearer).unwrap();
    state.units[bearer_slot].tapped = false;
    state.units[bearer_slot].damage = 0;
    attack(&mut state, bearer, victim);
    act(&mut state, 0, grow(11));
    assert_eq!(
        occupied_squares(&state.units[victim_slot]),
        bit(5) | bit(6) | bit(11)
    );
    assert!(!state.sites[11].unwrap().vault_claimed);
    assert!(!state.has_pending_response());

    let gear = equip(&mut state, 1, victim, 5, "Bull Whip");
    state.active_player = 1;
    state.units[victim_slot].tapped = false;
    act(
        &mut state,
        1,
        Action::MoveUnit {
            unit_id: victim,
            dest: surface(7),
        },
    );
    assert_eq!(
        occupied_squares(&state.units[victim_slot]),
        bit(6) | bit(7) | bit(12)
    );
    let artifact = state.artifacts.iter().find(|item| item.id == gear).unwrap();
    assert_eq!((artifact.sq, artifact.carried_by), (6, Some(victim)));
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn rack_uses_the_defending_bearers_controller_when_retaliating_for_zero() {
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].sq = 6;
    let bearer = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let bearer_slot = state.unit_index(bearer).unwrap();
    state.units[bearer_slot].temp_power = -3;
    equip(&mut state, 1, bearer, 6, "The Rack");
    let before = state.units[avatar_slot].life;
    let mut enclosed = state.clone();
    let enemy_avatar_slot = enclosed
        .unit_index(enclosed.players[1].avatar_unit_id)
        .unwrap();
    enclosed.units[enemy_avatar_slot].sq = 6;
    for (sq, site) in enclosed.sites.iter_mut().enumerate() {
        if sq != 6 {
            *site = None;
        }
    }
    attack(&mut enclosed, avatar, bearer);
    assert!(!enclosed.has_pending_response());
    assert_eq!(enclosed.units[avatar_slot].life, before - 1);
    assert_eq!(occupied_squares(&enclosed.units[avatar_slot]), bit(6));

    attack(&mut state, avatar, bearer);
    assert_eq!(state.action_player(), 1);
    act(
        &mut state,
        1,
        Action::ChooseEntityAt {
            entity_id: avatar,
            at: surface(7),
        },
    );
    assert_eq!(state.units[avatar_slot].life, before - 2);
    assert_eq!(occupied_squares(&state.units[avatar_slot]), bit(6) | bit(7));
}

fn wrapped_avatar() -> (GameState, u16, [u16; 2]) {
    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].sq = 9;
    state.units[0].sq = 2;
    let caster = state.units[0].id;
    equip(&mut state, 0, caster, 2, "Magellan Globe");
    let bearer = summon_token_at(&mut state, "Bosk Troll", 0, 9, Region::Surface).unwrap();
    let bearer_slot = state.unit_index(bearer).unwrap();
    state.units[bearer_slot].entered_turn = 0;
    equip(&mut state, 0, bearer, 9, "The Rack");
    for sq in [5, 10] {
        let slot = state.unit_index(bearer).unwrap();
        state.units[slot].tapped = false;
        state.units[slot].damage = 0;
        attack(&mut state, bearer, avatar);
        act(
            &mut state,
            0,
            Action::ChooseEntityAt {
                entity_id: avatar,
                at: surface(sq),
            },
        );
    }
    assert_eq!(
        occupied_squares(&state.units[avatar_slot]),
        bit(9) | bit(5) | bit(10)
    );
    let first = equip(&mut state, 1, avatar, 5, "Fail-not Bow");
    let second = equip(&mut state, 1, avatar, 10, "Bull Whip");
    (state, avatar, [first, second])
}

fn dispel_globe(state: &mut GameState) {
    assert!(state.edges_connected());
    state.players[0].hand.push(card("Dispel"));
    state.gain_mana(0, 5);
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(2),
            target_unit: None,
        },
    );
    assert!(!state.edges_connected());
    assert!(
        !state
            .artifacts
            .iter()
            .any(|artifact| artifact.card == card("Magellan Globe"))
    );
}

fn gear_at(state: &GameState, id: u16) -> (u8, Option<u16>) {
    let artifact = state
        .artifacts
        .iter()
        .find(|artifact| artifact.id == id)
        .unwrap();
    (artifact.sq, artifact.carried_by)
}

#[test]
fn rack_avatar_shrinks_to_a_chosen_largest_legal_remnant_and_preserves_cargo_portions() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar, [bow, whip]) = wrapped_avatar();
    let horse = summon_token_at(&mut state, "War Horse", 1, 9, Region::Surface).unwrap();
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].carried_by = Some(horse);
    for (sq, site) in state.sites.iter_mut().enumerate() {
        if ![2, 5, 6, 7, 9, 10].contains(&sq) {
            *site = None;
        }
    }
    dispel_globe(&mut state);
    assert_eq!(state.action_player(), 1);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    let choices = expand_actions_with(&state, 1, &registry);
    let horizontal = Action::ShrinkAvatar {
        unit_id: avatar,
        keep: bit(9) | bit(5),
        dest: surface(6),
    };
    let vertical = Action::ShrinkAvatar {
        unit_id: avatar,
        keep: bit(5) | bit(10),
        dest: surface(5),
    };
    assert!(choices.contains(&horizontal));
    assert!(choices.contains(&vertical));
    assert!(choices.iter().all(
        |action| matches!(action, Action::ShrinkAvatar { keep, .. } if keep.count_ones() == 2)
    ));
    assert_eq!(
        observe_for_policy(&state, 1u8.try_into().unwrap(), &registry).visible_choices,
        choices
    );
    let shape_before = occupied_squares(&state.units[state.unit_index(avatar).unwrap()]);
    let life_before = state.units[state.unit_index(avatar).unwrap()].life;
    let before = format!("{state:?}");
    for (player, illegal) in [
        (0, horizontal),
        (
            1,
            Action::ShrinkAvatar {
                unit_id: avatar,
                keep: bit(9),
                dest: surface(6),
            },
        ),
        (
            1,
            Action::ShrinkAvatar {
                unit_id: avatar,
                keep: bit(5) | bit(10),
                dest: surface(6),
            },
        ),
    ] {
        assert!(
            apply_action_with::<true, _>(&mut state, player, illegal, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }
    assert_eq!(shape_before, bit(9) | bit(5) | bit(10));
    assert_eq!(gear_at(&state, bow), (5, Some(avatar)));
    assert_eq!(gear_at(&state, whip), (10, Some(avatar)));

    let mut other = state.clone();
    act(&mut other, 1, vertical);
    let unit = &other.units[other.unit_index(avatar).unwrap()];
    assert_eq!(occupied_squares(unit), bit(5) | bit(10));
    assert_eq!((unit.sq, unit.life), (5, life_before));
    assert_eq!(unit.carried_by, None);
    assert_eq!(other.units[other.unit_index(horse).unwrap()].sq, 9);
    assert_eq!(gear_at(&other, bow), (5, Some(avatar)));
    assert_eq!(gear_at(&other, whip), (10, Some(avatar)));
    assert!(validate_world(View::new(&other)).is_ok());

    act(&mut state, 1, horizontal);
    let unit = &state.units[state.unit_index(avatar).unwrap()];
    assert_eq!(occupied_squares(unit), bit(6) | bit(7));
    assert_eq!((unit.sq, unit.life), (6, life_before));
    assert_eq!(unit.carried_by, None);
    assert_eq!(state.units[state.unit_index(horse).unwrap()].sq, 9);
    assert_eq!(gear_at(&state, bow), (7, Some(avatar)));
    assert_eq!(gear_at(&state, whip), (10, None));
    assert!(!state.has_pending_response());
    assert!(validate_world(View::new(&state)).is_ok());
    assert!(
        apply_action_with::<true, _>(&mut state, 1, horizontal, &registry, &mut vec![])
            .is_err()
    );
}

#[test]
fn rack_avatar_preserves_full_shape_when_nearest_places_exist_after_edge_loss() {
    let registry = StaticScriptRegistry::build();
    let (mut state, avatar, [bow, whip]) = wrapped_avatar();
    dispel_globe(&mut state);
    let place = |anchor_sq| Action::PlaceOversized { anchor_sq };
    assert_eq!(
        expand_actions_with(&state, 1, &registry),
        [place(5), place(8)]
    );
    act(&mut state, 1, place(8));
    let unit = &state.units[state.unit_index(avatar).unwrap()];
    assert_eq!(occupied_squares(unit), bit(8) | bit(9) | bit(14));
    assert_eq!(gear_at(&state, bow), (9, Some(avatar)));
    assert_eq!(gear_at(&state, whip), (14, Some(avatar)));
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn ranged_rack_waits_for_prevention_and_finishes_before_the_kite_step() {
    use sorcery_engine::engine::DamagePrevention;
    use sorcery_engine::grid::CardinalDirection;

    let mut state = realm();
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 7;
    state.units[victim_slot].ward = true;
    state.units[victim_slot].temp_power = 4;
    equip(&mut state, 1, victim, 7, "Plate of the Whale");

    let shooter = summon_token_at(&mut state, "Kite Archer", 0, 6, Region::Surface).unwrap();
    let shooter_slot = state.unit_index(shooter).unwrap();
    state.units[shooter_slot].entered_turn = 0;
    equip(&mut state, 0, shooter, 6, "The Rack");
    let life = state.units[victim_slot].life;

    act(
        &mut state,
        0,
        Action::ShootRanged {
            unit_id: shooter,
            direction: CardinalDirection::East,
        },
    );
    assert_eq!(state.action_player(), 1);
    assert_eq!(occupied_squares(&state.units[victim_slot]), bit(7));
    assert_eq!(state.units[victim_slot].life, life);
    let prevention = Action::ChooseDamagePrevention {
        unit_id: victim,
        effect: DamagePrevention::Spend(PreventionKind::Bearer),
    };
    act(&mut state, 1, prevention);
    assert_eq!(state.action_player(), 0);
    assert!(state.units[victim_slot].ward);
    let stretch = Action::ChooseEntityAt {
        entity_id: victim,
        at: surface(12),
    };
    let offers = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(offers.contains(&stretch));
    assert!(
        !offers
            .iter()
            .any(|action| matches!(action, Action::ChooseStep { .. }))
    );

    act(&mut state, 0, stretch);
    assert_eq!(state.units[victim_slot].life, life - 2);
    assert!(state.units[victim_slot].ward);
    assert_eq!(
        occupied_squares(&state.units[victim_slot]),
        bit(7) | bit(12)
    );
    act(
        &mut state,
        0,
        Action::ChooseStep {
            dest: Some(surface(11)),
        },
    );
    assert_eq!(state.units[shooter_slot].sq, 11);
    assert!(!state.has_pending_response());
}

struct DeckOutOnEntry;

impl ScriptRegistry for DeckOutOnEntry {
    fn site_movement(&self, card_id: CardId) -> Option<SiteMovementHook> {
        fn entered(
            state: &mut GameState,
            _: Site,
            unit_id: u16,
            from: Option<Loc>,
            at: Loc,
            _: bool,
        ) {
            if from.is_none() && at.sq == 12 {
                let controller = state.units[state.unit_index(unit_id).unwrap()].controller;
                sorcery_engine::engine::draw_spellbook(state, controller, 1);
            }
        }
        (card_id == card("Valley")).then_some(entered)
    }
}

#[test]
fn smite_retains_its_paid_card_until_the_rack_finishes() {
    let mut state = realm();
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 7;
    let caster = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    equip(&mut state, 0, caster, 6, "The Rack");
    let life = state.units[victim_slot].life;
    let power = state.unit_attack(&state.units[state.unit_index(caster).unwrap()]);

    state.players[0].hand.push(card("Smite"));
    let smite = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(victim),
    };
    let mut warded = state.clone();
    warded.units[victim_slot].ward = true;
    act(&mut warded, 0, smite);
    assert!(!warded.units[victim_slot].ward);
    assert_eq!(warded.units[victim_slot].life, life);
    assert!(!warded.has_pending_response());

    act(&mut state, 0, smite);
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.units[victim_slot].life, life - power);
    let stretch = Action::ChooseEntityAt {
        entity_id: victim,
        at: surface(12),
    };
    let mut terminal = state.clone();
    apply_action_with::<true, _>(&mut terminal, 0, stretch, &DeckOutOnEntry, &mut Vec::new())
        .unwrap();
    assert_eq!(terminal.winner, Some(0));
    assert_eq!(terminal.players[0].cemetery.as_slice(), &[card("Smite")]);
    assert!(!terminal.has_pending_response());

    act(&mut state, 0, stretch);
    assert_eq!(state.units[victim_slot].life, life - power - 2);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Smite")]);
    assert!(!state.has_pending_response());

    let mut evil = realm();
    let evil_caster = summon_token_at(&mut evil, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let demon =
        summon_token_at(&mut evil, "Greater Blood Demon", 1, 7, Region::Surface).unwrap();
    equip(&mut evil, 0, evil_caster, 6, "The Rack");
    evil.players[0].hand.push(card("Smite"));
    act(
        &mut evil,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: evil_caster,
            target_sq: None,
            target_unit: Some(demon),
        },
    );
    assert!(evil.unit_index(demon).is_none());
    assert_eq!(evil.players[1].banished, [card("Greater Blood Demon")]);
    assert!(evil.players[1].cemetery.is_empty());
    assert_eq!(evil.players[0].cemetery.as_slice(), &[card("Smite")]);
    assert!(!evil.has_pending_response());
}

#[test]
fn sturmgeist_stretches_the_caster_before_the_paid_magic_resolves() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    let caster = state.players[0].avatar_unit_id;
    let caster_slot = state.unit_index(caster).unwrap();
    state.units[caster_slot].sq = 6;
    let reactor = summon_token_at(&mut state, "Sturmgeist", 1, 6, Region::Surface).unwrap();
    equip(&mut state, 1, reactor, 6, "The Rack");
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    state.players[0].hand.push(card("Zap!"));
    let life = state.units[caster_slot].life;
    let cast = expand_actions_with(&state, 0, &StaticScriptRegistry::build())
        .into_iter()
        .find(|action| {
            matches!(action, Action::CastMagic {
            hand_idx: 0, caster_id, target_unit: Some(id), ..
        } if *caster_id == caster && *id == other)
        })
        .expect("Zap is offered against the other enemy");
    act(&mut state, 0, cast);

    assert_eq!(state.action_player(), 1);
    assert_eq!(state.units[caster_slot].life, life - 3);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.units[state.unit_index(other).unwrap()].damage, 0);
    act(
        &mut state,
        1,
        Action::ChooseEntityAt {
            entity_id: caster,
            at: surface(11),
        },
    );
    assert_eq!(state.units[caster_slot].life, life - 5);
    assert_eq!(state.units[state.unit_index(other).unwrap()].damage, 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
    assert!(!state.has_pending_response());
}

#[test]
fn smite_waits_for_redirect_and_prevention_before_the_rack() {
    use sorcery_engine::engine::DamagePrevention::{ReturnArtifact, Ward};

    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].sq = 7;
    let caster = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    equip(&mut state, 0, caster, 6, "The Rack");
    let bruins = [8, 12].map(|sq| summon_token_at(&mut state, "Bruin", 1, sq, Region::Surface).unwrap());
    let chosen = bruins[0];
    let chosen_slot = state.unit_index(chosen).unwrap();
    state.units[chosen_slot].ward = true;
    let helmet = equip(&mut state, 1, chosen, 8, "Goswhit Helmet");
    let smite = card("Smite");
    state.players[0].hand.push(smite);
    act(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id: caster, target_sq: None, target_unit: Some(avatar),
    });

    let registry = StaticScriptRegistry::build();
    let redirects = bruins.map(|unit_id| Action::ChooseDamageRedirect {
        from: avatar,
        choice: Some(DamageRedirect::Printed { unit_id }),
    });
    assert_eq!(expand_actions_with(&state, 1, &registry), redirects);
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, 1, redirects[0]);
    let shields = [Ward, ReturnArtifact { artifact_id: helmet }].map(|effect| Action::ChooseDamagePrevention {
        unit_id: chosen, effect,
    });
    assert_eq!(expand_actions_with(&state, 1, &registry), shields);
    assert!(apply_action_with::<false, _>(&mut state, 0, shields[1], &registry, &mut vec![]).is_err());
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, 1, shields[1]);

    assert!(state.units[chosen_slot].ward);
    assert_eq!(state.units[chosen_slot].damage, 0);
    assert_eq!(state.players[1].hand.as_slice(), &[card("Goswhit Helmet")]);
    assert_eq!(state.avatar_of(1).unwrap().life, 20);
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, 0, Action::ChooseEntityAt { entity_id: avatar, at: surface(12) });
    assert_eq!(state.avatar_of(1).unwrap().life, 18);
    assert_eq!(state.players[0].cemetery.as_slice(), &[smite]);
    assert!(!state.has_pending_response());
}

#[test]
fn sturmgeist_waits_for_the_redirect_receivers_prevention_before_resuming_magic() {
    use sorcery_engine::engine::DamagePrevention::{ReturnArtifact, Ward};

    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    let caster = state.players[0].avatar_unit_id;
    let caster_slot = state.unit_index(caster).unwrap();
    state.units[caster_slot].sq = 6;
    summon_token_at(&mut state, "Sturmgeist", 1, 6, Region::Surface).unwrap();
    let bruin = summon_token_at(&mut state, "Bruin", 0, 11, Region::Surface).unwrap();
    let bruin_slot = state.unit_index(bruin).unwrap();
    let helmet = equip(&mut state, 0, bruin, 11, "Goswhit Helmet");
    state.units[bruin_slot].ward = true;
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let target_slot = state.unit_index(other).unwrap();
    let spell = card("Zap!");
    state.players[0].hand.push(spell);
    act(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id: caster, target_sq: Some(7), target_unit: Some(other),
    });

    let registry = StaticScriptRegistry::build();
    let offers = [Ward, ReturnArtifact { artifact_id: helmet }].map(|effect| {
        Action::ChooseDamagePrevention { unit_id: bruin, effect }
    });
    assert_eq!(expand_actions_with(&state, 0, &registry), offers);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    assert_eq!(state.units[target_slot].damage, 0);
    assert!(state.players[0].cemetery.is_empty());

    act(&mut state, 0, offers[0]);
    assert_eq!(state.units[caster_slot].life, 20);
    assert_eq!(state.units[bruin_slot].damage, 0);
    assert!(!state.units[bruin_slot].ward);
    assert!(state.artifacts.iter().any(|artifact| artifact.id == helmet));
    assert_eq!(state.units[target_slot].damage, 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn grapple_shots_strike_stretches_the_avatar_it_dragged_the_ally_to() {
    use sorcery_engine::grid::CardinalDirection;
    let mut state = realm();
    state.gain_mana(0, 5);
    for (sq, name) in [(0, "Pond"), (1, "Pond"), (15, "Observatory"), (16, "Observatory"), (18, "Active Volcano"), (19, "Active Volcano")] {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 7;
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 5, Region::Surface).unwrap();
    equip(&mut state, 0, ally, 5, "The Rack");
    let life = state.units[victim_slot].life;
    let power = state.unit_attack(&state.units[state.unit_index(ally).unwrap()]);
    state.players[0].hand.push(card("Grapple Shot"));
    let cast = expand_actions_with(&state, 0, &StaticScriptRegistry::build())
        .into_iter()
        .find(|action| matches!(action, Action::CastMagic { target_unit: Some(id), .. } if *id == ally))
        .expect("Grapple Shot is offered on the ally");
    act(&mut state, 0, cast);
    act(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::East });

    let mut declined = state.clone();
    act(&mut declined, 0, Action::ChooseTarget { target_id: None });
    assert_eq!(declined.units[victim_slot].life, life);
    assert!(!declined.has_pending_response());

    act(&mut state, 0, Action::ChooseTarget { target_id: Some(victim) });
    assert_eq!(state.units[victim_slot].life, life - power);
    act(&mut state, 0, Action::ChooseEntityAt { entity_id: victim, at: surface(12) });
    assert_eq!(occupied_squares(&state.units[victim_slot]), bit(7) | bit(12));
    assert_eq!(state.units[victim_slot].life, life - power - 2);
    assert!(!state.has_pending_response());
}

#[test]
fn the_green_knights_deathrite_strike_stretches_the_avatar() {
    let mut state = realm();
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 7;
    let knight = summon_token_at(&mut state, "The Green Knight", 0, 6, Region::Surface).unwrap();
    equip(&mut state, 0, knight, 6, "The Rack");
    let life = state.units[victim_slot].life;
    let power = state.unit_attack(&state.units[state.unit_index(knight).unwrap()]);
    sorcery_engine::effects::kill_unit_id(&mut state, knight);
    sorcery_engine::engine::check_state_based(&mut state);
    let choose = Action::ChooseEntity { entity_id: Some(victim) };
    if expand_actions_with(&state, 0, &StaticScriptRegistry::build()).contains(&choose) {
        act(&mut state, 0, choose);
    }
    let victim_slot = state.unit_index(victim).unwrap();
    assert_eq!(state.units[victim_slot].life, life - power);
    act(&mut state, 0, Action::ChooseEntityAt { entity_id: victim, at: surface(12) });
    let victim_slot = state.unit_index(victim).unwrap();
    assert_eq!(state.units[victim_slot].life, life - power - 2);
    assert!(state.unit_index(knight).is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn sir_agravaines_second_strike_stretches_the_avatar_and_keeps_his_stealth() {
    let mut state = realm();
    let victim = state.players[1].avatar_unit_id;
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].sq = 7;
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let ally_slot = state.unit_index(ally).unwrap();
    state.units[ally_slot].entered_turn = 1;
    let knight = summon_token_at(&mut state, "Sir Agravaine", 0, 6, Region::Surface).unwrap();
    equip(&mut state, 0, knight, 6, "The Rack");
    let life = state.units[victim_slot].life;
    let power = |id| state.unit_attack(&state.units[state.unit_index(id).unwrap()]);
    let dealt = power(ally) + power(knight);
    attack(&mut state, ally, victim);
    let victim_slot = state.unit_index(victim).unwrap();
    assert_eq!(state.units[victim_slot].life, life - dealt);
    act(&mut state, 0, Action::ChooseEntityAt { entity_id: victim, at: surface(12) });
    let victim_slot = state.unit_index(victim).unwrap();
    assert_eq!(state.units[victim_slot].life, life - dealt - 2);
    assert!(state.units[state.unit_index(knight).unwrap()].stealth);
    assert!(!state.has_pending_response());
}
