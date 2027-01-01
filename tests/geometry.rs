//! Codex: oversized-units, enter, damage-grid and The Void FAQ.

use sorcery_engine::session::Player;
use sorcery_engine::engine::MovementTarget;
use sorcery_engine::engine::SiteTarget;
use sorcery_engine::engine::PullApartSource;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{
    geometry,
    observation::observe,
    query::{View, validate_world},
};
use sorcery_engine::effects::{EffectCtx, HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{CardinalDirection, Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state =
        create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, slot) in state.sites.iter_mut().enumerate() {
        *slot = Some(Site::played(card("Fertile Earth"), 0, sq as u8));
    }
    state.gain_mana(0, 20);
    state
}

fn minion(state: &mut GameState, name: &str, player: u8, at: Loc) -> u16 {
    let id = summon_token_at(state, name, player, at.sq, at.region).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn move_to(unit_id: u16, dest: Loc) -> Action {
    Action::MoveUnit { unit_id, dest }
}

#[track_caller]
fn act(state: &mut GameState, registry: &StaticScriptRegistry, action: Action) -> Vec<TraceHit> {
    assert!(
        expand_actions_with(state, 0, registry).contains(&action),
        "missing {action:?}"
    );
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, 0, action, registry, &mut trace).unwrap();
    trace
}

#[test]
fn giant_cast_can_anchor_on_an_opponents_site_and_occupies_every_part() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in [6, 7, 11] {
        state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    state.players[0].hand.push(card("Mountain Giant"));
    let cast = |sq| Action::CastMinion {
        hand_idx: 0,
        sq,
        region: Region::Surface,
    };
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&cast(9)));
    act(&mut state, &registry, cast(6));
    let giant = state
        .units
        .iter()
        .find(|unit| unit.card == card("Mountain Giant"))
        .unwrap();
    for player in [0u8, 1] {
        let observed = observe(&state, player.try_into().unwrap(), &registry);
        let footprint = observed
            .units
            .iter()
            .find(|unit| unit.id == giant.id)
            .unwrap();
        assert_eq!(footprint.location, surface(6));
        assert_eq!(
            footprint.occupied,
            Some([6, 7, 11, 12].map(surface).to_vec())
        );
    }
    for sq in [6, 7, 11, 12] {
        assert_eq!(
            View::new(&state)
                .units_at(surface(sq).try_into().unwrap())
                .filter(|unit| unit.id == giant.id)
                .count(),
            1
        );
    }
}

#[test]
fn giant_checks_every_crossed_edge_and_only_enters_new_sites() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    state.sites[7] = Some(Site::played(card("Perilous Bridge"), 0, 7));
    let step = move_to(giant, surface(11));
    // Codex, Traversing Borders. The Giant already straddles 7–12.
    // Its leading right portion would cross 12–17 for the first time.
    assert!(expand_actions_with(&state, 0, &registry).contains(&step));
    state.sites[12] = Some(Site::played(card("Perilous Bridge"), 0, 12));
    assert!(!expand_actions_with(&state, 0, &registry).contains(&step));
    let before = geometry::occupied_squares(unit(&state, giant));
    assert!(
        apply_action_with::<false, _>(&mut state, 0, step, &registry, &mut vec![]).is_err()
    );
    assert_eq!(geometry::occupied_squares(unit(&state, giant)), before);

    for sq in [12, 16] {
        state.sites[sq] = Some(Site::played(card("Briar Patch"), 1, sq as u8));
    }
    let trace = act(&mut state, &registry, step);
    assert_eq!(unit(&state, giant).damage, 1);
    assert_eq!(
        trace
            .iter()
            .filter(|event| event.card == card("Briar Patch")
                && matches!(event.hook_kind, HookKind::SiteMovement))
            .count(),
        1
    );
    assert_eq!(
        geometry::locations(&state, unit(&state, giant)).collect::<Vec<_>>(),
        [11, 12, 16, 17].map(surface)
    );
}

#[test]
fn nearby_modifier_resolves_once_and_grid_damage_resolves_per_location() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let banner = minion(&mut state, "House Arn Bannerman", 0, surface(12));
    assert_eq!(state.unit_attack(unit(&state, giant)), 9);
    let banner_slot = state.unit_index(banner).unwrap();
    state.units[banner_slot].sq = 13;
    assert_eq!(state.unit_attack(unit(&state, giant)), 9);

    let source = card("Fireball");
    sorcery_engine::effects::native_damage_cast(
        &mut state,
        &EffectCtx {
            source_card: source,
            source_unit: None,
            controller: 1,
            sq: 6,
            region: Region::Surface,
            target_unit: None,
            target_sq: Some(6),
        },
        sorcery_engine::effects::NativeCast::DeclaredDamage,
    );
    assert_eq!(unit(&state, giant).damage, 4 + 2 + 2);

    let enemy = minion(&mut state, "Skeleton", 1, surface(12));
    let avatar = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[avatar].sq = 19;
    let action = Action::AttackUnit {
        attacker_id: giant,
        target_id: enemy,
    };
    act(&mut state, &registry, action);
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn void_locations_overlap_for_magic_and_projectiles_and_allow_voidwalk_steps() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("The Void"), 1, 6));
    for sq in [2, 3] {
        state.sites[sq] = Some(Site::played(card("Deep Sea"), 0, sq as u8));
    }
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Arid Desert"), 0, sq as u8));
    }
    state.sites[7] = None;
    let caster = state.players[0].avatar_unit_id;
    let index = state.unit_index(caster).unwrap();
    state.units[index].sq = 6;
    let burrower = minion(
        &mut state,
        "Hounds of Ondaros",
        1,
        Loc {
            sq: 6,
            region: Region::Underground,
        },
    );
    let walker = minion(
        &mut state,
        "Hounds of Ondaros",
        0,
        Loc {
            sq: 6,
            region: Region::Underground,
        },
    );
    let target = minion(
        &mut state,
        "Hounds of Ondaros",
        1,
        Loc {
            sq: 7,
            region: Region::Void,
        },
    );
    let surface_units = View::new(&state)
        .units_at(surface(6).try_into().unwrap())
        .map(|unit| unit.id)
        .collect::<Vec<_>>();
    assert_eq!(surface_units, [caster]);

    state.players[0].hand.push(card("Shrink"));
    assert!(
        expand_actions_with(&state, 0, &registry).contains(&Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: Some(6),
            target_unit: Some(burrower),
        })
    );
    let move_out = move_to(walker, surface(5));
    assert!(expand_actions_with(&state, 0, &registry).contains(&move_out));

    let soldier = minion(&mut state, "Field Laborers", 0, surface(5));
    act(&mut state, &registry, move_to(soldier, surface(6)));
    assert!(state.unit_index(soldier).is_none());
    assert!(state.players[0].banished.contains(&card("Field Laborers")));

    state.remove_unit(state.unit_index(burrower).unwrap());
    state.players[0].hand.push(card("Firebolts"));
    act(
        &mut state,
        &registry,
        Action::CastMagic {
            hand_idx: 1,
            caster_id: caster,
            target_sq: None,
            target_unit: None,
        },
    );
    act(
        &mut state,
        &registry,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    );
    assert_eq!(unit(&state, target).damage, 3);
}

#[test]
fn oversized_attack_declares_one_shared_location() {
    use sorcery_engine::engine::AttackTarget;

    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let attacker_id = minion(&mut state, "Mountain Giant", 0, surface(6));
    let target_id = minion(&mut state, "Mountain Giant", 1, surface(7));
    let defender = minion(&mut state, "Bosk Troll", 1, surface(17));
    let attack = |at| Action::AttackUnitAt {
        attacker_id,
        target_id,
        at,
    };
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&attack(surface(7))));
    assert!(offers.contains(&attack(surface(12))));
    assert!(!offers.contains(&attack(surface(6))));
    assert!(!offers.contains(&Action::AttackUnit {
        attacker_id,
        target_id
    }));

    act(&mut state, &registry, attack(surface(12)));
    assert_eq!(
        state.pending_attack(),
        Some((
            attacker_id,
            AttackTarget::UnitAt {
                unit_id: target_id,
                at: surface(12)
            },
            surface(12)
        ))
    );
    assert!(
        expand_actions_with(&state, 1, &registry).contains(&Action::Defend {
            units: 1 << state.unit_index(defender).unwrap()
        })
    );
}

#[test]
fn giant_can_span_connected_edges_and_keeps_its_size_when_disabled() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.magellan_wrap = true;
    let giant = minion(&mut state, "Mountain Giant", 0, surface(8));
    act(&mut state, &registry, move_to(giant, surface(9)));
    let giant_slot = state.unit_index(giant).unwrap();
    state.units[giant_slot].silenced = true;
    state.units[giant_slot].disabled = true;
    assert_eq!(
        geometry::locations(&state, &state.units[giant_slot]).collect::<Vec<_>>(),
        [9, 5, 14, 10].map(surface),
    );
}

#[test]
fn giant_chooses_a_nearest_legal_placement_when_connected_edges_close() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.magellan_wrap = true;
    let giant = minion(&mut state, "Mountain Giant", 0, surface(9));
    state.magellan_wrap = false;
    sorcery_engine::engine::check_state_based(&mut state);
    let place = |anchor_sq| Action::PlaceOversized { anchor_sq };
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [place(5), place(8)]
    );
    assert!(sorcery_engine::engine::apply_action_without_hooks(&mut state, 1, place(8)).is_err());
    assert!(sorcery_engine::engine::apply_action_without_hooks(&mut state, 0, place(7)).is_err());
    act(&mut state, &registry, place(5));
    assert_eq!(unit(&state, giant).sq, 5);
    assert!(!state.has_pending_response());
}

#[test]
fn giant_moves_its_bow_on_the_same_portion_and_shoots_from_a_chosen_square() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let unit_id = minion(&mut state, "Mountain Giant", 0, surface(6));
    let artifact_id = state.alloc_id();
    state.artifacts.push(sorcery_engine::state::Artifact {
        id: artifact_id,
        card: card("Fail-not Bow"),
        owner: 0,
        controller: 0,
        sq: 12,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    act(
        &mut state,
        &registry,
        Action::PickUp {
            unit_id,
            artifact_id,
        },
    );
    assert_eq!(state.artifacts[0].sq, 12);
    let mut moved = state.clone();
    act(&mut moved, &registry, move_to(unit_id, surface(7)));
    assert_eq!(moved.artifacts[0].sq, 13);
    let victim = minion(&mut state, "Foot Soldier", 1, surface(13));
    act(
        &mut state,
        &registry,
        Action::ShootRanged {
            unit_id,
            direction: CardinalDirection::East,
        },
    );
    let origin = |sq| Action::ChooseProjectileOrigin { sq };
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [6, 7, 11, 12].map(origin)
    );
    assert!(sorcery_engine::engine::apply_action_without_hooks(&mut state, 0, origin(13)).is_err());
    act(&mut state, &registry, origin(12));
    assert!(state.unit_index(victim).is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn giant_cargo_changes_region_with_its_portion() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    let opponent = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[opponent].sq = 4;
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let slot = state.unit_index(giant).unwrap();
    state.units[slot].extra_keywords = Keywords(Keywords::VOIDWALK);
    state.sites[7] = None;
    let void = Loc {
        sq: 7,
        region: Region::Void,
    };
    let bow = card("Fail-not Bow");
    state.players[0].hand.push(bow);
    let equip = |at| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Equip { unit_id: giant, at },
    };
    let invalid = equip(surface(7));
    let cast = equip(void);
    let previous = format!("{state:?}");
    assert!(!expand_actions_with(&state, 0, &registry).contains(&invalid));
    assert!(
        apply_action_with::<false, _>(&mut state, 0, invalid, &registry, &mut vec![]).is_err()
    );
    assert_eq!(format!("{state:?}"), previous);
    act(&mut state, &registry, cast);

    let item_id = state.artifacts[0].id;
    let assert_cargo = |state: &GameState, at: Loc, carrier| {
        assert!(validate_world(View::new(state)).is_ok());
        let item = &state.artifacts[0];
        assert_eq!(
            (item.id, item.sq, item.region, item.carried_by),
            (item_id, at.sq, at.region, carrier),
        );
        let view = sorcery_engine::ecs::observation::observe_for_policy(
            state,
            1.try_into().unwrap(),
            &registry,
        );
        assert_eq!(view.artifacts[0].location, at);
    };
    assert_cargo(&state, void, Some(giant));
    let mut invalid_world = state.clone();
    invalid_world.artifacts[0].region = Region::Surface;
    assert!(validate_world(View::new(&invalid_world)).is_err());

    let mut pickup = state.clone();
    act(
        &mut pickup,
        &registry,
        Action::Drop {
            unit_id: giant,
            artifact_id: item_id,
        },
    );
    assert_cargo(&pickup, void, None);
    act(
        &mut pickup,
        &registry,
        Action::PickUp {
            unit_id: giant,
            artifact_id: item_id,
        },
    );
    assert_cargo(&pickup, void, Some(giant));

    let mut pushed = state.clone();
    pushed.players[0].hand.push(card("Windblast"));
    let caster_id = pushed.players[0].avatar_unit_id;
    let wind = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::North)),
    };
    // A push cannot take even one portion from the void onto a site.
    let mut blocked = pushed.clone();
    act(&mut blocked, &registry, wind);
    assert_eq!(unit(&blocked, giant).sq, 6);
    assert_cargo(&blocked, void, Some(giant));

    // With the right column entirely in the void the same push is legal.
    pushed.sites[12] = None;
    pushed.sites[17] = None;
    act(&mut pushed, &registry, wind);
    assert_eq!(unit(&pushed, giant).sq, 11);
    assert_cargo(&pushed, Loc { sq: 12, region: Region::Void }, Some(giant));

    // The Giant can change regions under its own movement with Voidwalk.
    act(&mut state, &registry, move_to(giant, surface(11)));
    assert_cargo(&state, surface(12), Some(giant));
    state.units[slot].tapped = false;
    act(&mut state, &registry, move_to(giant, surface(6)));
    assert_cargo(&state, void, Some(giant));
}

#[test]
fn rift_valley_leaves_oversized_occupants_and_their_cargo_in_place() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let giant_slot = state.unit_index(giant).unwrap();
    state.units[giant_slot].extra_keywords = Keywords(Keywords::VOIDWALK);
    let carrier = minion(&mut state, "Beast of Burden", 0, surface(6));
    state.sites[7] = None;
    let aura_mask = [6, 7, 11, 12]
        .into_iter()
        .fold(0, |mask, sq| mask | sorcery_engine::grid::bit(sq));
    let aura_id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        id: aura_id,
        owner: 0,
        controller: 0,
        card: card("Drought"),
        sq_mask: aura_mask,
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: None,
    });

    let caster_id = state.players[0].avatar_unit_id;
    for (name, at) in [
        (
            "Fail-not Bow",
            Loc {
                sq: 7,
                region: Region::Void,
            },
        ),
        ("Bull Whip", surface(6)),
    ] {
        state.players[0].hand.push(card(name));
        act(
            &mut state,
            &registry,
            Action::CastSpell {
                source: CastSource::Hand(0),
                caster_id,
                target: CastTarget::Equip { unit_id: giant, at },
            },
        );
    }

    act(
        &mut state,
        &registry,
        Action::PickUpCargo {
            unit_id: carrier,
            artifacts: 0,
            units: 1 << giant_slot,
        },
    );
    assert_eq!(unit(&state, giant).carried_by, Some(carrier));

    state.players[0].hand.push(card("Rift Valley"));
    let trace = act(
        &mut state,
        &registry,
        Action::PullApart {
            source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
            sq: 6,
            direction: CardinalDirection::East,
        },
    );
    assert!(trace.iter().any(|hit| matches!(
        hit.hook_kind,
        HookKind::SiteShift { from: 6, to: 7, .. }
    )));
    assert_eq!(state.sites[6].unwrap().card, card("Rift Valley"));
    assert_eq!(state.sites[7].unwrap().card, card("Fertile Earth"));
    assert_eq!(
        (unit(&state, giant).sq, unit(&state, giant).carried_by),
        (6, Some(carrier)),
    );
    assert_eq!(unit(&state, carrier).sq, 7);
    assert_eq!(state.auras[0].sq_mask, aura_mask);
    for (item, square) in state.artifacts.iter().zip([7, 6]) {
        assert_eq!(
            (item.sq, item.region, item.carried_by),
            (square, Region::Surface, Some(giant)),
        );
    }
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn cloud_city_flies_with_normal_occupants_and_banishes_the_stranded_giant() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Cloud City"), 0, 6));
    for sq in [10u8, 11] {
        state.sites[sq as usize] = Some(Site::played(card("Windmill"), 0, sq));
    }
    state.sites[1] = None;
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let soldier = minion(&mut state, "Foot Soldier", 0, surface(6));
    let megamoeba = minion(&mut state, "Megamoeba", 0, surface(6));
    let voidwalker = minion(
        &mut state,
        "Wills-o'-the-Wisp",
        1,
        Loc {
            sq: 1,
            region: Region::Void,
        },
    );
    let caster_id = state.players[0].avatar_unit_id;
    for (name, unit_id) in [("Bull Whip", soldier), ("Fail-not Bow", giant)] {
        state.players[0].hand.push(card(name));
        let equip = if unit_id == giant {
            Action::CastSpell {
                source: CastSource::Hand(0),
                caster_id,
                target: CastTarget::Equip {
                    unit_id,
                    at: surface(6),
                },
            }
        } else {
            Action::CastCarriedArtifact { hand_idx: 0, unit_id }
        };
        act(&mut state, &registry, equip);
    }
    let aura_mask = [6, 7, 11, 12]
        .into_iter()
        .fold(0, |mask, sq| mask | sorcery_engine::grid::bit(sq));
    let aura_id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        id: aura_id,
        owner: 0,
        controller: 0,
        card: card("Drought"),
        sq_mask: aura_mask,
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: None,
    });

    let fly = Action::ActivateSite { sq: 6, target: SiteTarget::Destination(1) };
    let view = sorcery_engine::ecs::observation::observe_for_policy(
        &state,
        0.try_into().unwrap(),
        &registry,
    );
    assert!(view.visible_choices.contains(&fly));
    let unchanged = format!("{state:?}");
    assert!(apply_action_with::<false, _>(&mut state, 1, fly, &registry, &mut vec![]).is_err());
    assert_eq!(format!("{state:?}"), unchanged);
    let trace = act(&mut state, &registry, fly);
    assert!(trace.iter().any(|hit| matches!(
        hit.hook_kind,
        HookKind::SiteShift { from: 6, to: 1, .. }
    )));
    assert!(trace.iter().all(|hit| !matches!(
        hit.hook_kind,
        HookKind::MovementStep { .. }
    )));
    assert!(state.sites[6].is_none());
    assert_eq!(state.sites[1].unwrap().card, card("Cloud City"));
    for unit_id in [soldier, megamoeba, voidwalker] {
        let occupant = unit(&state, unit_id);
        assert_eq!((occupant.sq, occupant.region), (1, Region::Surface));
    }
    assert!(state.unit_index(giant).is_none());
    assert!(state.players[0].banished.contains(&card("Mountain Giant")));
    let bow = state.artifacts.iter().find(|item| item.card == card("Fail-not Bow")).unwrap();
    assert_eq!((bow.sq, bow.region, bow.carried_by), (6, Region::Void, None));
    assert_eq!(state.auras[0].sq_mask, aura_mask);
    let item = state.artifacts[0];
    assert_eq!(
        (item.sq, item.region, item.carried_by),
        (1, Region::Surface, Some(soldier)),
    );
    assert!(validate_world(View::new(&state)).is_ok());

    let return_flight = Action::ActivateSite { sq: 1, target: SiteTarget::Destination(6) };
    let unchanged = format!("{state:?}");
    for rejected in [fly, return_flight] {
        assert!(!expand_actions_with(&state, 0, &registry).contains(&rejected));
        assert!(
            apply_action_with::<false, _>(&mut state, 0, rejected, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), unchanged);
    }
    state.turn += 2;
    act(&mut state, &registry, return_flight);
    assert_eq!(state.sites[6].unwrap().card, card("Cloud City"));
}

#[test]
fn cloud_city_requires_an_empty_nearby_square_and_preserves_edge_of_the_world() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Edge of the World"), 1, 0));
    state.sites[1] = None;
    state.sites[4] = None;
    state.sites[6] = Some(Site::played(card("Cloud City"), 0, 6));
    for sq in [10u8, 11] {
        state.sites[sq as usize] = Some(Site::played(card("Windmill"), 0, sq));
    }
    state.sites[7] = Some(Site::played(card("The Void"), 1, 7));
    assert!(expand_actions_with(&state, 0, &registry)
        .iter()
        .all(|action| !matches!(action, Action::ActivateSite { target: SiteTarget::Destination(_), .. })));
    let unchanged = format!("{state:?}");
    for dest_sq in [1, 4, 7, u8::MAX] {
        let fly = Action::ActivateSite { sq: 6, target: SiteTarget::Destination(dest_sq) };
        assert!(
            apply_action_with::<false, _>(&mut state, 0, fly, &registry, &mut vec![]).is_err()
        );
        assert_eq!(format!("{state:?}"), unchanged);
    }
    state.sites[5] = None;
    let fly = Action::ActivateSite { sq: 6, target: SiteTarget::Destination(1) };
    assert!(expand_actions_with(&state, 0, &registry).contains(&fly));
    let knockers = minion(&mut state, "Bluecap Knockers", 1, surface(6));
    assert!(!expand_actions_with(&state, 0, &registry).contains(&fly));
    let slot = state.unit_index(knockers).unwrap();
    state.units[slot].silenced = true;
    act(&mut state, &registry, fly);
    assert_eq!(unit(&state, knockers).sq, 1);
}

#[test]
fn atlas_wanderers_swaps_adjacent_sites_and_preserves_large_footprints() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Pond"), 1, 7));
    state.sites[7].as_mut().unwrap().ward = true;
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let beast = minion(&mut state, "Beast of Burden", 0, surface(7));
    let rider = minion(&mut state, "Foot Soldier", 0, surface(7));
    let rider_slot = state.unit_index(rider).unwrap();
    state.units[rider_slot].carried_by = Some(beast);
    for (name, sq, carrier) in [("Bull Whip", 7, rider), ("Fail-not Bow", 7, giant)] {
        let id = state.alloc_id();
        state.artifacts.push(sorcery_engine::state::Artifact {
            id,
            card: card(name),
            owner: 0,
            controller: 0,
            sq,
            region: Region::Surface,
            carried_by: Some(carrier),
            tapped: false,
            facing: 0,
        });
    }
    let aura_mask = [6, 7, 11, 12]
        .into_iter()
        .fold(0, |mask, sq| mask | sorcery_engine::grid::bit(sq));
    let aura_id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        id: aura_id,
        owner: 0,
        controller: 0,
        card: card("Drought"),
        sq_mask: aura_mask,
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: None,
    });
    let wanderers = card("Atlas Wanderers");
    state.players[0].hand.push(wanderers);
    act(
        &mut state,
        &registry,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    let swap = |target_sq| Action::ChooseSiteGenesisTarget {
        source_sq: 6,
        target_sq,
    };
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [1, 5, 7, 11].map(swap)
    );
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    let view = sorcery_engine::ecs::observation::observe_for_policy(
        &state,
        0.try_into().unwrap(),
        &registry,
    );
    assert_eq!(view.visible_choices, [1, 5, 7, 11].map(swap));
    let before = format!("{state:?}");
    for (player, action) in [(1, swap(7)), (0, swap(12)), (0, swap(u8::MAX))] {
        assert!(
            apply_action_with::<false, _>(&mut state, player, action, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }

    let trace = act(&mut state, &registry, swap(7));
    let source = state.sites[7].unwrap();
    let destination = state.sites[6].unwrap();
    assert_eq!(
        (source.card, source.owner, source.sq),
        (card("Fertile Earth"), 0, 7)
    );
    assert_eq!(
        (
            destination.card,
            destination.owner,
            destination.sq,
            destination.ward
        ),
        (card("Pond"), 1, 6, true)
    );
    let atlas = state
        .units
        .iter()
        .find(|unit| unit.card == wanderers)
        .unwrap();
    assert_eq!(atlas.sq, 7);
    assert_eq!(unit(&state, giant).sq, 6);
    assert_eq!(unit(&state, beast).sq, 6);
    assert_eq!(
        (unit(&state, rider).sq, unit(&state, rider).carried_by),
        (6, Some(beast))
    );
    assert_eq!(
        (state.artifacts[0].sq, state.artifacts[0].carried_by),
        (6, Some(rider))
    );
    assert_eq!(
        (state.artifacts[1].sq, state.artifacts[1].carried_by),
        (7, Some(giant))
    );
    assert_eq!(state.auras[0].sq_mask, aura_mask);
    assert!(validate_world(View::new(&state)).is_ok());
    assert_eq!(
        trace
            .iter()
            .filter(|hit| hit.hook_kind == HookKind::Genesis && hit.card == wanderers)
            .count(),
        1
    );
    assert_eq!(
        trace
            .iter()
            .filter(|hit| matches!(hit.hook_kind, HookKind::SiteShift { .. }))
            .count(),
        2
    );
    assert!(!state.has_pending_response());
    let settled = format!("{state:?}");
    assert!(
        apply_action_with::<false, _>(&mut state, 0, swap(7), &registry, &mut vec![]).is_err()
    );
    assert_eq!(format!("{state:?}"), settled);
}

#[test]
fn atlas_wanderers_respects_site_anchors_and_finishes_with_no_legal_swap() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Bedrock"), 1, 1));
    state.sites[7] = Some(Site::played(card("Edge of the World"), 1, 7));
    state.sites[8] = None;
    minion(&mut state, "Bluecap Knockers", 1, surface(5));
    let wanderers = card("Atlas Wanderers");
    state.players[0].hand.push(wanderers);
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 6,
        region: Region::Surface,
    };

    let mut blocked = state.clone();
    minion(&mut blocked, "Bluecap Knockers", 1, surface(11));
    act(&mut blocked, &registry, cast);
    assert!(!blocked.has_pending_response());
    assert_eq!(blocked.sites[7].unwrap().card, card("Edge of the World"));
    assert!(
        blocked
            .units
            .iter()
            .any(|unit| unit.card == wanderers && unit.sq == 6)
    );

    act(&mut state, &registry, cast);
    let swap = Action::ChooseSiteGenesisTarget {
        source_sq: 6,
        target_sq: 11,
    };
    assert_eq!(expand_actions_with(&state, 0, &registry), [swap]);
    act(&mut state, &registry, swap);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == wanderers && unit.sq == 11)
    );
    assert!(!state.has_pending_response());
}

#[test]
fn atlas_wanderers_finishes_its_original_arrival_after_the_swap() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let pit = card("Bottomless Pit");
    state.sites[6] = Some(Site::played(pit, 0, 6));
    state.sites[6].as_mut().unwrap().entered_at = 1;
    let wanderers = card("Atlas Wanderers");
    state.players[0].hand.push(wanderers);
    act(
        &mut state,
        &registry,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    let unit_id = state
        .units
        .iter()
        .find(|unit| unit.card == wanderers)
        .unwrap()
        .id;
    act(&mut state, &registry, Action::OrderGenesis { unit_id });
    act(
        &mut state,
        &registry,
        Action::ChooseSiteGenesisTarget {
            source_sq: 6,
            target_sq: 7,
        },
    );
    assert_eq!(state.sites[7].unwrap().card, pit);
    assert!(!state.has_pending_response());
    assert!(!state.units.iter().any(|unit| unit.card == wanderers));
    assert!(state.players[0].cemetery.contains(&wanderers));
}

#[test]
fn giant_equips_at_an_explicit_portion_and_retains_it_after_moving() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Valley"), 1, 12));
    let giant = minion(&mut state, "Mountain Giant", 0, surface(6));
    let enemy = minion(&mut state, "Mountain Giant", 1, surface(6));
    let caster_id = state.players[0].avatar_unit_id;
    let bow = card("Fail-not Bow");
    state.players[0].hand.push(bow);
    let equip = |unit_id, at| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Equip { unit_id, at },
    };
    let expected = [6, 7, 11, 12].map(|sq| equip(giant, surface(sq)));
    let offers = expand_actions_with(&state, 0, &registry);
    let for_giant = |action: &Action| matches!(action, Action::CastSpell { target: CastTarget::Equip { unit_id, .. }, .. } if *unit_id == giant);
    assert_eq!(
        offers.iter().copied().filter(for_giant).collect::<Vec<_>>(),
        expected
    );
    let view = |state: &GameState, player: u8| {
        sorcery_engine::ecs::observation::observe_for_policy(
            state,
            player.try_into().unwrap(),
            &registry,
        )
    };
    assert_eq!(
        view(&state, 0)
            .visible_choices
            .into_iter()
            .filter(for_giant)
            .collect::<Vec<_>>(),
        expected
    );
    assert!(!view(&state, 1).visible_choices.iter().any(for_giant));

    for action in [
        equip(giant, surface(13)),
        equip(
            giant,
            Loc {
                sq: 12,
                region: Region::Underground,
            },
        ),
        equip(giant, surface(u8::MAX)),
        equip(enemy, surface(12)),
    ] {
        assert!(!offers.contains(&action));
        let before = format!("{state:?}");
        assert!(
            apply_action_with::<false, _>(&mut state, 0, action, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }

    for (action, sq) in expected.into_iter().zip([6, 7, 11, 12]) {
        let mut branch = state.clone();
        let mana = branch.available_mana(0);
        act(&mut branch, &registry, action);
        assert!(branch.players[0].hand.is_empty());
        assert_eq!(
            branch.available_mana(0),
            mana - u16::from(bow.def().cost.unwrap())
        );
        let item = branch.artifacts[0];
        assert_eq!(
            (item.card, item.sq, item.region, item.carried_by),
            (bow, sq, Region::Surface, Some(giant))
        );
        assert_eq!(view(&branch, 1).artifacts[0].location, surface(sq));
        let mut moved = branch.clone();
        act(&mut moved, &registry, move_to(giant, surface(7)));
        assert_eq!(moved.artifacts[0].sq, sq + 1);
        act(
            &mut branch,
            &registry,
            Action::Drop {
                unit_id: giant,
                artifact_id: item.id,
            },
        );
        assert_eq!(
            (branch.artifacts[0].sq, branch.artifacts[0].carried_by),
            (sq, None)
        );
    }

    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: giant,
        },
        &registry,
        &mut vec![],
    )
    .unwrap();
    assert_eq!(
        (state.artifacts[0].sq, state.artifacts[0].carried_by),
        (6, Some(giant))
    );
}

fn enchantress(owner: u8) -> (GameState, u16) {
    let mut s = realm();
    s.units[0].card = card("Enchantress");
    for sq in 0..10 {
        s.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let id = s.alloc_id();
    s.auras.push(sorcery_engine::state::Aura {
        mesmerism: None,
        id,
        card: card("Flood"),
        owner,
        controller: owner,
        sq_mask: (1 << 6) | (1 << 7) | (1 << 11) | (1 << 12),
        entered_turn: 1,
        entered_at: 1,
        border: None,
        animation: None,
        copied_from: None,
    });
    (s, id)
}

#[test]
fn enchantress_preserves_the_aura_through_movement_and_next_turn_expiry() {
    use sorcery_engine::engine::{DeckChoice, apply_action_without_hooks};
    let registry = StaticScriptRegistry::build();
    let (mut s, id) = enchantress(0);
    s.players[0].hand.push(card("Mountain Giant"));
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 11,
        region: Region::Surface,
    };
    act(&mut s, &registry, cast);
    assert!(s.players[0].hand.is_empty());
    assert_eq!(s.units.len(), 2);
    let animate = Action::AnimateAura { aura_id: Some(id) };
    assert!(apply_action_without_hooks(&mut s, 1, animate).is_err());
    assert!(apply_action_without_hooks(&mut s, 0, Action::AnimateAura { aura_id: Some(777) }).is_err());
    let mut declined = s.clone();
    act(
        &mut declined,
        &registry,
        Action::AnimateAura { aura_id: None },
    );
    assert_eq!(declined.units.len(), 3);
    act(&mut s, &registry, animate);
    assert_eq!(s.units.len(), 4);
    let stats = View::new(&s)
        .effective_unit(id.try_into().unwrap())
        .unwrap();
    assert_eq!(stats.attack, card("Flood").def().cost.unwrap() as i16);
    act(&mut s, &registry, move_to(id, surface(7)));
    let mask = (1 << 7) | (1 << 8) | (1 << 12) | (1 << 13);
    assert_eq!(s.auras[0].sq_mask, mask);
    s.players[1].atlas.push(card("Valley"));
    s.players[0].atlas.push(card("Pond"));
    apply_action_without_hooks(&mut s, 0, Action::EndTurn).unwrap();
    assert!(s.unit_index(id).is_some());
    apply_action_without_hooks(
        &mut s,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    )
    .unwrap();
    apply_action_without_hooks(&mut s, 1, Action::EndTurn).unwrap();
    assert!(s.unit_index(id).is_none());
    assert_eq!(s.auras[0].animation, None);
    assert_eq!(s.auras[0].sq_mask, mask);
    assert!(s.players[0].cemetery.is_empty());
}

#[test]
fn simulacrum_copies_an_animated_enemy_aura_around_the_declared_location() {
    let registry = StaticScriptRegistry::build();
    let (mut s, id) = enchantress(1);
    let physical = card("Selfsame Simulacrum");
    s.players[0].hand.push(physical);
    act(
        &mut s,
        &registry,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    act(&mut s, &registry, Action::AnimateAura { aura_id: Some(id) });
    assert_eq!(unit(&s, id).controller, 1);
    act(
        &mut s,
        &registry,
        Action::ChooseEntity { entity_id: Some(id) },
    );
    let place = |anchor_sq| Action::PlaceAuraCopy { anchor_sq };
    assert_eq!(
        expand_actions_with(&s, 0, &registry),
        [0, 1, 5, 6].map(place)
    );
    assert!(sorcery_engine::engine::apply_action_without_hooks(&mut s, 0, place(7)).is_err());
    act(&mut s, &registry, place(1));
    assert_eq!(s.units.len(), 3);
    let copy = s.auras[1];
    assert_eq!(copy.card, card("Flood"));
    assert_eq!(copy.copied_from, Some(physical));
    assert_eq!(copy.animation, None);
    assert_eq!(copy.controller, 0);
    assert_eq!(copy.sq_mask, (1 << 1) | (1 << 2) | (1 << 6) | (1 << 7));
    assert!(!s.has_pending_response());
}

#[test]
fn deathspeaker_simulacrum_places_and_banishes_the_animated_aura_copy_only() {
    use sorcery_engine::engine::DeckChoice;
    let registry = StaticScriptRegistry::build();
    let (mut state, source) = enchantress(1);
    let caster = state.players[0].avatar_unit_id;
    let other = state.players[1].avatar_unit_id;
    let index = state.unit_index(caster).unwrap();
    state.units[index].card = card("Deathspeaker");
    let index = state.unit_index(other).unwrap();
    state.units[index].card = card("Enchantress");
    state.units[index].sq = 3;
    state.units[index].region = Region::Surface;
    for sq in [2, 3, 4] {
        state.sites[sq] = Some(Site::played(card("Pond"), 1, sq as u8));
    }
    state.active_player = 1;
    state.players[1].hand.push(card("Toolbox"));
    let opponent_step = |state: &mut GameState, action| {
        assert!(expand_actions_with(state, 1, &registry).contains(&action));
        apply_action_with::<false, _>(state, 1, action, &registry, &mut vec![]).unwrap();
    };
    opponent_step(
        &mut state,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: other,
        },
    );
    opponent_step(&mut state, Action::AnimateAura { aura_id: Some(source) });
    state.players[0].atlas.push(card("Pond"));
    opponent_step(&mut state, Action::EndTurn);
    act(&mut state, &registry, Action::DrawChoice { deck: DeckChoice::Atlas });
    assert!(state.unit_index(source).is_some());
    let physical = card("Selfsame Simulacrum");
    state.players[1].cemetery.push(physical);
    act(
        &mut state,
        &registry,
        Action::CastSpell {
            source: CastSource::BanishForCopy { owner: 1, index: 0 },
            caster_id: caster,
            target: CastTarget::minion(Loc {
                sq: 6,
                region: Region::Surface,
            }),
        },
    );
    act(
        &mut state,
        &registry,
        Action::ChooseEntity { entity_id: Some(source) },
    );
    let place = |anchor_sq| Action::PlaceAuraCopy { anchor_sq };
    assert_eq!(expand_actions_with(&state, 0, &registry), [0, 1, 5, 6].map(place));
    assert_eq!(state.players[1].banished.as_slice(), &[physical]);
    assert_eq!(state.auras.len(), 1);
    let copy_id = state.next_id;
    act(&mut state, &registry, place(1));
    assert_eq!(state.next_id, copy_id + 1);
    assert_eq!(state.auras.len(), 1);
    assert_eq!(state.auras[0].id, source);
    assert!(state.unit_index(source).is_some());
    assert_eq!(state.players[1].banished.as_slice(), &[physical]);
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.players[0].banished.is_empty());
    assert!(!state.has_pending_response());
}

#[test]
fn dispel_removes_both_components_once_even_when_animation_precedes_resolution() {
    let registry = StaticScriptRegistry::build();
    let (mut s, id) = enchantress(1);
    s.players[0].hand.push(card("Dispel"));
    let caster_id = s.players[0].avatar_unit_id;
    act(
        &mut s,
        &registry,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(7),
            target_unit: None,
        },
    );
    assert_eq!(s.auras.len(), 1);
    assert!(s.players[0].cemetery.is_empty());
    act(&mut s, &registry, Action::AnimateAura { aura_id: Some(id) });
    assert!(s.unit_index(id).is_none());
    assert!(s.auras.is_empty());
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Dispel")]);
    assert_eq!(s.players[1].cemetery.as_slice(), [card("Flood")]);
    assert!(!s.has_pending_response());
}

#[test]
fn stranded_giant_dies_when_neither_side_can_hold_it() {
    let mut s = realm();
    s.magellan_wrap = true;
    let id = minion(&mut s, "Mountain Giant", 0, surface(9));
    for i in 0..20 {
        if ![2, 5, 9, 10, 14, 17].contains(&i) {
            s.sites[i] = None;
        }
    }
    s.magellan_wrap = false;
    sorcery_engine::engine::check_state_based(&mut s);
    assert!(s.unit_index(id).is_none());
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Mountain Giant")]);
    assert!(!s.has_pending_response());
}

#[test]
fn expansion_reaches_from_old_parts_and_counts_each_depth_once() {
    let mut state = realm();
    let id = minion(&mut state, "Megamoeba", 0, surface(6));
    let registry = StaticScriptRegistry::build();
    assert_eq!(state.unit_power(unit(&state, id)), 1);
    act(&mut state, &registry, move_to(id, surface(7)));
    assert_eq!(state.unit_power(unit(&state, id)), 2);
    let slot = state.unit_index(id).unwrap();
    state.units[slot].tapped = false;
    act(&mut state, &registry, move_to(id, surface(5)));
    assert_eq!(geometry::occupied_squares(unit(&state, id)), (1 << 5) | (1 << 6) | (1 << 7));
    for at in [surface(17), surface(6), Loc { sq: 6, region: Region::Underground }] {
        sorcery_engine::effects::move_unit_to(&mut state, id, at.sq, at.region);
    }
    let row = unit(&state, id);
    assert_eq!(state.unit_power(row), 5);
    assert!(geometry::occupies(&state, row, surface(6)));
    assert!(geometry::occupies(&state, row, surface(17)));
    let mut silent = *row;
    silent.silenced = true;
    assert_eq!(state.unit_power(&silent), 0);
    assert_eq!(geometry::locations(&state, &silent).count(), 5);
}

// Megamoeba "moves by extending a single pseudopod from any part of itself." FAQ: it can move an artifact it carries
// by declaring a movement to a location it already occupies. The rest of its body stays, with what it carries.
#[test]
fn a_pseudopod_takes_an_artifact_only_from_the_part_it_starts_from() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let id = minion(&mut state, "Megamoeba", 0, surface(5));
    act(&mut state, &registry, move_to(id, surface(10)));
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 5, Region::Surface, Some(id));
    // Only the part on 10 is next to 15. Only the part on 5 is next to 0 and 6.
    for (to, whip) in [(15, 5), (0, 0), (6, 0)] {
        let slot = state.unit_index(id).unwrap();
        state.units[slot].tapped = false;
        act(&mut state, &registry, move_to(id, surface(to)));
        assert_eq!((state.artifacts[0].sq, state.artifacts[0].carried_by), (whip, Some(id)), "to {to}");
    }
    // A part goes underground and the artifact stays on the surface.
    sorcery_engine::effects::move_unit_to(&mut state, id, 6, Region::Underground);
    validate_world(View::new(&state)).unwrap();
    assert_eq!((state.artifacts[0].sq, state.artifacts[0].region, state.artifacts[0].carried_by), (0, Region::Surface, Some(id)));
    // From there, the anchor is the part that takes another step.
    sorcery_engine::effects::move_unit_to(&mut state, id, 7, Region::Underground);
    assert_eq!((state.artifacts[0].sq, state.artifacts[0].region), (0, Region::Surface));
}

#[test]
fn void_growth_tracks_the_current_terrain_under_prior_portions() {
    let mut state = realm();
    state.sites[6] = None;
    state.sites[7] = None;
    let id = minion(&mut state, "Aethermoeba", 0, Loc { sq: 6, region: Region::Void });
    sorcery_engine::effects::move_unit_to(&mut state, id, 7, Region::Void);
    sorcery_engine::effects::move_unit_to(&mut state, id, 8, Region::Surface);
    assert_eq!(state.unit_power(unit(&state, id)), 2);
    state.sites[6] = Some(Site::played(card("Spire"), 0, 6));
    assert_eq!(state.unit_power(unit(&state, id)), 1);
    assert!(geometry::occupies(&state, unit(&state, id), surface(6)));
    state.sites[6] = None;
    assert_eq!(state.unit_power(unit(&state, id)), 2);
}

#[test]
fn path_shot_uses_the_selected_origin_then_resumes_once() {
    let registry = StaticScriptRegistry::build();
    for before in [true, false] {
        let mut state = realm();
        let id = minion(&mut state, "Skirmishers of Mu", 0, surface(6));
        let target = minion(&mut state, "Foot Soldier", 1, surface(if before { 11 } else { 12 }));
        let shoot = Action::PathShot { direction: Some(CardinalDirection::North) };
        let pass = Action::PathShot { direction: None };
        assert!(apply_action_with::<false,_>(&mut state, 0, shoot, &registry, &mut vec![]).is_err());
        act(&mut state, &registry, move_to(id, surface(7)));
        assert_eq!(unit(&state,id).sq,6);
        if !before {
            act(&mut state, &registry, pass);
            assert_eq!(unit(&state,id).sq,7);
        }
        act(&mut state, &registry, shoot);
        assert!(state.unit_index(target).is_none());
        assert_eq!(unit(&state,id).sq,7);
        assert!(!expand_actions_with(&state,0,&registry).contains(&shoot));
    }
}

#[test]
fn pursuit_requires_connected_water_and_commits_a_shortest_route() {
    let registry = StaticScriptRegistry::build();
    for connected in [false, true] {
        let mut state = realm();
        for sq in [6, 7, 11, 12] {
            if connected || sq == 6 || sq == 12 {
                state.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8));
            }
        }
        let shark = minion(&mut state, "Giant Shark", 1, surface(6));
        let visitor = minion(&mut state, "Foot Soldier", 0, surface(13));
        act(&mut state, &registry, move_to(visitor, surface(12)));
        if !connected {
            assert_eq!(unit(&state,shark).sq,6);
            assert_eq!(unit(&state,visitor).sq,12);
            continue;
        }
        assert_eq!(state.action_seat(),1);
        let routes = expand_actions_with(&state,1,&registry);
        assert_eq!(routes.len(),2);
        for action in routes {
            let Action::Pursue{source_id,path} = action else {panic!("{action:?}")};
            assert_eq!(source_id,shark);
            assert_eq!(path.len(),2);
            let mut branch=state.clone();
            assert!(apply_action_with::<false,_>(&mut branch,0,action,&registry,&mut vec![]).is_err());
            apply_action_with::<false,_>(&mut branch,1,action,&registry,&mut vec![]).unwrap();
            assert_eq!(unit(&branch,shark).sq,12);
            assert!(branch.unit_index(visitor).is_none());
            assert_eq!(branch.action_seat(),0);
        }
    }
}

#[test]
fn simultaneous_attacks_declare_unique_local_victims_before_splitting_damage() {
    use sorcery_engine::engine::AttackTarget;
    let registry = StaticScriptRegistry::build();
    for reverse in [false, true] {
        let mut state = realm();
        let attacker_id = minion(&mut state, "Karkemish Chimera", 0, surface(6));
        let [a,b,c] = std::array::from_fn(|_| minion(&mut state,"Foot Soldier",1,surface(6)));
        let far = minion(&mut state, "Foot Soldier", 1, surface(18));
        let choose = |id| Action::ChooseMoveAttack { attacker_id, target: Some(AttackTarget::Unit(id)) };
        act(&mut state,&registry,Action::AttackUnit{attacker_id,target_id:a});
        for invalid in [a,far] {
            assert!(apply_action_with::<false,_>(&mut state,0,choose(invalid),&registry,&mut vec![]).is_err());
        }
        for id in if reverse {[c,b]} else {[b,c]} {
            act(&mut state,&registry,choose(id));
        }
        for target_id in [a,b] {
            act(&mut state,&registry,Action::AllocateDamage{target_id,amount:2});
        }
        for id in [a,b,c] {
            assert!(state.unit_index(id).is_none());
        }
        assert_eq!(unit(&state,attacker_id).damage,3);
        assert!(state.unit_index(far).is_some());
    }
}

#[test]
fn site_combat_spends_one_use_and_keeps_the_site_after_retaliation() {
    let registry = StaticScriptRegistry::build();
    let mut state=realm();
    state.sites[6]=Some(Site::played(card("Free City"),0,6));
    let target_id=minion(&mut state,"Foot Soldier",1,surface(6));
    let attack=Action::SiteAttack{at:surface(6),target_id};
    let life=state.avatar_of(0).unwrap().life;
    act(&mut state,&registry,attack);
    assert_eq!(state.avatar_of(0).unwrap().life,life-1);
    assert!(state.unit_index(target_id).is_none());
    assert!(!state.sites[6].unwrap().tapped);
    let next=minion(&mut state,"Foot Soldier",1,surface(6));
    let again=Action::SiteAttack{at:surface(6),target_id:next};
    assert!(apply_action_with::<false,_>(&mut state,0,again,&registry,&mut vec![]).is_err());
    state.turn+=1;
    assert!(expand_actions_with(&state,0,&registry).contains(&again));
    state.sites[6]=Some(Site::played(card("Stream"),0,6));
    assert!(!expand_actions_with(&state,0,&registry).contains(&again));
}

/// Free City strikes as if it had three power, but a site isn't an ally (§8).
#[test]
fn free_city_leaves_critical_strike_for_the_next_ally() {
    let registry = StaticScriptRegistry::build();
    let mut state=realm();
    state.sites[6]=Some(Site::played(card("Free City"),0,6));
    let target_id=minion(&mut state,"Amazon Warriors",1,surface(6));
    for sq in [0,1] {state.sites[sq]=Some(Site::played(card("Bonfire"),0,sq as u8));}
    state.players[0].hand=vec![card("Critical Strike")];
    let caster_id=state.players[0].avatar_unit_id;
    act(&mut state,&registry,Action::CastMagic{hand_idx:0,caster_id,target_sq:None,target_unit:None});
    let mut capped=state.clone();
    act(&mut state,&registry,Action::SiteAttack{at:surface(6),target_id});
    assert_eq!(unit(&state,target_id).damage,3);
    // The first allied unit to strike gets the bonus even far from the site.
    for (sq, expected) in [(15, 6), (4, 3)] {
        let attacker_id = minion(&mut state, "Bosk Troll", 0, surface(sq));
        let target_id = minion(&mut state, "Ten-tonne Slug", 1, surface(sq));
        act(&mut state, &registry, Action::AttackUnit { attacker_id, target_id });
        assert_eq!(unit(&state, target_id).damage, expected);
    }

    capped.artifacts.push(sorcery_engine::state::Artifact{
        id:900,card:card("Golden Harp"),owner:1,controller:1,sq:6,region:Region::Surface,carried_by:None,facing:0,tapped:false,
    });
    act(&mut capped,&registry,Action::SiteAttack{at:surface(6),target_id});
    assert_eq!(unit(&capped,target_id).damage,3);
}

/// Smoldering Hollow raises Free City's strike and the strike on it, each once.
#[test]
fn smoldering_hollow_raises_free_citys_strike_once() {
    let registry = StaticScriptRegistry::build();
    let mut state=realm();
    state.sites[6]=Some(Site::played(card("Free City"),1,6));
    let attacker_id=minion(&mut state,"Escyllion Cyclops",0,surface(6));
    let friend=minion(&mut state,"Bosk Troll",1,surface(6));
    state.sites[7]=None;
    state.players[0].hand.push(card("Smoldering Hollow"));
    let hand_idx=state.players[0].hand.len()-1;
    act(&mut state,&registry,Action::AvatarPlaySite{hand_idx,sq:7});
    act(&mut state,&registry,Action::AttackSite{attacker_id,sq:6});
    for a in [Action::DefendWithSite,Action::Defend{units:0}] {
        apply_action_with::<false,_>(&mut state,1,a,&registry,&mut vec![]).unwrap();
    }
    assert_eq!((unit(&state,attacker_id).damage,unit(&state,friend).damage),(4,0));
}

/// FAQ, Free City: it can be struck, and it strikes "as if it were a unit with 3 power".
#[test]
fn free_city_strikes_and_is_struck_with_items_nearby() {
    let registry = StaticScriptRegistry::build();
    // Harp affects only the attacking unit. Mask applies to any strike on a unit.
    for (item, taken, lost) in [(None, 3, 4), (Some("Golden Harp"), 3, 2), (Some("Mask of Mayhem"), 6, 4), (Some("Panpipes of Pnom"), 3, 4)] {
        let mut state=realm();
        state.sites[6]=Some(Site::played(card("Free City"),1,6));
        let attacker_id=minion(&mut state,"Foot Soldier",0,surface(6));
        let index=state.unit_index(attacker_id).unwrap();
        state.units[index].power_mod=3;
        let defence=state.unit_index(attacker_id).unwrap();
        state.units[defence].damage=-10;
        if let Some(name)=item {
            state.artifacts.push(sorcery_engine::state::Artifact{
                id:900,card:card(name),owner:0,controller:0,sq:6,region:Region::Surface,carried_by:None,facing:0,tapped:false,
            });
        }
        let life=state.avatar_of(1).unwrap().life;
        act(&mut state,&registry,Action::AttackSite{attacker_id,sq:6});
        for a in [Action::DefendWithSite,Action::Defend{units:0}] {
            apply_action_with::<false,_>(&mut state,1,a,&registry,&mut vec![]).unwrap();
        }
        assert_eq!(unit(&state,attacker_id).damage+10,taken,"{item:?}");
        assert_eq!(life-state.avatar_of(1).unwrap().life,lost,"{item:?}");
    }
}

#[test]
fn site_defends_itself_and_only_once() {
    let registry = StaticScriptRegistry::build();
    let mut state=realm();
    state.sites[6]=Some(Site::played(card("Free City"),1,6));
    let life=state.avatar_of(1).unwrap().life;
    let attacker_id=minion(&mut state,"Foot Soldier",0,surface(6));
    act(&mut state,&registry,Action::AttackSite{attacker_id,sq:6});
    for a in [Action::DefendWithSite,Action::Defend{units:0}] {
        assert!(expand_actions_with(&state,1,&registry).contains(&a));
        apply_action_with::<false,_>(&mut state,1,a,&registry,&mut vec![]).unwrap();
    }
    assert!(state.unit_index(attacker_id).is_none());
    assert_eq!(state.avatar_of(1).unwrap().life,life-1);
    let attacker_id=minion(&mut state,"Foot Soldier",0,surface(6));
    act(&mut state,&registry,Action::AttackSite{attacker_id,sq:6});
    assert!(!state.has_pending_response());
    assert_eq!(state.avatar_of(1).unwrap().life,life-2);
}

#[test]
fn stitched_parts_lock_one_cemetery_and_die_independently() {
    use sorcery_engine::effects::deal_damage_to_unit_id;
    let registry=StaticScriptRegistry::build();
    let mut state=realm();
    for sq in [0,1] {state.sites[sq]=Some(Site::played(card("Windmill"),0,sq as u8));}
    state.players[0].hand.push(card("Stitched Abomination"));
    state.players[0].cemetery.push(card("Giant Shark"));
    state.players[1].cemetery.extend([card("Giant Shark"),card("Karkemish Chimera")]);
    act(&mut state,&registry,Action::CastMinion{hand_idx:0,sq:6,region:Region::Surface});
    let unit_id=state.units.iter().find(|u|u.card==card("Stitched Abomination")).unwrap().id;
    let stitch=|card|Action::Stitch{unit_id,card};
    let mut decline=state.clone();
    act(&mut decline,&registry,stitch(None));
    assert!(decline.players[1].banished.is_empty());
    act(&mut state,&registry,stitch(Some((1,0))));
    assert!(apply_action_with::<false,_>(&mut state,0,stitch(Some((0,0))),&registry,&mut vec![]).is_err());
    act(&mut state,&registry,stitch(Some((1,0))));
    assert_eq!(state.players[1].banished.len(),2);
    assert_eq!(state.unit_attack(unit(&state,unit_id)),11);
    assert_eq!(state.unit_defence(unit(&state,unit_id)),11);
    // A strike outside the active player's turn still belongs to its dealer.
    let mut branch = state.clone();
    let striker = minion(&mut branch, "Foot Soldier", 1, surface(6));
    sorcery_engine::engine::strike_unit(&mut branch, striker, unit_id);
    assert_eq!(branch.response_player(), Some(1));
    for slot in [0, 1] {
        let mut choice = branch.clone();
        choice.apply(Player::P1, Action::DamagePart { unit_id, slot, amount: 1 }).unwrap();
        assert_eq!(unit(&choice, unit_id).damage, 1);
        assert!(!choice.has_pending_response());
    }
    deal_damage_to_unit_id(&mut state,unit_id,7);
    act(&mut state,&registry,Action::DamagePart{unit_id,slot:1,amount:2});
    act(&mut state,&registry,Action::DamagePart{unit_id,slot:0,amount:5});
    assert_eq!(state.unit_attack(unit(&state,unit_id)),6);
    assert_eq!(state.unit_defence(unit(&state,unit_id)),6);
    assert_eq!(unit(&state,unit_id).damage,2);
    deal_damage_to_unit_id(&mut state,unit_id,4);
    sorcery_engine::engine::check_state_based_with::<false,_>(&mut state,&registry,&mut vec![]);
    assert!(state.unit_index(unit_id).is_none());
}

#[test]
fn latest_realm_archive_recovers_only_tracked_cards_and_preserves_live_turn() {
    use sorcery_engine::{effects::{kill_unit_id,banish_minion},engine::check_state_based_with};
    let registry=StaticScriptRegistry::build();
    let mut state=realm();
    let victim=minion(&mut state,"Karkemish Chimera",0,surface(7));
    let lost=minion(&mut state,"Karkemish Chimera",1,surface(8));
    let token=minion(&mut state,"Foot Soldier",1,surface(8));
    let enter=|state:&mut GameState,sq|{
        state.players[0].hand.push(card("Kairos the Archivist"));
        act(state,&registry,Action::CastMinion{hand_idx:0,sq,region:Region::Surface});
        state.units.iter().find(|u|u.card==card("Kairos the Archivist") && u.sq==sq).unwrap().id
    };
    let first=enter(&mut state,6);
    let i=state.unit_index(victim).unwrap();
    state.units[i].sq=9;
    state.units[i].tapped=true;
    let second=enter(&mut state,11);
    state.players[0].cemetery.push(card("Karkemish Chimera"));
    let die=|state:&mut GameState,id|{
        kill_unit_id(state,id);
        check_state_based_with::<false,_>(state,&registry,&mut vec![]);
    };
    die(&mut state,victim);
    die(&mut state,token);
    banish_minion(&mut state,lost,false);
    let newcomer=minion(&mut state,"Foot Soldier",0,surface(13));
    state.players[0].cemetery.push(state.realm.sites[7].take().unwrap().card);
    state.sites[7]=state.sites[8].take();
    state.sites[7].as_mut().unwrap().sq=7;
    state.sites[8]=Some(Site::played(card("Stream"),1,8));
    state.turn+=1;
    state.players[1].hand.push(card("Windmill"));
    let before=state.seed;
    die(&mut state,first);
    assert_eq!(state.seed,before);
    assert_eq!(state.turn,4);
    assert!(state.unit_index(first).is_none());
    assert!(state.players[0].banished.contains(&card("Kairos the Archivist")));
    assert_eq!(unit(&state,victim).sq,9);
    assert!(unit(&state,victim).tapped);
    assert_eq!(state.players[0].cemetery.len(),1);
    assert!(state.unit_index(lost).is_none());
    assert!(state.unit_index(token).is_some());
    assert!(state.unit_index(newcomer).is_some());
    assert_eq!(state.players[1].hand,vec![card("Windmill")]);
    assert_eq!(state.sites[8].unwrap().card,card("Fertile Earth"));
    assert!(state.players[1].banished.contains(&card("Stream")));
    die(&mut state,second);
    assert!(state.unit_index(first).is_none());
    assert!(state.unit_index(second).is_none());
    validate_world(View::new(&state)).unwrap();
}

#[test]
fn seeded_landing_rolls_once_and_hits_only_the_surface_or_banishes_in_void() {
    let registry = StaticScriptRegistry::build();
    let mut seen = [false;20];
    for seed in 1..500 {
        let mut state=realm();
        state.seed=seed;
        let mut probe=state.clone();
        let sq=((u64::from(probe.next_rand())*20)>>32) as usize;
        if seen[sq] {continue}
        seen[sq]=true;
        for i in [0,1,3,4] {state.sites[i]=Some(Site::played(card("Windmill"),0,i as u8));}
        let caster_id=state.players[0].avatar_unit_id;
        let id=minion(&mut state,"Foot Soldier",1,surface(6));
        let bystander=minion(&mut state,"Karkemish Chimera",0,surface(sq as u8));
        let other=minion(&mut state,"Karkemish Chimera",0,surface(if sq==7 {8}else{7}));
        state.players[0].hand.push(card("Chaos Twister"));
        let cast=Action::CastMagic{hand_idx:0,caster_id,target_sq:None,target_unit:Some(id)};
        if sq==9 {
            let mut blocked=state.clone();
            let giant=minion(&mut blocked,"Mountain Giant",1,surface(6));
            let attempt=Action::CastMagic{hand_idx:0,caster_id,target_sq:None,target_unit:Some(giant)};
            act(&mut blocked,&registry,attempt);
            assert_eq!(unit(&blocked,giant).sq,6);
            assert_eq!(unit(&blocked,bystander).damage,0);
            let mut empty=state.clone();
            empty.sites[sq]=None;
            act(&mut empty,&registry,cast);
            assert!(empty.unit_index(id).is_none());
            assert_eq!(unit(&empty,other).damage,0);
        }
        act(&mut state,&registry,cast);
        assert_eq!(state.seed,probe.seed);
        assert_eq!(unit(&state,bystander).damage,1,"square {sq}");
        assert_eq!(unit(&state,other).damage,0);
        assert!(state.unit_index(id).is_none());
    }
    assert!(seen.into_iter().all(|x|x));
}

#[test]
fn single_square_occupancy_preserves_the_exact_region() {
    let mut state = realm();
    let id = minion(&mut state, "Foot Soldier", 0, surface(6));
    let mut soldier = *unit(&state, id);
    for region in [Region::Surface, Region::Underground, Region::Underwater, Region::Void] {
        soldier.region = region;
        let at = Loc { sq: 6, region };
        assert!(geometry::locations(&state, &soldier).eq([at]));
        assert_eq!(geometry::occupied_squares(&soldier), 1 << 6);
        assert!(geometry::occupies(&state, &soldier, at));
        assert!(!geometry::occupies(&state, &soldier, Loc { sq: 7, region }));
        assert_eq!(geometry::occupies(&state, &soldier, surface(6)), region == Region::Surface);
    }
}

#[test]
fn ordinary_attacker_sees_enemy_on_non_anchor_giant_portion_in_unit_order() {
    let mut state = realm();
    let a = minion(&mut state, "Bosk Troll", 0, surface(7));
    let giant = minion(&mut state, "Mountain Giant", 1, surface(6));
    let b = minion(&mut state, "Foot Soldier", 1, surface(7));
    minion(&mut state, "Foot Soldier", 0, surface(7));
    minion(&mut state, "Foot Soldier", 1, surface(8));
    let attacks: Vec<_> = expand_actions_with(&state, 0, &StaticScriptRegistry::build())
        .into_iter()
        .filter_map(|action| match action {
            Action::AttackUnit {
                attacker_id,
                target_id,
            } if attacker_id == a => Some(target_id),
            _ => None,
        })
        .collect();
    assert_eq!(attacks, [giant, b]);
}

#[test]
fn site_flight_rechecks_air_before_moving_any_occupant() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Cloud City"), 0, 6));
    state.sites[1] = None;
    let fly = Action::ActivateSite { sq: 6, target: SiteTarget::Destination(1) };
    for sq in [10u8, 11] {
        state.sites[sq as usize] = Some(Site::played(card("Windmill"), 0, sq));
    }
    assert!(expand_actions_with(&state, 0, &registry).contains(&fly));
    state.sites[10] = None;
    assert!(!expand_actions_with(&state, 0, &registry).contains(&fly));
    let before = format!("{state:?}");
    assert!(apply_action_with::<false, _>(&mut state, 0, fly, &registry, &mut vec![]).is_err());
    assert_eq!(before, format!("{state:?}"));
}

fn archive_bow(s: &mut GameState, sq: u8) -> u16 {
    let id = s.alloc_id();
    s.artifacts.push(sorcery_engine::state::Artifact {
        id, card: card("Fail-not Bow"), owner: 0, controller: 0, sq,
        region: Region::Surface, carried_by: None, tapped: false, facing: 0,
    });
    id
}

fn archive_with_kairos(s: &mut GameState, registry: &StaticScriptRegistry) -> u16 {
    s.players[0].hand.push(card("Kairos the Archivist"));
    act(s, registry, Action::CastMinion {
        hand_idx: 0, sq: 6, region: Region::Surface,
    });
    s.units.iter().find(|u| u.card == card("Kairos the Archivist")).unwrap().id
}

fn dragonettes_fight_kairos(warded: bool) -> (GameState, u16) {
    let registry = StaticScriptRegistry::build();
    let mut s = realm();
    let mut rubble = Site::played(card("Rubble"), 0, 0);
    rubble.is_rubble = true;
    s.sites[0] = Some(rubble);
    let attacker_id = minion(&mut s, "Colicky Dragonettes", 1, surface(7));
    let target_id = archive_with_kairos(&mut s, &registry);
    let shrine = card("Pilgrim's Shrine");
    s.sites[0] = Some(Site::played(shrine, 1, 0));
    assert!(s.sites[0].unwrap().ward);
    s.active_player = 1;
    let i = s.unit_index(attacker_id).unwrap();
    s.units[i].sq = 6;
    s.units[i].ward = warded;
    let attack = Action::AttackUnit {
        attacker_id,
        target_id,
    };
    assert!(expand_actions_with(&s, 1, &registry).contains(&attack));
    apply_action_with::<false, _>(&mut s, 1, attack, &registry, &mut vec![]).unwrap();

    assert!(
        s.players[0]
            .banished
            .contains(&card("Kairos the Archivist"))
    );
    assert!(s.players[1].banished.contains(&shrine));
    assert!(s.sites[0].unwrap().is_rubble);
    (s, attacker_id)
}

#[test]
fn kairos_keeps_the_death_mark_after_a_mutual_kill() {
    let (s, attacker_id) = dragonettes_fight_kairos(false);
    assert!(s.unit_index(attacker_id).is_none());
    assert_eq!(
        s.players[1].cemetery.as_slice(),
        &[card("Colicky Dragonettes")]
    );
}

#[test]
fn kairos_restores_the_dragonettes_when_ward_prevents_death() {
    let (s, attacker_id) = dragonettes_fight_kairos(true);
    assert_eq!(unit(&s, attacker_id).sq, 7);
    assert!(s.players[1].cemetery.is_empty());
}

#[test]
fn kairos_restores_a_recast_sea_raider_without_the_new_units_mark() {
    let registry = StaticScriptRegistry::build();
    let mut s = realm();
    s.sites[10] = Some(Site::played(card("Deep Sea"), 0, 10));
    let old = minion(&mut s, "Sea Raider", 1, surface(7));
    let target_id = archive_with_kairos(&mut s, &registry);
    let caster_id = s.players[0].avatar_unit_id;
    s.players[0].hand.push(card("Upwelling"));
    act(
        &mut s,
        &registry,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(7),
            target_unit: None,
        },
    );
    s.active_player = 1;
    s.sites[6] = Some(Site::played(card("Deep Sea"), 1, 6));
    s.gain_mana(1, 3);
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 6,
        region: Region::Surface,
    };
    apply_action_with::<false, _>(&mut s, 1, cast, &registry, &mut vec![]).unwrap();
    let attacker_id = s
        .units
        .iter()
        .find(|u| u.card == card("Sea Raider"))
        .unwrap()
        .id;
    assert_ne!(old, attacker_id);
    s.turn += 2;
    let attack = Action::AttackUnit {
        attacker_id,
        target_id,
    };
    assert!(expand_actions_with(&s, 1, &registry).contains(&attack));
    apply_action_with::<false, _>(&mut s, 1, attack, &registry, &mut vec![]).unwrap();
    assert!(
        s.players[0]
            .banished
            .contains(&card("Kairos the Archivist"))
    );
    assert!(s.unit_index(attacker_id).is_none());
    assert_eq!(unit(&s, old).sq, 7);
    assert!(s.players[1].cemetery.is_empty());
}

#[test]
fn archive_reserves_slots_for_animated_artifacts() {
    use sorcery_engine::{effects::kill_unit_id, engine::check_state_based_with};
    let registry = StaticScriptRegistry::build();
    let settle = |s: &mut GameState| check_state_based_with::<false, _>(s, &registry, &mut vec![]);
    for (ordinary, animated) in [(13, 1), (14, 1), (15, 1), (14, 2)] {
        let mut s = realm();
        s.sites[7] = Some(Site::played(card("Infusion Factory"), 0, 7));
        let old = archive_bow(&mut s, 14);
        let kairos = archive_with_kairos(&mut s, &registry);
        let saved = s.artifacts.pop().unwrap();
        s.players[0].cemetery.push(saved.card);
        let newcomers: Vec<_> = (0..animated).map(|_| archive_bow(&mut s, 8)).collect();
        for _ in 0..ordinary {
            archive_bow(&mut s, 14);
        }
        settle(&mut s);
        assert!(newcomers.iter().all(|&id| s.unit_index(id).is_some()));
        if ordinary + animated == 16 {
            let mut invalid = s.clone();
            archive_bow(&mut invalid, 14);
            assert!(matches!(validate_world(View::new(&invalid)),
                Err(sorcery_engine::ecs::query::InvariantError::InvalidAnimation(_))));
        }
        kill_unit_id(&mut s, kairos);
        settle(&mut s);
        let fits = ordinary + animated < 16;
        assert_eq!(s.artifacts.iter().any(|a| a.id == old), fits);
        assert_eq!(s.players[0].cemetery.contains(&saved.card), !fits);
        validate_world(View::new(&s)).unwrap();
        s.sites[7] = Some(Site::played(card("Fertile Earth"), 0, 7));
        settle(&mut s);
        validate_world(View::new(&s)).unwrap();
        assert_eq!(s.artifacts.len(), ordinary + animated + usize::from(fits));
        for id in newcomers {
            assert!(s.unit_index(id).is_none());
            assert_eq!(s.artifacts.iter().filter(|a| a.id == id).count(), 1);
        }
    }
}

#[test]
fn archive_reuses_a_return_slot_but_never_overbooks_an_archived_form() {
    use sorcery_engine::{effects::kill_unit_id, engine::check_state_based_with};
    let registry = StaticScriptRegistry::build();
    let settle = |s: &mut GameState| check_state_based_with::<false, _>(s, &registry, &mut vec![]);
    for archived_as_unit in [false, true] {
        for replace in [false, true] {
            let mut s = realm();
            s.sites[7] = Some(Site::played(card("Infusion Factory"), 0, 7));
            let old = archive_bow(&mut s, if archived_as_unit { 8 } else { 14 });
            settle(&mut s);
            assert_eq!(s.unit_index(old).is_some(), archived_as_unit);
            let kairos = archive_with_kairos(&mut s, &registry);
            if archived_as_unit {
                let slot = s.unit_index(old).unwrap();
                s.units[slot].sq = 14;
                settle(&mut s);
            }
            if replace {
                let saved = s.artifacts.pop().unwrap();
                s.players[0].cemetery.push(saved.card);
                archive_bow(&mut s, 14);
            } else if !archived_as_unit {
                s.artifacts[0].sq = 8;
            }
            for _ in 0..15 {
                archive_bow(&mut s, 14);
            }
            settle(&mut s);
            if !replace {
                assert_eq!(s.unit_index(old).is_some(), !archived_as_unit);
            }
            kill_unit_id(&mut s, kairos);
            settle(&mut s);
            validate_world(View::new(&s)).unwrap();
            assert_eq!(s.unit_index(old).is_some(), !replace && archived_as_unit);
            assert_eq!(s.artifacts.iter().any(|a| a.id == old), !replace && !archived_as_unit);
            assert_eq!(s.players[0].cemetery.contains(&card("Fail-not Bow")), replace);
            assert_eq!(s.artifacts.len() + usize::from(s.unit_index(old).is_some()), 16);
        }
    }
}

#[test]
fn cloud_city_can_occupy_the_last_vacancy_if_edge_is_silenced_or_beside_the_void_site() {
    let registry = StaticScriptRegistry::build();
    for silent in [true, false] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Edge of the World"), 1, 0));
        state.sites[0].as_mut().unwrap().silenced = silent;
        state.sites[1] = None;
        if !silent {
            state.sites[5] = Some(Site::played(card("The Void"), 1, 5));
        }
        state.sites[6] = Some(Site::played(card("Cloud City"), 0, 6));
        for sq in [10u8, 11] {
            state.sites[sq as usize] = Some(Site::played(card("Windmill"), 0, sq));
        }
        let fly = Action::ActivateSite { sq: 6, target: SiteTarget::Destination(1) };
        assert!(expand_actions_with(&state, 0, &registry).contains(&fly));
        act(&mut state, &registry, fly);
        assert_eq!(state.sites[0].unwrap().card, card("Edge of the World"));
        assert_eq!(state.sites[1].unwrap().card, card("Cloud City"));
        assert!(state.sites[6].is_none());
    }
}

#[test]
fn a_hut_cannot_exchange_with_bedrock_or_strand_a_back_row_edge() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Edge of the World"), 0, 0));
    state.sites[1] = None;
    state.sites[3] = Some(Site::played(card("Bedrock"), 0, 3));
    state.sites[8] = Some(Site::played(card("Baba Yaga's Hut"), 0, 8));
    let swap = |sq| Action::ActivateSite { sq: 8, target: SiteTarget::Site(sq) };
    for sq in [0, 3] {
        assert!(!expand_actions_with(&state, 0, &registry).contains(&swap(sq)));
        assert!(apply_action_with::<false, _>(&mut state, 0, swap(sq), &registry, &mut vec![]).is_err());
        assert_eq!(state.sites[8].unwrap().card, card("Baba Yaga's Hut"));
    }
    state.sites[9] = None;
    act(&mut state, &registry, swap(0));
    assert_eq!(state.sites[8].unwrap().card, card("Edge of the World"));
    assert_eq!(state.sites[0].unwrap().card, card("Baba Yaga's Hut"));
}

/// Codex, Realm, Border, Adjacent and Nearby. Compare the planar masks with
/// the printed 5 by 4 board for every ordered pair, including the origin.
#[test]
fn planar_neighbourhoods_match_every_pair_of_squares() {
    use sorcery_engine::grid::{GRID_H, GRID_W, adjacent_area, adjacent_mask, nearby_mask, sq_of};

    assert_eq!((GRID_W, GRID_H), (5, 4));
    let mut corners = Vec::new();
    for origin in 0u8..20 {
        let (x, y) = (origin % 5, origin / 5);
        assert_eq!(sq_of(x.into(), y.into()), origin);
        let border = adjacent_mask(origin, false);
        let adjacent = adjacent_area(origin, false);
        let nearby = nearby_mask(origin, false);
        if border.count_ones() == 2 {
            corners.push(origin + 1);
            assert_eq!(adjacent.count_ones(), 3);
            assert_eq!(nearby.count_ones(), 4);
        }
        for target in 0u8..20 {
            let dx = x.abs_diff(target % 5);
            let dy = y.abs_diff(target / 5);
            let bit = 1u32 << target;
            assert_eq!(border & bit != 0, dx + dy == 1, "border {origin} -> {target}");
            assert_eq!(adjacent & bit != 0, dx + dy <= 1, "adjacent {origin} -> {target}");
            assert_eq!(nearby & bit != 0, dx.max(dy) <= 1, "nearby {origin} -> {target}");
        }
    }
    assert_eq!(corners, [1, 5, 16, 20]);
}

// Codex, Mandatory Actions: "If your Avatar is in the void, you may and must use their ability to
// play a site under them, ignoring normal site adjacency rules."
#[test]
fn an_avatar_in_the_void_must_play_a_site_under_itself() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for slot in state.sites.iter_mut() {
        *slot = None;
    }
    // The only allied site is far from the avatar, so normal adjacency doesn't reach it.
    state.sites[0] = Some(Site::played(card("Valley"), 0, 0));
    let id = state.players[0].avatar_unit_id;
    let slot = state.unit_index(id).unwrap();
    (state.units[slot].sq, state.units[slot].region, state.units[slot].tapped) = (12, Region::Void, false);

    // With no site in hand, the main phase goes on as usual.
    state.players[0].hand.clear();
    assert!(expand_actions_with(&state, 0, &registry).contains(&Action::EndTurn));

    state.players[0].hand = vec![card("Bosk Troll"), card("Windmill"), card("Valley")];
    let under = |hand_idx| Action::AvatarPlaySite { hand_idx, sq: 12 };
    assert_eq!(expand_actions_with(&state, 0, &registry), vec![under(1), under(2)]);

    // A tapped avatar can't use the ability, so nothing is mandatory.
    let mut tapped = state.clone();
    tapped.units[slot].tapped = true;
    assert!(expand_actions_with(&tapped, 0, &registry).contains(&Action::EndTurn));

    act(&mut state, &registry, under(1));
    assert_eq!(state.sites[12].unwrap().card, card("Windmill"));
    assert_eq!(unit(&state, id).region, Region::Surface);
    assert!(expand_actions_with(&state, 0, &registry).contains(&Action::EndTurn));
}

// The FAQ for Pathfinder: "You must play your first site turn 1 under the Pathfinder per the game rules."
#[test]
fn a_site_from_imperial_road_does_not_replace_the_first_site_under_the_avatar() {
    let registry = StaticScriptRegistry::build();
    for name in ["Sorcerer", "Pathfinder"] {
        let deck = |avatar| DeckSpec {
            avatar: card(avatar), atlas: vec![card("Valley"); 6], spellbook: vec![card("Bosk Troll"); 6], collection: vec![],
        };
        let mut state = create_game_in_format([deck("Sorcerer"), deck(name)], 1, 0, GameFormat::Constructed);
        state.phase = Phase::Main;
        (state.turn, state.active_player) = (2, 1);
        state.sites[2] = Some(Site::played(card("Imperial Road"), 0, 2));
        state.sites[1] = Some(Site::played(card("Valley"), 1, 1));
        if name == "Sorcerer" {
            state.players[1].hand = vec![card("Windmill"), card("Bosk Troll")];
        }
        let home = state.units[state.unit_index(state.players[1].avatar_unit_id).unwrap()].sq;
        let first = if name == "Sorcerer" { Action::AvatarPlaySite { hand_idx: 0, sq: home } } else { Action::AvatarPlayAtlasSite { sq: home } };
        assert_eq!(expand_actions_with(&state, 1, &registry), vec![first], "{name}");
        sorcery_engine::engine::apply_action_with::<false, _>(&mut state, 1, first, &registry, &mut Vec::new()).unwrap();
        assert!(state.sites[usize::from(home)].is_some());
        assert!(expand_actions_with(&state, 1, &registry).contains(&Action::EndTurn));
    }
}

// Megamoeba FAQ. It can carry an artifact to another location it already occupies.
#[test]
fn megamoeba_can_move_to_its_anchor_without_growing_or_entering_the_site_again() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let id = minion(&mut state, "Megamoeba", 0, surface(6));
    act(&mut state, &registry, move_to(id, surface(7)));
    let slot = state.unit_index(id).unwrap();
    state.units[slot].tapped = false;
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 6, Region::Surface, Some(id));
    let trace = act(&mut state, &registry, move_to(id, surface(7)));
    assert_eq!((state.artifacts[0].sq, state.artifacts[0].carried_by), (7, Some(id)));
    assert_eq!(geometry::locations(&state, unit(&state, id)).count(), 2);
    assert!(!trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::SiteEntry | HookKind::SiteMovement)));
    validate_world(View::new(&state)).unwrap();
}

// Megamoeba FAQ, Silence. Each part of the retained shape must be able to move.
#[test]
fn a_silenced_megamoeba_translates_its_whole_body_and_cannot_wrap_off_the_board() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let id = minion(&mut state, "Megamoeba", 0, surface(5));
    act(&mut state, &registry, move_to(id, surface(6)));
    let slot = state.unit_index(id).unwrap();
    state.units[slot].silenced = true;
    state.units[slot].power_mod = 4;
    state.units[slot].tapped = false;
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 5, Region::Surface, Some(id));
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&move_to(id, surface(5))), "the part on 5 cannot go west");
    act(&mut state, &registry, move_to(id, surface(7)));
    assert_eq!(geometry::occupied_squares(unit(&state, id)), (1 << 6) | (1 << 7));
    assert_eq!(state.artifacts[0].sq, 6);
    validate_world(View::new(&state)).unwrap();
}

// FAQ, Megamoeba. The moving player chooses a portion. Neither an invalid
// answer nor the other player's answer can move the unit or consume the prompt.
#[test]
fn megamoeba_chooses_which_adjacent_portion_carries_its_artifact() {
    let registry = StaticScriptRegistry::build();
    for origin in [6u8, 12] {
        let mut state = realm();
        let id = minion(&mut state, "Megamoeba", 0, surface(6));
        sorcery_engine::effects::move_unit_to(&mut state, id, 12, Region::Surface);
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 6, Region::Surface, Some(id));
        let dest = surface(7);
        act(&mut state, &registry, move_to(id, dest));
        let choose = |sq| Action::ChooseStepOrigin { unit_id: id, from: surface(sq), dest };
        let choices = expand_actions_with(&state, 0, &registry);
        assert_eq!(choices.len(), 2);
        assert!(choices.contains(&choose(6)) && choices.contains(&choose(12)));
        let view = sorcery_engine::ecs::observation::observe_for_policy(&state, 0.try_into().unwrap(), &registry);
        assert!(view.visible_choices.contains(&choose(origin)));
        for (player, sq) in [(1, origin), (0, 5)] {
            let before = format!("{state:?}");
            assert!(apply_action_with::<false, _>(&mut state, player, choose(sq), &registry, &mut Vec::new()).is_err());
            assert_eq!(format!("{state:?}"), before);
        }
        act(&mut state, &registry, choose(origin));
        assert_eq!(state.artifacts[0].sq, if origin == 6 { 7 } else { 6 });
        assert_eq!(geometry::locations(&state, unit(&state, id)).count(), 3);
        assert!(unit(&state, id).tapped && !state.has_pending_response());
        validate_world(View::new(&state)).unwrap();
    }
}
