use sorcery_engine::session::Player;
use sorcery_engine::engine::{CastSource, CastTarget, MovementTarget};
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Border, CardinalDirection, Loc, Region, bit};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

use CardinalDirection::{East, North};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(hand: &[&str]) -> GameState {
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
        *site = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    state.sites[4] = Some(Site::played(card("Valley"), 0, 4));
    state.sites[5] = Some(Site::played(card("Stream"), 0, 5));
    state.players[0]
        .hand
        .extend(hand.iter().map(|name| card(name)));
    state.gain_mana(0, 10);
    state
}

fn border(square: u8, direction: CardinalDirection) -> Border {
    Border { square, direction }
}

fn wall(square: u8, direction: CardinalDirection) -> Action {
    Action::CastBorderAura {
        hand_idx: 0,
        border: border(square, direction),
    }
}

fn move_to(unit_id: u16, sq: u8) -> Action {
    Action::MoveUnit {
        unit_id,
        dest: Loc {
            sq,
            region: Region::Surface,
        },
    }
}

fn summon(state: &mut GameState, name: &str, sq: u8) -> u16 {
    let id = summon_token_at(state, name, 0, sq, Region::Surface).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

#[track_caller]
fn commit(state: &mut GameState, action: Action, registry: &StaticScriptRegistry) {
    assert!(
        expand_actions_with(state, 0, registry).contains(&action),
        "missing {action:?}"
    );
    apply_action_with::<false, _>(state, 0, action, registry, &mut vec![]).unwrap();
}

#[track_caller]
fn reject(state: &GameState, action: Action, registry: &StaticScriptRegistry) {
    let offers = expand_actions_with(state, 0, registry);
    assert!(!offers.contains(&action), "unexpected {action:?}");
    let mut rejected = state.clone();
    assert!(
        apply_action_with::<false, _>(&mut rejected, 0, action, registry, &mut vec![]).is_err()
    );
    assert_eq!(rejected.players[0].hand, state.players[0].hand);
    assert_eq!(rejected.available_mana(0), state.available_mana(0));
    assert_eq!(expand_actions_with(&rejected, 0, registry), offers);
}

#[test]
fn cast_requires_an_owned_site_and_an_in_bounds_border() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Wall of Ice", "Acid Rain"]);
    state.sites[7].as_mut().unwrap().controller = 1;
    state.sites[8].as_mut().unwrap().is_rubble = true;
    state.sites[11] = None;
    for action in [
        wall(7, North),
        wall(8, North),
        wall(11, North),
        wall(9, East),
        wall(u8::MAX, East),
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 6,
        },
        Action::CastBorderAura {
            hand_idx: 1,
            border: border(6, East),
        },
    ] {
        reject(&state, action, &registry);
    }

    let mana = state.available_mana(0);
    let mut toward_void = state.clone();
    commit(&mut toward_void, wall(6, North), &registry);
    assert_eq!(toward_void.auras[0].sq_mask, bit(6) | bit(11));

    commit(&mut state, wall(6, East), &registry);
    assert_eq!(state.available_mana(0), mana - 2);
    assert_eq!(state.players[0].hand, [card("Acid Rain")]);
    assert_eq!(state.auras[0].border, Some(border(6, East)));
    assert_eq!(state.auras[0].sq_mask, bit(6) | bit(7));

    let ordinary = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .find(|action| matches!(action, Action::CastAura { hand_idx: 0, .. }))
        .unwrap();
    commit(&mut state, ordinary, &registry);
    #[cfg(feature = "serde")]
    {
        let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
        assert_eq!(snapshot["auras"][0]["border"]["square"], 6);
        assert!(snapshot["auras"][1].get("border").is_none());
    }
}

#[test]
fn wall_blocks_ground_from_both_sides_until_dispelled() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Wall of Ice", "Dispel"]);
    let south = summon(&mut state, "Field Laborers", 6);
    let north = summon(&mut state, "Field Laborers", 11);
    let flier = summon(&mut state, "Cloud Spirit", 6);
    let caster_id = state.players[0].avatar_unit_id;
    let caster = state.unit_index(caster_id).unwrap();
    state.units[caster].sq = 6;

    commit(&mut state, wall(6, North), &registry);
    reject(&state, move_to(south, 11), &registry);
    reject(&state, move_to(north, 6), &registry);
    commit(&mut state.clone(), move_to(flier, 11), &registry);
    commit(&mut state.clone(), move_to(south, 7), &registry);

    for square in [6, 11] {
        let mut broken = state.clone();
        commit(
            &mut broken,
            Action::CastMagic {
                hand_idx: 0,
                caster_id,
                target_sq: Some(square),
                target_unit: None,
            },
            &registry,
        );
        assert!(broken.auras.is_empty());
        assert_eq!(
            broken.players[0]
                .cemetery
                .iter()
                .filter(|&&id| id == card("Wall of Ice"))
                .count(),
            1
        );
        commit(&mut broken, move_to(south, 11), &registry);
    }
}

#[test]
fn windblast_shifts_the_border_with_its_two_square_aura() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Wall of Ice", "Windblast"]);
    let old = summon(&mut state, "Field Laborers", 5);
    let shifted = summon(&mut state, "Field Laborers", 6);
    commit(&mut state, wall(6, North), &registry);
    let caster_id = state.players[0].avatar_unit_id;
    commit(
        &mut state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Movement(MovementTarget::Direction(East)),
        },
        &registry,
    );
    assert_eq!(state.auras[0].border, Some(border(7, North)));
    assert_eq!(state.auras[0].sq_mask, bit(7) | bit(12));
    reject(&state, move_to(shifted, 12), &registry);
    commit(&mut state, move_to(old, 11), &registry);
}

#[test]
fn wall_can_span_a_connected_perimeter_and_preserves_its_footprint() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Wall of Ice"]);
    let unit = summon(&mut state, "Field Laborers", 16);
    reject(&state, wall(16, North), &registry);
    state.magellan_wrap = true;
    commit(&mut state, wall(16, North), &registry);
    assert_eq!(state.auras[0].sq_mask, bit(16) | bit(1));
    reject(&state, move_to(unit, 1), &registry);
    state.magellan_wrap = false;
    assert_eq!(state.auras[0].sq_mask, bit(16) | bit(1));
    state.magellan_wrap = true;
    reject(&state, move_to(unit, 1), &registry);
}

// Megamoeba "moves by extending a single pseudopod from any part of itself." The part on 5 can't cross the wall, so the
// one on 11 makes the step, and the artifact on 5 stays.
#[test]
fn a_pseudopod_does_not_take_an_artifact_through_a_wall() {
    for walled in [true, false] {
        let mut state = realm(&["Wall of Ice"]);
        let amoeba = summon_token_at(&mut state, "Megamoeba", 0, 11, Region::Surface).unwrap();
        let slot = state.unit_index(amoeba).unwrap();
        state.units[slot].entered_turn = 1;
        for sq in [10, 5] {
            sorcery_engine::effects::move_unit_to(&mut state, amoeba, sq, Region::Surface);
        }
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 5, Region::Surface, Some(amoeba));
        if walled {
            apply_action_with::<false, _>(&mut state, 0, wall(5, CardinalDirection::East), &StaticScriptRegistry::build(), &mut vec![]).unwrap();
        }
        apply_action_with::<false, _>(&mut state, 0, move_to(amoeba, 6), &StaticScriptRegistry::build(), &mut vec![]).unwrap();
        if !walled {
            let choose = Action::ChooseStepOrigin {
                unit_id: amoeba,
                from: Loc { sq: 5, region: Region::Surface },
                dest: Loc { sq: 6, region: Region::Surface },
            };
            apply_action_with::<false, _>(&mut state, 0, choose, &StaticScriptRegistry::build(), &mut vec![]).unwrap();
        }
        assert!(!state.has_pending_response());
        assert_eq!(state.artifacts[0].sq, if walled { 5 } else { 6 });
    }
}

// FAQ, Megamoeba and Windblast. The caster chooses the moving portion
// of each expanding enemy before any of the pushes take effect.
#[test]
fn windblast_declares_pseudopods_before_pushing_the_group_together() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Windblast"]);
    let a = summon_token_at(&mut state, "Megamoeba", 1, 6, Region::Surface).unwrap();
    let b = summon_token_at(&mut state, "Megamoeba", 1, 11, Region::Surface).unwrap();
    for (id, sq) in [(a, 8), (b, 13)] {
        sorcery_engine::effects::move_unit_to(&mut state, id, sq, Region::Surface);
    }
    let soldier = summon(&mut state, "Foot Soldier", 1);
    let caster_id = state.players[0].avatar_unit_id;
    commit(&mut state, Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Movement(MovementTarget::Direction(East)),
    }, &registry);
    let surface = |sq| Loc { sq, region: Region::Surface };
    let choice = |unit_id, sq| Action::ChooseStepOrigin { unit_id, from: surface(sq), dest: surface(sq + 1) };
    assert_eq!(state.pending_choice_source(Player::P0, choice(a, 6)), Some(card("Windblast")));
    commit(&mut state, choice(a, 6), &registry);
    let squares = |s: &GameState, id| sorcery_engine::ecs::geometry::occupied_squares(&s.units[s.unit_index(id).unwrap()]);
    assert_eq!(squares(&state, a), bit(6) | bit(8));
    assert_eq!(squares(&state, soldier), bit(1));
    commit(&mut state, choice(b, 13), &registry);
    assert_eq!(squares(&state, a), bit(6) | bit(7) | bit(8));
    assert_eq!(squares(&state, b), bit(11) | bit(13) | bit(14));
    assert_eq!(squares(&state, soldier), bit(2));
    assert!(!state.has_pending_response());
}

fn wall_during_blink(sq: u8, direction: CardinalDirection) -> (GameState, u16) {
    let registry = StaticScriptRegistry::build();
    let mut state = realm(&["Wall of Ice", "Blink"]);
    let caster_id = state.players[0].avatar_unit_id;
    let caster = state.unit_index(caster_id).unwrap();
    state.units[caster].card = card("Enchantress");
    state.players[0].spellbook.push(card("Blink"));
    commit(&mut state, wall(sq, direction), &registry);
    // The wall was already in play when this turn began.
    state.auras[0].entered_turn = 1;
    let id = state.auras[0].id;
    commit(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
        &registry,
    );
    commit(
        &mut state,
        Action::AnimateAura { aura_id: Some(id) },
        &registry,
    );
    (state, id)
}

fn animated_wall(sq: u8, direction: CardinalDirection) -> (GameState, u16) {
    let registry = StaticScriptRegistry::build();
    let (mut state, id) = wall_during_blink(sq, direction);
    let caster_id = state.players[0].avatar_unit_id;
    commit(
        &mut state,
        Action::Teleport {
            unit_id: caster_id,
            dest: Loc {
                sq: 1,
                region: Region::Surface,
            },
        },
        &registry,
    );
    commit(
        &mut state,
        Action::DrawChoice {
            deck: sorcery_engine::engine::DeckChoice::Spellbook,
        },
        &registry,
    );
    (state, id)
}

#[test]
fn animated_ice_cannot_step_on_the_ground_in_either_orientation() {
    let registry = StaticScriptRegistry::build();
    for (sq, direction, dest) in [(2, East, 7), (2, East, 3), (8, North, 3), (8, North, 7)] {
        let (state, id) = animated_wall(sq, direction);
        reject(&state, move_to(id, dest), &registry);
    }
}

#[test]
fn dock_needs_a_legal_step_from_animated_ice() {
    use sorcery_engine::engine::SiteTarget;

    let registry = StaticScriptRegistry::build();
    let (mut state, id) = animated_wall(2, East);
    state.sites[4] = Some(Site::played(card("Innsmouth Dock"), 0, 4));
    let lure = |unit| Action::ActivateSite {
        sq: 4,
        target: SiteTarget::Unit(unit),
    };
    let other = summon(&mut state, "Field Laborers", 3);
    reject(&state, lure(id), &registry);
    let mut flying = state.clone();
    let index = flying.unit_index(id).unwrap();
    flying.units[index].temp_keywords.0 |= sorcery_engine::cards::Keywords::AIRBORNE;
    commit(&mut flying, lure(id), &registry);
    assert_eq!(flying.auras[0].sq_mask, bit(3) | bit(4));
    commit(&mut state, lure(other), &registry);
    assert_eq!(state.units[state.unit_index(other).unwrap()].sq, 4);
}

#[test]
fn animated_ice_can_fly_or_teleport_and_keeps_its_border() {
    let registry = StaticScriptRegistry::build();
    for fly in [true, false] {
        let (mut state, id) = if fly {
            animated_wall(2, East)
        } else {
            wall_during_blink(2, East)
        };
        let index = state.unit_index(id).unwrap();
        if fly {
            state.units[index].temp_keywords.0 |= sorcery_engine::cards::Keywords::AIRBORNE;
            commit(&mut state, move_to(id, 7), &registry);
        } else {
            commit(
                &mut state,
                Action::Teleport {
                    unit_id: id,
                    dest: Loc {
                        sq: 7,
                        region: Region::Surface,
                    },
                },
                &registry,
            );
        }
        assert_eq!(state.units[index].sq, 7);
        assert_eq!(state.auras[0].sq_mask, bit(7) | bit(8));
        assert_eq!(state.auras[0].border, Some(border(7, East)));
    }
}

#[test]
fn silenced_ice_can_step_and_a_giant_can_straddle_stationary_ice() {
    let registry = StaticScriptRegistry::build();
    let (mut state, id) = animated_wall(2, East);
    summon(&mut state, "Sisters of Silence", 3);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.units[state.unit_index(id).unwrap()].silenced);
    commit(&mut state, move_to(id, 7), &registry);

    let mut state = realm(&["Wall of Ice"]);
    let giant = summon(&mut state, "Mountain Giant", 6);
    commit(&mut state, wall(6, East), &registry);
    commit(&mut state, move_to(giant, 7), &registry);
}
