use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{
    geometry::occupied_squares,
    observation::observe_for_policy,
    query::{View, validate_world},
};
use sorcery_engine::effects::{HookKind, TraceHit, aura_mask_2x2, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, DisplaceTarget, FootprintRotation,
    apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Border, CardinalDirection, Loc, Region, bit};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site};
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
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state =
        create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = if sq == 2 || sq == 3 {
            "Spire"
        } else {
            "Valley"
        };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state.players[0].hand.push(card("Displace"));
    state
}

fn add_artifact(state: &mut GameState, name: &str, at: Loc, bearer: Option<u16>) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: 1,
        controller: 1,
        sq: at.sq,
        region: at.region,
        carried_by: bearer,
        facing: 0,
        tapped: false,
    });
    id
}

fn add_aura(state: &mut GameState, name: &str, sq_mask: u32) -> u16 {
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card(name),
        owner: 1,
        controller: 1,
        sq_mask,
        animation: None,
        copied_from: None,
        mesmerism: None,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });
    id
}

fn cast(state: &GameState, target: DisplaceTarget) -> Action {
    Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Displace(target),
    }
}

fn act(
    state: &mut GameState,
    seat: u8,
    action: Action,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    apply_action_with::<true, _>(state, seat, action, &StaticScriptRegistry::build(), trace)
}

fn offers(state: &GameState, seat: u8) -> Vec<Action> {
    expand_actions_with(state, seat, &StaticScriptRegistry::build())
}

#[test]
fn displace_lets_the_teleport_controller_reface_an_enemy_sentinel_before_it_fires() {
    let mut state = realm();
    let mut trace = Vec::new();
    let sentinel = add_artifact(&mut state, "Sentinel Trap", surface(6), None);
    let west = summon_token_at(&mut state, "Foot Soldier", 1, 11, Region::Surface).unwrap();
    let north = summon_token_at(&mut state, "Foot Soldier", 1, 17, Region::Surface).unwrap();
    state.sites[10] = None;
    let declare = cast(&state, DisplaceTarget::Artifact(sentinel));
    let starting_mana = state.available_mana(0);
    assert!(offers(&state, 0).contains(&declare));
    act(&mut state, 0, declare, &mut trace).unwrap();

    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.available_mana(0), starting_mana - 2);
    let legal = offers(&state, 0);
    assert_eq!(legal.len(), 3);
    for dest in [
        surface(6),
        surface(7),
        Loc {
            sq: 10,
            region: Region::Void,
        },
    ] {
        assert!(!legal.contains(&Action::ChooseDestination { dest }));
        assert!(
            act(
                &mut state,
                0,
                Action::ChooseDestination { dest },
                &mut trace
            )
            .is_err()
        );
    }
    assert_eq!(offers(&state, 0), legal);
    let destination = Action::ChooseDestination { dest: surface(12) };
    assert!(act(&mut state, 1, destination, &mut trace).is_err());
    act(&mut state, 0, destination, &mut trace).unwrap();

    let facing = Action::ChooseFacing { artifact_id: sentinel,
        direction: CardinalDirection::West,
    };
    assert_eq!(
        offers(&state, 0),
        CardinalDirection::ALL.map(|direction| Action::ChooseFacing { artifact_id: sentinel, direction })
    );
    assert!(offers(&state, 1).is_empty());
    assert!(act(&mut state, 1, facing, &mut trace).is_err());
    let view = observe_for_policy(
        &state,
        0u8.try_into().unwrap(),
        &StaticScriptRegistry::build(),
    );
    assert!(view.visible_choices.contains(&facing));
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, 0, facing, &mut trace).unwrap();
    let artifact = state.artifacts[0];
    assert_eq!(
        (
            artifact.id,
            artifact.owner,
            artifact.controller,
            artifact.sq,
            artifact.facing
        ),
        (sentinel, 1, 1, 12, 3)
    );
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Displace")]);
    assert!(trace.iter().any(|hit| hit.hook_kind
        == HookKind::ArtifactTeleport {
            artifact: sentinel,
            to: surface(12)
        }));
    assert!(!state.has_pending_response());

    act(&mut state, 0, Action::EndTurn, &mut trace).unwrap();
    assert!(state.unit_index(west).is_none());
    assert!(state.unit_index(north).is_some());
    assert_eq!(state.artifacts[0].facing, 0);
}

#[test]
fn a_ward_stops_an_enemys_displace_and_breaks() {
    // Codex, Ward: the Ward protects the target as the spell resolves, and breaks.
    for (controller, stranded) in [(1, false), (1, true), (0, false)] {
        let mut state = realm();
        let mut trace = Vec::new();
        let at = if stranded { 19 } else { 7 };
        let unit = summon_token_at(&mut state, "Foot Soldier", controller, at, Region::Surface).unwrap();
        let slot = state.unit_index(unit).unwrap();
        state.units[slot].ward = true;
        if stranded {
            // The only diagonal step from the corner.
            state.sites[13] = None;
        }
        let declare = cast(&state, DisplaceTarget::Minion { unit_id: unit, at: surface(at) });
        act(&mut state, 0, declare, &mut trace).unwrap();
        if controller == 0 {
            assert!(!offers(&state, 0).is_empty() && state.units[slot].ward);
            continue;
        }
        assert!(!state.units[slot].ward, "stranded {stranded}");
        assert_eq!(state.units[slot].sq, at);
        assert_eq!(state.players[0].cemetery.as_slice(), &[card("Displace")]);
    }
}

#[test]
fn a_ward_that_displace_breaks_can_leave_a_wounded_angel_dead() {
    // Angel Ascendant is a 3/3 only while Warded.
    let mut state = realm();
    let angel = summon_token_at(&mut state, "Angel Ascendant", 1, 7, Region::Surface).unwrap();
    let slot = state.unit_index(angel).unwrap();
    state.units[slot].ward = true;
    state.units[slot].damage = 2;
    let declare = cast(&state, DisplaceTarget::Minion { unit_id: angel, at: surface(7) });
    act(&mut state, 0, declare, &mut Vec::new()).unwrap();
    assert!(state.unit_index(angel).is_none());
}

#[test]
fn displace_moves_a_carried_artifact_without_its_bearer_and_obeys_target_regions() {
    let mut state = realm();
    let mut trace = Vec::new();
    let bearer = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let toolbox = add_artifact(&mut state, "Toolbox", surface(6), Some(bearer));
    let buried = add_artifact(
        &mut state,
        "Toolbox",
        Loc {
            sq: 12,
            region: Region::Underground,
        },
        None,
    );
    let declare = cast(&state, DisplaceTarget::Artifact(toolbox));
    let refuse = cast(&state, DisplaceTarget::Artifact(buried));
    assert!(!offers(&state, 0).contains(&refuse));
    assert!(act(&mut state, 0, refuse, &mut trace).is_err());

    let bearer_index = state.unit_index(bearer).unwrap();
    state.units[bearer_index].stealth = true;
    assert!(!offers(&state, 0).contains(&declare));
    assert!(act(&mut state, 0, declare, &mut trace).is_err());
    assert_eq!(state.players[0].hand.as_slice(), &[card("Displace")]);
    state.units[bearer_index].stealth = false;

    act(&mut state, 0, declare, &mut trace).unwrap();
    act(
        &mut state,
        0,
        Action::ChooseDestination { dest: surface(12) },
        &mut trace,
    )
    .unwrap();
    let moved = state
        .artifacts
        .iter()
        .find(|item| item.id == toolbox)
        .unwrap();
    assert_eq!((moved.sq, moved.carried_by), (12, None));
    assert_eq!(state.units[state.unit_index(bearer).unwrap()].sq, 6);
    assert!(!state.has_pending_response());
}

#[test]
fn displace_moves_minions_and_carries_aura_footprints_across_surface_and_void() {
    let mut state = realm();
    let mut trace = Vec::new();
    state.sites[0] = None;
    let minion = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let declare_minion = cast(
        &state,
        DisplaceTarget::Minion {
            unit_id: minion,
            at: surface(6),
        },
    );
    assert!(offers(&state, 0).contains(&declare_minion));
    let mut unit_branch = state.clone();
    act(&mut unit_branch, 0, declare_minion, &mut trace).unwrap();
    let enter_void = Action::ChooseDestination {
        dest: Loc {
            sq: 0,
            region: Region::Void,
        },
    };
    assert!(act(&mut unit_branch, 0, enter_void, &mut trace).is_err());
    act(
        &mut unit_branch,
        0,
        Action::ChooseDestination { dest: surface(12) },
        &mut trace,
    )
    .unwrap();
    assert_eq!(
        unit_branch.units[unit_branch.unit_index(minion).unwrap()].sq,
        12
    );

    let id = add_aura(&mut state, "Entangle Terrain", aura_mask_2x2(6, false));
    let declare_aura = cast(&state, DisplaceTarget::Aura(id));
    assert!(offers(&state, 0).contains(&declare_aura));
    act(&mut state, 0, declare_aura, &mut trace).unwrap();
    assert!(offers(&state, 0).contains(&enter_void));
    act(&mut state, 0, enter_void, &mut trace).unwrap();
    assert_eq!(state.auras[0].id, id);
    assert_eq!(state.auras[0].sq_mask, bit(0) | bit(1) | bit(5) | bit(6));
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Displace")]);
}

fn animate_displace_target(state: &mut GameState, id: u16) {
    let mut trace = Vec::new();
    let declare = cast(state, DisplaceTarget::Aura(id));
    assert!(offers(state, 0).contains(&declare));
    act(state, 0, declare, &mut trace).unwrap();
    act(
        state,
        0,
        Action::AnimateAura { aura_id: Some(id) },
        &mut trace,
    )
    .unwrap();
    assert!(state.unit_index(id).is_some());
}

#[test]
fn displace_moves_the_aura_enchantress_animates_before_resolution() {
    let mut state = realm();
    state.units[0].card = card("Enchantress");
    state.sites[0] = None;
    let id = add_aura(&mut state, "Rite of Eruption", bit(6));
    animate_displace_target(&mut state, id);

    let move_it = Action::ChooseDestination { dest: surface(12) };
    let choices = offers(&state, 0);
    assert!(choices.contains(&move_it));
    assert!(!choices.contains(&Action::ChooseDestination {
        dest: Loc {
            sq: 0,
            region: Region::Void
        },
    }));
    act(&mut state, 0, move_it, &mut Vec::new()).unwrap();
    assert_eq!(state.units[state.unit_index(id).unwrap()].sq, 12);
    assert_eq!(state.auras[0].sq_mask, bit(12));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Displace")]);
    assert!(!state.has_pending_response());
}

#[test]
fn old_salt_anchorman_protects_an_allied_aura_animated_before_displace_resolves() {
    let mut state = realm();
    state.units[0].card = card("Enchantress");
    summon_token_at(&mut state, "Old Salt Anchorman", 1, 7, Region::Surface).unwrap();
    let id = add_aura(&mut state, "Rite of Eruption", bit(6));
    animate_displace_target(&mut state, id);

    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Displace")]);
    assert_eq!(state.units[state.unit_index(id).unwrap()].sq, 6);
    assert_eq!(state.auras[0].sq_mask, bit(6));
}

#[test]
fn displace_cannot_move_a_minion_immune_to_forced_movement() {
    for name in ["Talamh Dreig", "Iron Man Talus"] {
        let mut state = realm();
        let unit_id = summon_token_at(&mut state, name, 1, 6, Region::Surface).unwrap();
        let target = DisplaceTarget::Minion {
            unit_id,
            at: surface(6),
        };
        let declare = cast(&state, target);
        act(&mut state, 0, declare, &mut Vec::new()).unwrap();
        assert!(!state.has_pending_response(), "{name}");
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Displace")]);
    }
}

#[test]
fn displace_keeps_every_part_of_an_animated_aura_in_its_region_with_voidwalk() {
    let mut state = realm();
    state.units[0].card = card("Enchantress");
    state.sites[6] = Some(Site::played(card("Planar Gate"), 1, 6));
    state.sites[19] = None;
    let id = add_aura(&mut state, "Entangle Terrain", aura_mask_2x2(6, false));
    animate_displace_target(&mut state, id);
    let unit = &state.units[state.unit_index(id).unwrap()];
    assert!(
        state
            .unit_keywords(unit)
            .has(sorcery_engine::cards::Keywords::VOIDWALK)
    );

    let mut trace = Vec::new();
    let part = Action::ChooseEntityAt {
        entity_id: id,
        at: surface(12),
    };
    act(&mut state, 0, part, &mut trace).unwrap();
    // Both placements cover 18, but only the one anchored at 13 also covers the void at 19.
    let place = |sq| Action::ChooseDestination { dest: surface(sq) };
    assert!(!offers(&state, 0).contains(&place(13)));
    assert!(act(&mut state, 0, place(13), &mut trace).is_err());
    act(&mut state, 0, place(12), &mut trace).unwrap();
    assert_eq!(state.auras[0].sq_mask, aura_mask_2x2(12, false));
}

#[test]
fn displace_lets_the_caster_choose_a_part_of_a_newly_animated_aura() {
    let mut state = realm();
    state.units[0].card = card("Imposter");
    let source_id = state.players[0].avatar_unit_id;
    state.players[0].collection.push(card("Enchantress"));
    let mask = Action::ActivateAbility {
        source_id,
        ability: sorcery_engine::engine::Activation::BanishForAbilities { index: 0 },
    };
    let mut trace = Vec::new();
    act(&mut state, 0, mask, &mut trace).unwrap();
    let id = add_aura(&mut state, "Entangle Terrain", aura_mask_2x2(6, false));
    animate_displace_target(&mut state, id);

    let part = |sq| Action::ChooseEntityAt {
        entity_id: id,
        at: surface(sq),
    };
    let choices = offers(&state, 0);
    for sq in [6, 7, 11, 12] {
        assert!(choices.contains(&part(sq)));
    }
    assert!(act(&mut state, 0, part(13), &mut trace).is_err());
    let mut other = state.clone();
    act(&mut other, 0, part(6), &mut trace).unwrap();
    let place = Action::ChooseDestination { dest: surface(13) };
    assert!(!offers(&other, 0).contains(&place));
    act(&mut state, 0, part(12), &mut trace).unwrap();
    // From 12, the diagonal destination 18 fits in the footprint anchored at 13.
    act(&mut state, 0, place, &mut trace).unwrap();
    let expected = bit(13) | bit(14) | bit(18) | bit(19);
    assert_eq!(
        occupied_squares(&state.units[state.unit_index(id).unwrap()]),
        expected
    );
    assert_eq!(state.auras[0].sq_mask, expected);
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn a_private_displace_cast_retains_the_card_through_teleport_and_facing() {
    let run = || {
        let mut state = realm();
        let mut trace = Vec::new();
        let roll = card("Displace");
        let sentinel = add_artifact(&mut state, "Sentinel Trap", surface(6), None);
        state.players[0].hand[0] = card("Char Omphalos");
        let char = Action::CastArtifact {
            hand_idx: 0,
            sq: 5,
            region: Region::Surface,
        };
        act(&mut state, 0, char, &mut trace).unwrap();
        let caster_id = state.artifacts.last().unwrap().id;
        state.players[0].spellbook.extend([card("Toolbox"), roll]);
        state.players[1].spellbook.push(card("Toolbox"));
        let draw = Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        };
        act(&mut state, 0, Action::EndTurn, &mut trace).unwrap();
        act(&mut state, 1, draw, &mut trace).unwrap();
        act(&mut state, 1, Action::EndTurn, &mut trace).unwrap();
        act(&mut state, 0, draw, &mut trace).unwrap();

        let actions = [
            Action::CastSpell {
                source: CastSource::Private(0),
                caster_id,
                target: CastTarget::Displace(DisplaceTarget::Artifact(sentinel)),
            },
            Action::ChooseDestination { dest: surface(12) },
            Action::ChooseFacing { artifact_id: sentinel,
                direction: CardinalDirection::East,
            },
        ];
        assert_eq!(state.private_spell_at(caster_id, 0, 0), Some(roll));
        #[cfg(feature = "serde")]
        let mut history = Vec::new();
        for (step, action) in actions.into_iter().enumerate() {
            assert!(offers(&state, 0).contains(&action));
            #[cfg(feature = "serde")]
            {
                let entry = sorcery_engine::ecs::snapshot::attempt_for_parity(
                    &mut state,
                    step + 1,
                    0,
                    action,
                    &StaticScriptRegistry::build(),
                );
                assert_eq!(entry["result"]["variant"], "Advanced");
                history.push(entry);
            }
            #[cfg(not(feature = "serde"))]
            act(&mut state, 0, action, &mut trace).unwrap();
            assert_eq!(state.private_spell_at(caster_id, 0, 0), None);
            assert_eq!(state.players[0].cemetery.contains(&roll), step == 2);
        }
        #[cfg(feature = "serde")]
        {
            history
        }
    };
    #[cfg(feature = "serde")]
    {
        let [first, replay] = [run(), run()];
        assert_eq!(first, replay);
    }
    #[cfg(not(feature = "serde"))]
    run();
}

#[test]
fn displace_relocates_an_oversized_target_and_cargo_around_the_selected_portion() {
    let mut state = realm();
    let giant = summon_token_at(&mut state, "Mountain Giant", 1, 6, Region::Surface).unwrap();
    let bow = add_artifact(&mut state, "Fail-not Bow", surface(6), Some(giant));
    let whip = add_artifact(&mut state, "Bull Whip", surface(12), Some(giant));
    let mut trace = Vec::new();
    let declare = cast(
        &state,
        DisplaceTarget::Minion {
            unit_id: giant,
            at: surface(7),
        },
    );
    assert!(offers(&state, 0).contains(&declare));
    act(&mut state, 0, declare, &mut trace).unwrap();
    let choose = |dest, rotation| Action::ChoosePlacement { placement: Some(Placement::Footprint { dest, rotation }) };
    let clockwise = choose(surface(13), FootprintRotation::Clockwise);
    let choices = offers(&state, 0);
    for rotation in [
        FootprintRotation::Clockwise,
        FootprintRotation::HalfTurn,
        FootprintRotation::Counterclockwise,
    ] {
        assert!(choices.contains(&choose(surface(13), rotation)));
    }
    let player = 0u8.try_into().unwrap();
    let registry = StaticScriptRegistry::build();
    assert!(
        observe_for_policy(&state, player, &registry)
            .visible_choices
            .contains(&clockwise)
    );
    assert!(offers(&state, 1).is_empty());
    let before = format!("{state:?}");
    for (player, invalid) in [
        (1, clockwise),
        (0, choose(surface(12), FootprintRotation::Clockwise)),
        (
            0,
            choose(
                Loc {
                    sq: 13,
                    region: Region::Void,
                },
                FootprintRotation::Clockwise,
            ),
        ),
    ] {
        assert!(act(&mut state, player, invalid, &mut trace).is_err());
        assert_eq!(format!("{state:?}"), before);
    }

    act(&mut state, 0, clockwise, &mut trace).unwrap();
    let unit = &state.units[state.unit_index(giant).unwrap()];
    assert_eq!(
        occupied_squares(unit),
        bit(13) | bit(14) | bit(18) | bit(19)
    );
    for (id, square) in [(bow, 18), (whip, 14)] {
        let item = state.artifacts.iter().find(|item| item.id == id).unwrap();
        assert_eq!(
            (item.sq, item.region, item.carried_by),
            (square, Region::Surface, Some(giant))
        );
    }
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Displace")]);
    assert!(validate_world(View::new(&state)).is_ok());
    assert!(trace.iter().any(|hit| hit.hook_kind
        == HookKind::Teleport {
            mover: giant,
            to: surface(13)
        }));
    assert!(act(&mut state, 0, clockwise, &mut trace).is_err());
}

#[test]
fn displace_rotates_a_printed_animated_wall_in_place_of_translating_it() {
    let mut state = realm();
    state.units[0].card = card("Enchantress");
    state.gain_mana(0, 4);
    state.players[0].hand.push(card("Displace"));
    let wall = state.alloc_id();
    state.auras.push(Aura {
        id: wall,
        card: card("Wall of Fire"),
        owner: 0,
        controller: 0,
        sq_mask: bit(6) | bit(7),
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: Some(Border {
            square: 6,
            direction: CardinalDirection::East,
        }),
    });
    let item = add_artifact(&mut state, "Bull Whip", surface(8), None);
    let mut trace = Vec::new();
    let setup = cast(&state, DisplaceTarget::Artifact(item));
    act(&mut state, 0, setup, &mut trace).unwrap();
    act(
        &mut state,
        0,
        Action::AnimateAura {
            aura_id: Some(wall),
        },
        &mut trace,
    )
    .unwrap();
    act(
        &mut state,
        0,
        Action::ChooseDestination { dest: surface(14) },
        &mut trace,
    )
    .unwrap();

    let action = cast(
        &state,
        DisplaceTarget::Minion {
            unit_id: wall,
            at: surface(6),
        },
    );
    assert!(offers(&state, 0).contains(&action));
    act(&mut state, 0, action, &mut trace).unwrap();
    act(
        &mut state,
        0,
        Action::AnimateAura { aura_id: None },
        &mut trace,
    )
    .unwrap();
    let rotate = Action::ChoosePlacement {
        placement: Some(Placement::Footprint {
            dest: surface(12),
            rotation: FootprintRotation::Clockwise,
        }),
    };
    assert!(offers(&state, 0).contains(&rotate));
    act(&mut state, 0, rotate, &mut trace).unwrap();
    assert_eq!(
        occupied_squares(&state.units[state.unit_index(wall).unwrap()]),
        bit(7) | bit(12)
    );
    assert_eq!(state.auras[0].sq_mask, bit(7) | bit(12));
    assert_eq!(
        state.auras[0].border,
        Some(Border {
            square: 12,
            direction: CardinalDirection::South
        })
    );
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn displaced_flame_stops_with_its_bearer_or_when_taken_from_it() {
    for move_bearer in [true, false] {
        let mut s = realm();
        let bearer = summon_token_at(&mut s, "Foot Soldier", 1, 6, Region::Surface).unwrap();
        let flame = add_artifact(&mut s, "Flame of the First Ones", surface(6), Some(bearer));
        let id = s.players[1].avatar_unit_id;
        let index = s.unit_index(id).unwrap();
        s.units[index].life = 10;
        let target = if move_bearer {
            DisplaceTarget::Minion { unit_id: bearer, at: surface(6) }
        } else {
            DisplaceTarget::Artifact(flame)
        };
        let mut trace = Vec::new();
        let action = cast(&s, target);
        act(&mut s, 0, action, &mut trace).unwrap();
        assert_eq!(s.avatar_of(1).unwrap().life, 10);
        act(&mut s, 0, Action::ChooseDestination { dest: surface(12) }, &mut trace).unwrap();
        assert_eq!(s.artifacts[0].sq, 12);
        assert_eq!(s.artifacts[0].carried_by, move_bearer.then_some(bearer));
        assert_eq!(s.avatar_of(1).unwrap().life, 11, "moved bearer: {move_bearer}");
        assert_eq!(s.avatar_of(0).unwrap().life, 19);
        assert_eq!(trace.iter().filter(|hit| hit.card == card("Flame of the First Ones")).filter(|hit| {
            matches!(hit.hook_kind, sorcery_engine::effects::HookKind::Activate)
        }).count(), 1);
    }
}
