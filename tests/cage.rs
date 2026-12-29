use sorcery_engine::engine::{Placement, UnitPlacementTarget};
use sorcery_engine::engine::MovementTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{
    geometry::occupied_squares,
    observation::observe_for_policy,
    query::{View, validate_world},
};
use sorcery_engine::effects::{
    EffectCtx, EffectOp, HookKind, ScriptRegistry, SiteMovementHook, TraceHit, Who, aura_mask_2x2,
    summon_token_at,
};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, DisplaceTarget, FootprintRotation,
    SwapTarget, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{CardinalDirection, Loc, Region, bit};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site, Unit};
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
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state =
        create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = if sq < 3 { "Spire" } else { "Valley" };
        *site = Some(Site::played(card(name), 0, sq as u8));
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

#[track_caller]
fn act(state: &mut GameState, action: Action) -> Vec<TraceHit> {
    let registry = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, 0, &registry).contains(&action),
        "missing {action:?}"
    );
    let mut trace = vec![];
    apply_action_with::<true, _>(state, 0, action, &registry, &mut trace).unwrap();
    assert!(validate_world(View::new(state)).is_ok());
    trace
}

fn cast_cage(state: &mut GameState) -> (u16, Vec<TraceHit>) {
    state.players[0].hand.push(card("Cage of Sidrak"));
    let trace = act(
        state,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    let cage = state
        .artifacts
        .iter()
        .find(|item| item.card == card("Cage of Sidrak"))
        .unwrap();
    (cage.id, trace)
}

fn cast_magic(
    state: &mut GameState,
    name: &str,
    target_sq: Option<u8>,
    target_unit: Option<u16>,
) -> Vec<TraceHit> {
    let hand_idx = state.players[0].hand.len() as u8;
    state.players[0].hand.push(card(name));
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        Action::CastMagic {
            hand_idx,
            caster_id,
            target_sq,
            target_unit,
        },
    )
}

fn assert_prisoner(state: &GameState, id: u16, cage: u16, square: u8) {
    let prisoner = unit(state, id);
    assert_eq!(
        (prisoner.sq, prisoner.region, prisoner.cage()),
        (square, Region::Surface, Some(cage))
    );
    assert!(prisoner.tapped && prisoner.is_disabled());
}

fn swap_giant_into_cage() -> (GameState, u16, u16) {
    let mut state = realm();
    for sq in [14, 15] {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let caster_id = state.players[0].avatar_unit_id;
    let caster = state.unit_index(caster_id).unwrap();
    state.units[caster].sq = 6;
    let prisoner = minion(&mut state, "Field Laborers", 0, surface(6));
    let giant = minion(&mut state, "Mountain Giant", 1, surface(2));
    let (cage, _) = cast_cage(&mut state);
    assert_prisoner(&state, prisoner, cage, 6);

    let registry = StaticScriptRegistry::build();
    let pick_up = Action::PickUp {
        unit_id: caster_id,
        artifact_id: cage,
    };
    assert!(!expand_actions_with(&state, 0, &registry).contains(&pick_up));
    let before = format!("{state:?}");
    assert!(apply_action_with::<true, _>(&mut state, 0, pick_up, &registry, &mut vec![]).is_err());
    assert_eq!(format!("{state:?}"), before);

    state.players[0].hand.push(card("Swap"));
    act(
        &mut state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Swap {
                first: SwapTarget::Minion {
                    unit_id: prisoner,
                    at: surface(6),
                    placement: None,
                },
                second: SwapTarget::Minion {
                    unit_id: giant,
                    at: surface(3),
                    placement: Some(surface(5)),
                },
            },
        },
    );
    assert_eq!(
        (unit(&state, prisoner).sq, unit(&state, prisoner).cage()),
        (3, None)
    );
    assert_prisoner(&state, giant, cage, 5);
    (state, cage, giant)
}

#[test]
fn displace_moves_an_oversized_cage_prisoner_at_its_shared_portion() {
    let (state, cage, giant) = swap_giant_into_cage();
    for blocked in [false, true] {
        let mut branch = state.clone();
        if blocked {
            branch.sites[17] = Some(Site::played(card("Gnome Hollows"), 0, 17));
        }
        branch.players[0].hand.push(card("Displace"));
        let caster_id = branch.players[0].avatar_unit_id;
        act(
            &mut branch,
            Action::CastSpell {
                source: CastSource::Hand(0),
                caster_id,
                target: CastTarget::Displace(DisplaceTarget::Artifact(cage)),
            },
        );
        act(
            &mut branch,
            Action::ChooseDestination { dest: surface(12) },
        );
        assert_eq!(branch.artifacts[0].sq, 12);
        if blocked {
            let freed = unit(&branch, giant);
            assert_eq!((freed.sq, freed.cage()), (5, None));
            assert!(freed.tapped && !freed.is_disabled());
        } else {
            assert_prisoner(&branch, giant, cage, 11);
        }
    }
}

#[test]
fn atlas_wanderers_site_shift_releases_an_oversized_prisoner_left_behind() {
    let (mut state, _, giant) = swap_giant_into_cage();
    state.players[0].hand.push(card("Atlas Wanderers"));
    act(
        &mut state,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    act(
        &mut state,
        Action::ChooseSiteGenesisTarget {
            source_sq: 6,
            target_sq: 7,
        },
    );
    assert_eq!(state.artifacts[0].sq, 7);
    let freed = unit(&state, giant);
    assert_eq!((freed.sq, freed.cage()), (5, None));
    assert!(freed.tapped && !freed.is_disabled());
}

fn add_artifact(state: &mut GameState, name: &str, sq: u8, bearer: Option<u16>) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: 0,
        controller: 0,
        sq,
        region: Region::Surface,
        carried_by: bearer,
        tapped: false,
        facing: 0,
    });
    id
}

fn cage_placement(
    cage_id: u16,
    unit_id: u16,
    sq: u8,
    rotation: Option<FootprintRotation>,
) -> Action {
    Action::ChoosePlacement {
        placement: Some(Placement::Unit {
            unit_id,
            from: surface(sq),
            to: UnitPlacementTarget::Carrier { artifact_id: cage_id, rotation },
        }),
    }
}

fn shrink_setup(state: &mut GameState) {
    state.sites[19] = Some(Site::played(card("Pond"), 0, 19));
    let caster = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[caster].sq = 6;
}

#[test]
fn cage_genesis_collects_oversized_pivots_before_committing_the_capture() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    shrink_setup(&mut state);
    let first = minion(&mut state, "Mountain Giant", 1, surface(7));
    let second = minion(&mut state, "Mountain Giant", 1, surface(11));
    let ordinary = minion(&mut state, "Field Laborers", 0, surface(15));
    let cargo = add_artifact(&mut state, "Fail-not Bow", 13, Some(first));
    for giant in [first, second] {
        let at = unit(&state, giant).sq;
        cast_magic(&mut state, "Shrink", Some(at), Some(giant));
    }
    let (cage, trace) = cast_cage(&mut state);
    assert!(
        trace
            .iter()
            .all(|hit| !matches!(hit.hook_kind, HookKind::Teleport { .. }))
    );
    assert_eq!(unit(&state, ordinary).sq, 15);
    let choose_first = cage_placement(cage, first, 12, Some(FootprintRotation::Clockwise));
    let choose_second = cage_placement(cage, second, 11, None);
    let choices = expand_actions_with(&state, 0, &registry);
    assert!(choices.contains(&choose_first));
    assert!(!choices.contains(&choose_second));
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    let view = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert!(view.visible_choices.contains(&choose_first));
    let before = format!("{state:?}");
    for (player, action) in [
        (1, choose_first),
        (0, choose_second),
        (0, cage_placement(cage, first, u8::MAX, None)),
    ] {
        assert!(
            apply_action_with::<true, _>(&mut state, player, action, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }
    act(&mut state, choose_first);
    assert_eq!(unit(&state, first).sq, 7);
    assert_eq!(unit(&state, ordinary).sq, 15);
    assert_prisoner_after_choices(
        &mut state,
        choose_second,
        cage,
        first,
        second,
        ordinary,
        cargo,
    );
}

fn assert_prisoner_after_choices(
    state: &mut GameState,
    choice: Action,
    cage: u16,
    first: u16,
    second: u16,
    ordinary: u16,
    cargo: u16,
) {
    let trace = act(state, choice);
    assert_eq!(
        trace
            .iter()
            .filter_map(|hit| match hit.hook_kind {
                HookKind::Teleport { mover, .. } => Some(mover),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [first, second, ordinary],
    );
    assert_prisoner(state, first, cage, 0);
    assert_eq!(
        occupied_squares(unit(state, first)),
        bit(0) | bit(1) | bit(5) | bit(6)
    );
    assert_prisoner(state, second, cage, 6);
    assert_prisoner(state, ordinary, cage, 6);
    let item = state
        .artifacts
        .iter()
        .find(|item| item.id == cargo)
        .unwrap();
    assert_eq!((item.sq, item.carried_by), (1, Some(first)));
    assert!(!state.has_pending_response());
}

#[test]
fn cage_genesis_leaves_an_oversized_minion_without_a_legal_footprint() {
    let mut state = realm();
    shrink_setup(&mut state);
    let caster = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[caster].sq = 8;
    for square in [1, 5, 7] {
        state.sites[square] = None;
    }
    let giant = minion(&mut state, "Mountain Giant", 1, surface(13));
    let ordinary = minion(&mut state, "Field Laborers", 0, surface(2));
    cast_magic(&mut state, "Shrink", Some(13), Some(giant));
    let (cage, _) = cast_cage(&mut state);
    assert_eq!(
        (unit(&state, giant).sq, unit(&state, giant).cage()),
        (13, None)
    );
    assert_prisoner(&state, ordinary, cage, 6);
    assert!(!state.has_pending_response());
}

struct CageArrivalDraw;

impl ScriptRegistry for CageArrivalDraw {
    fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
        // A fixture hook makes an arrival request a draw. Chains supplies
        // the ordinary engine response and exposes any premature next arrival.
        (card.def().name == "Bottomless Pit").then_some(|state, site, id, from, to, _| {
            if from == Some(to)
                || to.sq != site.sq
                || unit(state, id).card != card_by_name("Kettletop Leprechaun").unwrap()
            {
                return;
            }
            sorcery_engine::ecs::execute_hook::<false>(
                state,
                &EffectCtx {
                    source_card: site.card,
                    source_unit: None,
                    controller: site.controller,
                    sq: to.sq,
                    region: to.region,
                    target_sq: None,
                    target_unit: None,
                },
                &[EffectOp::DrawAtlas {
                    count: 1,
                    who: Who::Controller,
                }],
                HookKind::SiteMovement,
                &mut vec![],
            );
        })
    }
}

#[test]
fn cage_genesis_waits_for_an_arrival_draw_before_the_next_arrival() {
    let registry = CageArrivalDraw;
    let mut state = realm();
    shrink_setup(&mut state);
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 0, 6));
    let first = minion(&mut state, "Kettletop Leprechaun", 0, surface(3));
    let giant = minion(&mut state, "Mountain Giant", 1, surface(7));
    let ties = [18, 19].map(|sq| minion(&mut state, "Bosk Troll", 0, surface(sq)));
    add_artifact(&mut state, "Chains of Prometheus", 4, None);
    state.players[0].atlas.push(card("Valley"));
    cast_magic(&mut state, "Shrink", Some(7), Some(giant));
    let (cage, _) = cast_cage(&mut state);
    let mut trace = vec![];
    let turn = cage_placement(cage, giant, 12, Some(FootprintRotation::Clockwise));
    assert!(expand_actions_with(&state, 0, &registry).contains(&turn));
    apply_action_with::<true, _>(&mut state, 0, turn, &registry, &mut trace).unwrap();
    let arrived = |trace: &[TraceHit], id| {
        trace
            .iter()
            .any(|hit| matches!(hit.hook_kind, HookKind::Teleport { mover, .. } if mover == id))
    };
    assert!(arrived(&trace, first));
    assert!(!arrived(&trace, giant), "Frames: {trace:?}");
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        ties.map(|unit_id| Action::ChooseUnit { unit_id })
    );
    let before = format!("{state:?}");
    assert!(apply_action_with::<true, _>(&mut state, 0, turn, &registry, &mut trace).is_err());
    assert_eq!(format!("{state:?}"), before);
    for chosen in ties {
        let mut branch = state.clone();
        let mut after = trace.clone();
        apply_action_with::<true, _>(
            &mut branch,
            0,
            Action::ChooseUnit { unit_id: chosen },
            &registry,
            &mut after,
        )
        .unwrap();
        assert!(arrived(&after, giant));
        assert_eq!(after.iter().filter(|hit| matches!(hit.hook_kind, HookKind::Teleport { mover, .. } if mover == giant)).count(), 1);
        assert!(unit(&branch, chosen).tapped);
        assert!(!branch.has_pending_response());
        assert!(validate_world(View::new(&branch)).is_ok());
    }
}

#[test]
fn cage_genesis_captures_by_effective_power_across_regions_without_a_target_choice() {
    let mut state = realm();
    let ally = minion(&mut state, "Field Laborers", 0, surface(6));
    let enemy = minion(&mut state, "Field Laborers", 1, surface(18));
    let stronger = minion(&mut state, "Field Laborers", 1, surface(17));
    let stronger_slot = state.unit_index(stronger).unwrap();
    state.units[stronger_slot].temp_power = 1;
    let enemy_slot = state.unit_index(enemy).unwrap();
    state.units[enemy_slot].ward = true;
    state.units[enemy_slot].stealth = true;
    state.sites[16] = None;
    let wisp = minion(
        &mut state,
        "Wills-o'-the-Wisp",
        1,
        Loc {
            sq: 16,
            region: Region::Void,
        },
    );
    let avatar = state.players[1].avatar_unit_id;
    let home = unit(&state, avatar).sq;

    let (cage, trace) = cast_cage(&mut state);
    assert_eq!(
        trace
            .iter()
            .filter(
                |hit| hit.card == card("Cage of Sidrak") && hit.hook_kind == HookKind::Genesis
            )
            .count(),
        1
    );
    assert_eq!(
        trace
            .iter()
            .filter(|hit| matches!(hit.hook_kind, HookKind::Teleport { .. }))
            .count(),
        2
    );
    for id in [ally, enemy, wisp] {
        assert_prisoner(&state, id, cage, 6);
    }
    assert!(!unit(&state, enemy).ward);
    assert!(!unit(&state, enemy).stealth);
    assert_eq!(
        (unit(&state, stronger).sq, unit(&state, stronger).cage()),
        (17, None)
    );
    assert_eq!(
        (unit(&state, avatar).sq, unit(&state, avatar).cage()),
        (home, None)
    );
    assert!(!state.has_pending_response());
    let view = observe_for_policy(
        &state,
        1u8.try_into().unwrap(),
        &StaticScriptRegistry::build(),
    );
    assert_eq!(
        view.units.iter().find(|row| row.id == ally).unwrap().cage,
        Some(cage)
    );

    act(&mut state, Action::EndTurn);
    assert_eq!(state.active_player, 1);
    assert_prisoner(&state, enemy, cage, 6);
}

#[test]
fn cage_moves_with_prisoners_and_releases_on_teleport_or_removal() {
    let mut state = realm();
    let ally = minion(&mut state, "Field Laborers", 0, surface(6));
    let enemy = minion(&mut state, "Field Laborers", 1, surface(18));
    let (cage, _) = cast_cage(&mut state);
    let caster_id = state.players[0].avatar_unit_id;
    let blocked = cast_magic(&mut state, "Bury", None, Some(enemy));
    assert!(blocked.iter().all(
        |hit| !matches!(hit.hook_kind, HookKind::ForcedMove { mover, .. } if mover == enemy)
    ));
    assert_prisoner(&state, enemy, cage, 6);

    state.players[0].hand.push(card("Windblast"));
    act(
        &mut state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
        },
    );
    assert_eq!(state.artifacts[0].sq, 7);
    for id in [ally, enemy] {
        assert_prisoner(&state, id, cage, 7);
    }

    state.players[0].hand.push(card("Displace"));
    act(
        &mut state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Displace(DisplaceTarget::Artifact(cage)),
        },
    );
    act(
        &mut state,
        Action::ChooseDestination { dest: surface(13) },
    );
    assert_eq!(state.artifacts[0].sq, 13);
    for id in [ally, enemy] {
        assert_prisoner(&state, id, cage, 13);
    }

    state.players[0].spellbook.push(card("Windblast"));
    cast_magic(&mut state, "Blink", None, None);
    act(
        &mut state,
        Action::Teleport {
            unit_id: ally,
            dest: surface(12),
        },
    );
    act(
        &mut state,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
    assert_eq!(
        (unit(&state, ally).sq, unit(&state, ally).cage()),
        (12, None)
    );
    assert!(!unit(&state, ally).is_disabled());
    assert!(unit(&state, ally).tapped);
    assert_prisoner(&state, enemy, cage, 13);

    let caster = state.unit_index(caster_id).unwrap();
    state.units[caster].sq = 12;
    cast_magic(&mut state, "Dispel", Some(13), None);
    assert!(state.artifacts.is_empty());
    assert!(state.players[0].cemetery.contains(&card("Cage of Sidrak")));
    assert_eq!(
        (unit(&state, enemy).sq, unit(&state, enemy).cage()),
        (13, None)
    );
    assert!(!unit(&state, enemy).is_disabled());
    assert!(unit(&state, enemy).tapped);

    // Reuse the artifact slot at the release point without a new Genesis.
    let replacement = add_artifact(&mut state, "Cage of Sidrak", 13, None);
    assert_ne!(replacement, cage);
    assert_eq!(state.artifacts[0].id, replacement);
    for id in [ally, enemy] {
        assert_eq!(unit(&state, id).cage(), None);
        assert!(!unit(&state, id).is_disabled());
    }
}

#[test]
fn cage_silence_prevents_genesis_and_preserves_an_existing_lock() {
    let mut state = realm();
    let enemy = minion(&mut state, "Field Laborers", 1, surface(18));
    let add_acid_rain = |state: &mut GameState| {
        let id = state.alloc_id();
        state.auras.push(Aura {
            id,
            card: card("Acid Rain"),
            owner: 0,
            controller: 0,
            sq_mask: aura_mask_2x2(6, false),
            entered_turn: 1,
            entered_at: 1,
            animation: None,
            copied_from: None,
            mesmerism: None,
            border: None,
        });
    };
    let mut silenced = state.clone();
    add_acid_rain(&mut silenced);
    let (_, trace) = cast_cage(&mut silenced);
    assert!(trace.iter().all(|hit| hit.hook_kind != HookKind::Genesis));
    assert_eq!(
        (unit(&silenced, enemy).sq, unit(&silenced, enemy).cage()),
        (18, None)
    );

    let (cage, _) = cast_cage(&mut state);
    add_acid_rain(&mut state);
    sorcery_engine::engine::check_state_based(&mut state);
    assert_prisoner(&state, enemy, cage, 6);
    assert!(validate_world(View::new(&state)).is_ok());

    let enemy_slot = state.unit_index(enemy).unwrap();
    state.units[enemy_slot].disabled = true;
    cast_magic(&mut state, "Dispel", Some(6), None);
    assert_eq!(unit(&state, enemy).cage(), None);
    assert!(unit(&state, enemy).is_disabled());
}

// Infusion Factory: "Adjacent artifacts are Automatons with 2 power". Cage of Sidrak FAQ: "If the Cage moves, the
// carried minions move with it."
#[test]
fn a_cage_that_infusion_factory_animates_keeps_its_prisoners() {
    let mut state = realm();
    let prisoner = minion(&mut state, "Foot Soldier", 1, surface(6));
    let (cage, _) = cast_cage(&mut state);
    assert_prisoner(&state, prisoner, cage, 6);
    state.sites[7] = Some(Site::played(card("Infusion Factory"), 0, 7));
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(cage).is_some(), "the Cage is a minion");
    validate_world(View::new(&state)).unwrap();
    // Another minion moves, which checks the whole realm.
    let other = minion(&mut state, "Foot Soldier", 0, surface(12));
    let step = |state: &mut GameState, id: u16, to: u8| {
        act(state, Action::MoveUnit { unit_id: id, dest: surface(to) });
        let stop = Action::ChooseMoveAttack { attacker_id: id, target: None };
        if expand_actions_with(state, 0, &StaticScriptRegistry::build()).contains(&stop) {
            act(state, stop);
        }
        // The opponent's Avatar may intercept.
        if state.has_pending_response() {
            apply_action_with::<false, _>(state, 1, Action::Intercept { unit_id: None }, &StaticScriptRegistry::build(), &mut vec![]).unwrap();
        }
    };
    step(&mut state, other, 17);
    assert_prisoner(&state, prisoner, cage, 6);

    // The Cage steps onto the Factory, to 2, and then to 1, where it's an artifact again.
    for to in [7, 2, 1] {
        let slot = state.unit_index(cage).unwrap();
        state.units[slot].entered_turn = 1;
        state.units[slot].tapped = false;
        step(&mut state, cage, to);
        assert_prisoner(&state, prisoner, cage, to);
    }
    assert!(state.unit_index(cage).is_none());
}

fn animated_cage() -> (GameState, u16, u16) {
    let mut state = realm();
    let prisoner = minion(&mut state, "Foot Soldier", 1, surface(6));
    let (cage, _) = cast_cage(&mut state);
    state.sites[7] = Some(Site::played(card("Infusion Factory"), 0, 7));
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(cage).is_some(), "the Cage is a minion");
    (state, prisoner, cage)
}

// FAQ: "If a minion is somehow no longer carried by the Cage, it is free and no longer disabled."
#[test]
fn an_animated_cage_frees_its_prisoners_when_it_leaves_the_realm() {
    for banished in [false, true] {
        let (mut state, prisoner, cage) = animated_cage();
        if banished {
            sorcery_engine::effects::banish_minion(&mut state, cage, false);
        } else {
            let slot = state.unit_index(cage).unwrap();
            state.units[slot].damage = 9;
            sorcery_engine::engine::check_state_based(&mut state);
        }
        assert!(state.unit_index(cage).is_none());
        assert_eq!((unit(&state, prisoner).cage(), unit(&state, prisoner).is_disabled()), (None, false));
        validate_world(View::new(&state)).unwrap();
    }
}

// Giant Shark: "Whenever another unit enters or moves between sites in this body of water, Giant Shark moves to that
// unit to fight it." Codex, Carrying units: carried units "are moved along with the unit that's carrying them".
#[test]
fn a_pushed_animated_cage_brings_its_prisoners_into_the_new_site() {
    let (mut state, prisoner, cage) = animated_cage();
    for sq in [5, 10] {
        state.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8));
    }
    let shark = minion(&mut state, "Giant Shark", 1, surface(10));
    let caster_id = state.players[0].avatar_unit_id;
    state.players[0].hand.push(card("Windblast"));
    act(&mut state, Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::West)),
    });
    validate_world(View::new(&state)).unwrap();
    let registry = StaticScriptRegistry::build();
    for _ in 0..6 {
        let player = state.action_seat();
        let Some(route) = expand_actions_with(&state, player, &registry).into_iter()
            .find(|action| matches!(action, Action::Pursue { .. })) else { break };
        apply_action_with::<false, _>(&mut state, player, route, &registry, &mut vec![]).unwrap();
        validate_world(View::new(&state)).unwrap();
    }
    assert_eq!(unit(&state, shark).sq, 5);
    assert!(state.unit_index(prisoner).is_none(), "the Shark fought the prisoner");
}

#[test]
fn an_animated_cage_keeps_a_new_prisoner_tapped_and_disabled() {
    let (mut state, prisoner, cage) = animated_cage();
    let slot = state.unit_index(prisoner).unwrap();
    state.units[slot].tapped = false;
    state.units[slot].stealth = true;
    sorcery_engine::engine::check_state_based(&mut state);
    sorcery_engine::effects::move_unit_to(&mut state, cage, 7, sorcery_engine::grid::Region::Surface);
    assert_prisoner(&state, prisoner, cage, 7);
    assert!(!unit(&state, prisoner).stealth);
}

#[test]
fn a_displaced_animated_cage_brings_its_prisoners() {
    let (mut state, prisoner, cage) = animated_cage();
    let caster_id = state.players[0].avatar_unit_id;
    state.players[0].hand.push(card("Displace"));
    act(&mut state, Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Displace(DisplaceTarget::Minion { unit_id: cage, at: surface(6) }),
    });
    act(&mut state, Action::ChooseDestination { dest: surface(12) });
    assert_prisoner(&state, prisoner, cage, 12);
    validate_world(View::new(&state)).unwrap();
}

// FAQ: "If the Cage moves, the carried minions move with it." Undertaker Engine can burrow the Cage.
#[test]
fn a_cage_that_undertaker_engine_burrows_brings_its_prisoners() {
    let mut state = realm();
    let prisoner = minion(&mut state, "Foot Soldier", 0, surface(12));
    let engine = minion(&mut state, "Foot Soldier", 0, surface(6));
    let slot = state.unit_index(engine).unwrap();
    state.units[slot].card = card("Undertaker Engine");
    let (cage, _) = cast_cage(&mut state);
    assert_prisoner(&state, prisoner, cage, 6);
    act(&mut state, Action::EndTurn);
    act(&mut state, Action::ChooseEntity { entity_id: Some(cage) });
    let buried = state.artifacts.iter().find(|artifact| artifact.id == cage).unwrap();
    let held = unit(&state, prisoner);
    assert_eq!((buried.sq, buried.region), (6, Region::Underground));
    assert_eq!((held.sq, held.region, held.cage()), (6, Region::Underground, Some(cage)));
}

// Cage of Sidrak FAQ: "If a minion is somehow no longer carried by the Cage, it is free and no longer disabled."
#[test]
fn a_transformed_giant_stays_locked_only_where_the_cage_is() {
    let locations = {
        let (state, _, giant) = swap_giant_into_cage();
        sorcery_engine::ecs::geometry::occupied_squares(unit(&state, giant))
    };
    for sq in (0..20u8).filter(|&sq| locations & bit(sq) != 0) {
        let (mut state, cage, giant) = swap_giant_into_cage();
        state.gain_mana(0, 20);
        for threshold in 16..20 {
            state.sites[threshold] = Some(Site::played(card("Pristine Paradise"), 0, threshold as u8));
        }
        cast_magic(&mut state, "Pollimorph", None, Some(giant));
        act(&mut state, Action::ChooseDestination { dest: surface(sq) });
        let frog = unit(&state, giant);
        assert_eq!((frog.sq, frog.cage()), (sq, (sq == 6).then_some(cage)));
        assert_eq!(frog.is_disabled(), sq == 6);
    }
}
