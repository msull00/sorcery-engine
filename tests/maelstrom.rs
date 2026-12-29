use sorcery_engine::engine::DamageOrigin;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{
    geometry::occupied_squares,
    observation::observe_for_policy,
    query::{View, validate_world},
};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, OptionalEffect, Placement, UnitPlacementTarget, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Border, CardinalDirection, Loc, Region, bit};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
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
        4,
        0,
        GameFormat::Constructed,
    );
    state.turn = 3;
    state.phase = Phase::Main;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = match sq {
            12 => "Maelström",
            4 | 6..=8 | 11 | 13 | 16..=18 => "Pond",
            _ => "Valley",
        };
        *site = Some(Site::played(card(name), u8::from(sq == 12), sq as u8));
    }
    state.players[1].atlas.push(card("Valley"));
    state
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn minion(state: &mut GameState, name: &str, seat: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, seat, sq, region).unwrap()
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn response(accept: bool) -> Action {
    Action::ChooseOptional { effect: OptionalEffect::PullTowardSite { sq: 12 }, accept }
}

fn portion(unit_id: u16, from: u8, to: u8) -> Action {
    Action::ChoosePlacement {
        placement: Some(Placement::Unit {
            unit_id,
            from: surface(from),
            to: UnitPlacementTarget::TowardSite { sq: 12, dest: surface(to) },
        }),
    }
}

#[track_caller]
fn act(state: &mut GameState, seat: u8, action: Action) -> Vec<TraceHit> {
    let registry = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, seat, &registry).contains(&action),
        "{action:?}"
    );
    let mut trace = vec![];
    apply_action_with::<true, _>(state, seat, action, &registry, &mut trace).unwrap();
    assert!(validate_world(View::new(state)).is_ok());
    trace
}

fn artifact(state: &mut GameState, name: &str, seat: u8, sq: u8, carrier: Option<u16>) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: seat,
        controller: seat,
        sq,
        region: Region::Surface,
        carried_by: carrier,
        facing: 0,
        tapped: false,
    });
    id
}

#[test]
fn maelstrom_declares_each_giants_portion_then_commits_the_entire_cohort() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let first = minion(&mut state, "Mountain Giant", 0, 6, Region::Surface);
    let second = minion(&mut state, "Mountain Giant", 1, 6, Region::Surface);
    let horse = minion(&mut state, "War Horse", 0, 13, Region::Surface);
    let swimmer = minion(&mut state, "Coral-Reef Kelpie", 1, 17, Region::Underwater);
    let detached = minion(&mut state, "Field Laborers", 1, 4, Region::Surface);
    let avatar = state.players[0].avatar_unit_id;
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].sq = 13;
    let whip = artifact(&mut state, "Bull Whip", 0, 13, None);
    let bow = artifact(&mut state, "Fail-not Bow", 0, 7, Some(first));
    act(
        &mut state,
        0,
        Action::PickUpCargo {
            unit_id: horse,
            artifacts: 1,
            units: 1 << avatar_slot,
        },
    );

    let trace = act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.active_player, 1);
    assert_eq!(
        trace
            .iter()
            .filter(
                |hit| hit.card == card("Maelström") && hit.hook_kind == HookKind::StartOfTurn
            )
            .count(),
        1
    );
    let initial = [response(false), response(true)];
    assert_eq!(state.pending_choice_source(1, initial[0]), Some(card("Maelström")));
    assert_eq!(state.pending_choice_source(0, initial[0]), None);
    let before = format!("{state:?}");
    for invalid in [
        Action::ChooseOptional { effect: OptionalEffect::CopySpell, accept: true },
        Action::ChooseOptional { effect: OptionalEffect::PullTowardSite { sq: 0 }, accept: true },
        portion(first, 7, 12),
    ] {
        assert!(apply_action_with::<true, _>(&mut state, 1, invalid, &registry, &mut vec![]).is_err());
        assert_eq!(format!("{state:?}"), before);
    }
    assert_eq!(expand_actions_with(&state, 1, &registry), initial);
    assert_eq!(
        observe_for_policy(&state, 1u8.try_into().unwrap(), &registry).visible_choices,
        initial
    );
    assert!(expand_actions_with(&state, 0, &registry).is_empty());

    let mut declined = state.clone();
    act(&mut declined, 1, initial[0]);
    assert_eq!(unit(&declined, horse).sq, 13);
    assert_eq!(unit(&declined, first).sq, 6);
    assert!(
        expand_actions_with(&declined, 1, &registry).contains(&Action::DrawChoice {
            deck: DeckChoice::Atlas
        })
    );

    act(&mut state, 1, initial[1]);
    let choices = expand_actions_with(&state, 1, &registry);
    for expected in [
        portion(first, 7, 12),
        portion(first, 11, 12),
        portion(first, 12, 12),
    ] {
        assert!(choices.contains(&expected), "{choices:?}");
    }
    let before = format!("{state:?}");
    for (seat, invalid) in [
        (0, portion(first, 7, 12)),
        (1, initial[1]),
        (1, Action::ChoosePlacement { placement: None }),
        (1, portion(second, 7, 12)),
        (1, portion(first, 12, 8)),
    ] {
        assert!(
            apply_action_with::<true, _>(&mut state, seat, invalid, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }
    act(&mut state, 1, portion(first, 7, 12));
    assert_eq!(unit(&state, first).sq, 6);
    assert_eq!(unit(&state, swimmer).sq, 17);
    assert_eq!(unit(&state, horse).sq, 13);
    let mut stays = state.clone();
    act(&mut stays, 1, portion(second, 12, 12));
    assert_eq!(unit(&stays, second).sq, 6);
    assert_eq!(unit(&stays, horse).sq, 12);

    let trace = act(&mut state, 1, portion(second, 11, 12));
    assert_eq!(
        occupied_squares(unit(&state, first)),
        bit(11) | bit(12) | bit(16) | bit(17)
    );
    assert_eq!(
        occupied_squares(unit(&state, second)),
        bit(7) | bit(8) | bit(12) | bit(13)
    );
    assert_eq!(
        (unit(&state, swimmer).sq, unit(&state, swimmer).region),
        (12, Region::Underwater)
    );
    assert_eq!(unit(&state, horse).sq, 12);
    assert_eq!(
        (unit(&state, avatar).sq, unit(&state, avatar).carried_by),
        (12, Some(horse))
    );
    assert_eq!(unit(&state, detached).sq, 4);
    for (id, location, bearer) in [(whip, 12, horse), (bow, 12, first)] {
        let item = state.artifacts.iter().find(|row| row.id == id).unwrap();
        assert_eq!((item.sq, item.carried_by), (location, Some(bearer)));
    }
    assert_eq!(
        trace
            .iter()
            .filter(|hit| matches!(hit.hook_kind, HookKind::ForcedStep { .. }))
            .count(),
        5
    );
    act(
        &mut state,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    );
    assert_eq!(state.phase, Phase::Main);
}

#[test]
fn maelstrom_commits_other_pulls_before_crossing_deathrites_and_the_turn_draw() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let victim = minion(&mut state, "Pookas", 0, 11, Region::Surface);
    let other = minion(&mut state, "Field Laborers", 1, 17, Region::Surface);
    let adtonitum = minion(&mut state, "Adtonitum", 0, 13, Region::Surface);
    let caster = *state.avatar_of(1).unwrap();
    artifact(
        &mut state,
        "Kythera Mechanism",
        1,
        caster.sq,
        Some(caster.id),
    );
    state.players[1]
        .hand
        .extend([card("Valley"), card("Bone Spear")]);
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card("Wall of Fire"),
        owner: 1,
        controller: 1,
        sq_mask: bit(11) | bit(12),
        entered_turn: 1,
        entered_at: 1,
        animation: None,
        copied_from: None,
        mesmerism: None,
        border: Some(Border {
            square: 11,
            direction: CardinalDirection::East,
        }),
    });
    act(&mut state, 0, Action::EndTurn);
    let trace = act(&mut state, 1, response(true));
    assert_eq!(unit(&state, other).sq, 12);
    assert!(
        trace
            .iter()
            .any(|hit| matches!(hit.hook_kind, HookKind::WallOfFire { .. }))
    );
    let draw = Action::DrawChoice {
        deck: DeckChoice::Atlas,
    };
    let options = [0, 1].map(|outcome| Action::ChooseRandomOutcome { outcome });
    assert_eq!(expand_actions_with(&state, 1, &registry), options);
    for choice in options {
        let mut branch = state.clone();
        act(&mut branch, 1, choice);
        assert!(branch.unit_index(victim).is_none());
        assert_eq!(unit(&branch, other).sq, 12);
        assert_eq!(unit(&branch, adtonitum).sq, 12);
        assert_eq!(
            expand_actions_with(&branch, 0, &registry),
            [false, true].map(|deal_damage| Action::ChooseDamage { origin: DamageOrigin::Unit(adtonitum), deal: deal_damage }),
        );
        assert!(expand_actions_with(&branch, 1, &registry).is_empty());
        act(
            &mut branch,
            0,
            Action::ChooseDamage { origin: DamageOrigin::Unit(adtonitum), deal: false },
        );
        assert!(expand_actions_with(&branch, 1, &registry).contains(&draw));
        act(&mut branch, 1, draw);
        assert_eq!(branch.phase, Phase::Main);
    }
}

// "Pull" means each location is closer to the source. The minion doesn't have to stay in the water.
#[test]
fn maelstrom_pulls_a_minion_onto_land_that_is_closer() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for (sq, name) in [(5, "Pond"), (6, "Pond"), (10, "Pond"), (15, "Pond"), (7, "Valley"), (11, "Valley")] {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    let floating = minion(&mut state, "Field Laborers", 0, 6, Region::Surface);
    let sunk = minion(&mut state, "Coral-Reef Kelpie", 0, 6, Region::Underwater);
    let ashore = minion(&mut state, "Field Laborers", 0, 11, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 1, response(true));
    let choices = expand_actions_with(&state, 1, &registry);
    assert_eq!(choices, [portion(floating, 6, 7), portion(floating, 6, 11)]);
    act(&mut state, 1, portion(floating, 6, 7));
    assert_eq!(unit(&state, floating).sq, 7);
    assert_eq!((unit(&state, sunk).sq, unit(&state, sunk).region), (6, Region::Underwater), "no region change");
    assert_eq!(unit(&state, ashore).sq, 11, "it wasn't in the water");
}
