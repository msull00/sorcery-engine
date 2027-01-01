use super::*;
use sorcery_engine::effects::{
    banish_minion, bounce_minion, conjure_artifact_for, kill_minion, sacrifice_minion,
};
use sorcery_engine::engine::{DeckChoice, Picks, check_state_based};

fn pickup(state: &mut GameState, carrier: u16, rider: u16) {
    let units = Picks::from([rider]);
    play(
        state,
        Action::PickUpCargo {
            unit_id: carrier,
            cargo: units,
        },
    );
}

// A loose relic supplies no affinity, even to its owner. Use the threshold
// observable to the player so a stale owner or controller cannot satisfy this.
#[test]
fn a_relics_control_follows_its_bearer_and_ends_on_drop() {
    for owner in [0, 1] {
        for player in [0, 1] {
            for avatar in [false, true] {
                let mut state = realm(player);
                let unit_id = if avatar {
                    state.players[usize::from(player)].avatar_unit_id
                } else {
                    put(&mut state, "Foot Soldier", player, 6)
                };
                let sq = unit(&state, unit_id).sq;
                let check = |s: &GameState, held| {
                    assert_eq!(s.thresholds_of(player).fire, 5 + u8::from(held));
                    assert_eq!(s.thresholds_of(1 - player).fire, 0);
                    assert_eq!(s.artifacts[0].owner, owner);
                    assert_eq!(
                        s.artifacts[0].carried_by,
                        if held { Some(unit_id) } else { None }
                    );
                };
                conjure_artifact_for(&mut state, "Ruby Core", owner, sq, Region::Surface, None);
                let artifact_id = state.artifacts[0].id;
                check(&state, false);
                play(
                    &mut state,
                    Action::PickUp {
                        unit_id,
                        artifact_id,
                    },
                );
                check(&state, true);
                play(
                    &mut state,
                    Action::Drop {
                        unit_id,
                        artifact_id,
                    },
                );
                check(&state, false);
                refused(
                    &state,
                    player,
                    Action::PickUp {
                        unit_id,
                        artifact_id,
                    },
                );
            }
        }
    }
}

#[test]
fn only_carriable_artifacts_can_be_cast_onto_an_ally() {
    for player in [0, 1] {
        for name in [
            "Ruby Core",
            "Sword and Shield",
            "The Immortal Throne",
            "Clay Golem",
        ] {
            let mut state = realm(player);
            state.players[usize::from(player)].hand.push(card(name));
            let ally = put(&mut state, "Bosk Troll", player, 6);
            let enemy = put(&mut state, "Foot Soldier", 1 - player, 6);
            let avatar = state.players[usize::from(player)].avatar_unit_id;
            for unit_id in [ally, enemy, avatar] {
                let cast = Action::CastCarriedArtifact {
                    hand_idx: 0,
                    unit_id,
                };
                if unit_id == enemy || !matches!(name, "Ruby Core" | "Sword and Shield") {
                    refused(&state, player, cast);
                } else {
                    let mut branch = state.clone();
                    play(&mut branch, cast);
                    let artifact = &branch.artifacts[0];
                    assert_eq!(artifact.card, card(name));
                    assert_eq!(artifact.carried_by, Some(unit_id));
                    assert_eq!(artifact.sq, unit(&state, unit_id).sq);
                }
            }
        }
    }
}

// The artifact and passenger remain in the realm on four different exits.
// The passenger keeps its own equipment.
#[test]
fn every_ordinary_exit_drops_passengers_and_preserves_nested_equipment() {
    let exits: [fn(&mut GameState, u16); 4] =
        [kill_minion, sacrifice_minion, bounce_minion, |s, id| {
            banish_minion(s, id, false)
        }];
    for player in [0, 1] {
        let mut state = realm(player);
        let horse = put(&mut state, "War Horse", player, 6);
        let rider = put(&mut state, "Foot Soldier", player, 6);
        pickup(&mut state, horse, rider);
        for (id, name) in [(horse, "Ruby Core"), (rider, "Aquamarine Core")] {
            conjure_artifact_for(&mut state, name, 1 - player, 6, Region::Surface, Some(id));
        }
        assert_eq!(state.artifacts.len(), 2);
        for exit in exits {
            let mut branch = state.clone();
            exit(&mut branch, horse);
            check_state_based(&mut branch);
            assert!(branch.unit_index(horse).is_none());
            let passenger = unit(&branch, rider);
            assert_eq!(
                (passenger.sq, passenger.region, passenger.carried_by),
                (6, Region::Surface, None)
            );
            assert_eq!(branch.artifacts.len(), 2);
            for old in &state.artifacts {
                let new = branch.artifacts.iter().find(|a| a.id == old.id).unwrap();
                assert_eq!(
                    (new.card, new.owner, new.sq, new.region),
                    (old.card, 1 - player, 6, Region::Surface)
                );
                assert_eq!(
                    new.carried_by,
                    old.carried_by.filter(|&bearer| bearer != horse)
                );
            }
        }
    }
}

#[test]
fn an_automaton_can_be_a_passenger_but_is_never_loose_equipment() {
    let mut state = realm(0);
    let horse = put(&mut state, "War Horse", 0, 6);
    state.players[0].hand.push(card("Clay Golem"));
    play(
        &mut state,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    let golem = state
        .units
        .iter()
        .find(|u| u.card == card("Clay Golem"))
        .unwrap()
        .id;
    refused(
        &state,
        0,
        Action::PickUp {
            unit_id: horse,
            artifact_id: golem,
        },
    );
    pickup(&mut state, horse, golem);
    assert_eq!(unit(&state, golem).carried_by, Some(horse));
    assert!(state.artifacts.is_empty());
}

#[test]
fn losing_the_carry_ability_immediately_drops_the_passenger() {
    let mut state = realm(0);
    let horse = put(&mut state, "War Horse", 0, 6);
    let rider = put(&mut state, "Bosk Troll", 0, 6);
    pickup(&mut state, horse, rider);
    put(&mut state, "Sister Stefánia", 1, 7);
    check_state_based(&mut state);
    assert!(unit(&state, horse).silenced);
    assert_eq!(unit(&state, rider).carried_by, None);
}

#[test]
fn a_mount_must_leave_a_barred_passenger_behind() {
    for name in ["Foot Soldier", "Bosk Troll"] {
        let mut state = realm(0);
        state.sites[7] = Some(Site::played(card("Gnome Hollows"), 0, 7));
        let horse = put(&mut state, "War Horse", 0, 6);
        let rider = put(&mut state, name, 0, 6);
        pickup(&mut state, horse, rider);
        play(
            &mut state,
            Action::MoveUnit {
                unit_id: horse,
                dest: surface(7),
            },
        );
        assert_eq!(unit(&state, horse).sq, 7);
        let rider = unit(&state, rider);
        assert_eq!(
            (rider.sq, rider.carried_by),
            if name == "Foot Soldier" {
                (7, Some(horse))
            } else {
                (6, None)
            }
        );
    }
}

// Carrying Units, Forced Movement. The rider is already attached before it
// gains the prohibition, so the move itself must recheck that permission.
#[test]
fn a_rider_that_gains_immunity_to_forced_movement_stays_behind() {
    for immune in [false, true] {
        let mut state = realm(0);
        let horse = put(&mut state, "War Horse", 0, 6);
        let rider = put(&mut state, "Bosk Troll", 0, 6);
        pickup(&mut state, horse, rider);
        if immune {
            super::abilities::equip_bust(&mut state, 0, rider, "Talamh Dreig");
        }
        assert_eq!(unit(&state, rider).carried_by, Some(horse));
        assert_eq!(
            state
                .unit_keywords(unit(&state, rider))
                .has(Keywords::IMMUNE_TO_FORCED_MOVEMENT),
            immune
        );
        play(
            &mut state,
            Action::MoveUnit {
                unit_id: horse,
                dest: surface(7),
            },
        );
        assert_eq!(unit(&state, horse).sq, 7);
        let rider = unit(&state, rider);
        assert_eq!(
            (rider.sq, rider.carried_by),
            if immune { (6, None) } else { (7, Some(horse)) }
        );
    }
}

#[test]
fn a_rider_can_use_granted_voidwalk_to_leave_its_mount() {
    let mut state = realm(0);
    state.sites[7] = None;
    let horse = put(&mut state, "Phantom Steed", 0, 6);
    let rider = put(&mut state, "Bosk Troll", 0, 6);
    pickup(&mut state, horse, rider);
    play(
        &mut state,
        Action::MoveUnit {
            unit_id: horse,
            dest: Loc {
                sq: 7,
                region: Region::Void,
            },
        },
    );
    assert_eq!(unit(&state, rider).region, Region::Void);
    assert!(
        state
            .unit_keywords(unit(&state, rider))
            .has(Keywords::VOIDWALK)
    );
    play(
        &mut state,
        Action::MoveUnit {
            unit_id: rider,
            dest: surface(8),
        },
    );
    let rider = unit(&state, rider);
    assert_eq!(
        (rider.sq, rider.region, rider.carried_by),
        (8, Region::Surface, None)
    );
    assert!(!state.unit_keywords(rider).has(Keywords::VOIDWALK));
    assert_eq!(unit(&state, horse).region, Region::Void);
}

// The Enchantress gives an aura the minion type for a limited time. It may
// carry a relic on any portion and must leave it there when animation expires.
#[test]
fn an_aura_drops_equipment_when_it_ceases_to_be_a_minion() {
    for sq in [6, 7, 11, 12] {
        let mut state = realm(0);
        state.players[0].hand.push(card("Flood"));
        play(
            &mut state,
            Action::CastAura {
                hand_idx: 0,
                anchor_sq: 6,
            },
        );
        let aura = state.auras[0].id;
        let caster = state.players[0].avatar_unit_id;
        unit_mut(&mut state, caster).card = card("Enchantress");
        state.players[0].hand.push(card("Bosk Troll"));
        play(
            &mut state,
            Action::CastMinion {
                hand_idx: 0,
                sq: 4,
                region: Region::Surface,
            },
        );
        play(
            &mut state,
            Action::AnimateAura {
                aura_id: Some(aura),
            },
        );
        conjure_artifact_for(&mut state, "Ruby Core", 0, sq, Region::Surface, None);
        let artifact_id = state.artifacts[0].id;
        play(
            &mut state,
            Action::PickUp {
                unit_id: aura,
                artifact_id,
            },
        );
        assert_eq!(state.artifacts[0].carried_by, Some(aura));
        play(&mut state, Action::EndTurn);
        play(
            &mut state,
            Action::DrawChoice {
                deck: DeckChoice::Atlas,
            },
        );
        play(&mut state, Action::EndTurn);
        assert!(state.unit_index(aura).is_none());
        assert_eq!(state.auras[0].id, aura);
        let relic = &state.artifacts[0];
        assert_eq!(
            (relic.id, relic.sq, relic.carried_by),
            (artifact_id, sq, None)
        );
    }
}

// Can't Drop forbids even an opponent's instruction to drop, but cannot
// keep an artifact attached once its bearer is gone.
#[test]
fn a_forced_drop_keeps_only_protected_equipment_until_the_bearer_leaves() {
    let mut state = realm(0);
    let enemy = put(&mut state, "Foot Soldier", 1, 6);
    for name in ["Blade of Thorns", "Sword and Shield"] {
        conjure_artifact_for(&mut state, name, 1, 6, Region::Surface, Some(enemy));
    }
    assert_eq!(state.artifacts.len(), 2);
    state.players[0].hand.push(card("Attack by Night"));
    let caster_id = state.players[0].avatar_unit_id;
    play(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_unit: None,
            target_sq: None,
        },
    );
    assert_eq!(state.artifacts[0].carried_by, Some(enemy));
    assert_eq!(state.artifacts[1].carried_by, None);
    banish_minion(&mut state, enemy, false);
    check_state_based(&mut state);
    assert!(
        state
            .artifacts
            .iter()
            .all(|a| a.carried_by.is_none() && a.sq == 6)
    );
}

// Can't Drop names both effects. The prohibition can come from the bearer
// or the artifact. Acid Rain only silences the latter.
#[test]
fn the_squire_and_attack_by_night_apply_the_same_active_drop_prohibitions() {
    let mut missed = Vec::new();
    for effect in ["Shameless Squire", "Attack by Night"] {
        for (bearer, item, acid, retained) in [
            ("Foot Soldier", "Sword and Shield", false, false),
            ("Foot Soldier", "Blade of Thorns", false, true),
            ("Lord of Greed", "Sword and Shield", false, true),
            ("Lord of Greed", "Sword and Shield", true, true),
            ("Foot Soldier", "Blade of Thorns", true, false),
            ("Foot Soldier", "Magnetic Muzzle", true, false),
            ("Foot Soldier", "Tabula Rasa", true, false),
        ] {
            let mut state = realm(0);
            let id = put(&mut state, bearer, 1, 6);
            conjure_artifact_for(&mut state, item, 1, 6, Region::Surface, Some(id));
            if acid {
                state.players[0].hand.push(card("Acid Rain"));
                play(
                    &mut state,
                    Action::CastAura {
                        hand_idx: 0,
                        anchor_sq: 6,
                    },
                );
            }
            check_state_based(&mut state);
            assert_eq!(state.artifacts[0].carried_by, Some(id));
            state.players[0].hand.push(card(effect));
            if effect == "Shameless Squire" {
                play(
                    &mut state,
                    Action::CastMinion {
                        hand_idx: 0,
                        sq: 7,
                        region: Region::Surface,
                    },
                );
                let unit_id = state.units.last().unwrap().id;
                play(&mut state, Action::OrderGenesis { unit_id });
                assert!(unit(&state, id).tapped);
            } else {
                let caster_id = state.players[0].avatar_unit_id;
                play(
                    &mut state,
                    Action::CastMagic {
                        hand_idx: 0,
                        caster_id,
                        target_unit: None,
                        target_sq: None,
                    },
                );
            }
            if state.artifacts[0].carried_by != retained.then_some(id) {
                missed.push((effect, bearer, item, acid));
            }
        }
    }
    assert!(
        missed.is_empty(),
        "effect, bearer, item, acid rain {missed:?}"
    );
}

// Codex, Token and Banished. A printed token and a copy both leave the
// game permanently. The ordinary card with the very same face must still
// be accounted for in its owner's pile. RB26.10 pp. 7 and 12.
#[test]
fn token_exits_never_create_a_card_in_another_zone() {
    let exits: [fn(&mut GameState, u16); 4] =
        [kill_minion, sacrifice_minion, bounce_minion, |s, id| {
            banish_minion(s, id, false)
        }];
    for owner in [0, 1] {
        let mut state = realm(owner);
        let printed = put(&mut state, "Skeleton", owner, 5);
        let original = put(&mut state, "Locusts of Illyria", owner, 6);
        play(&mut state, Action::EndTurn);
        play(&mut state, Action::ChooseDestination { dest: surface(7) });
        let copy = state.units.iter().find(|u| u.sq == 7).unwrap().id;
        assert_eq!(unit(&state, copy).card, unit(&state, original).card);
        for (id, physical) in [(printed, false), (copy, false), (original, true)] {
            for (kind, exit) in exits.into_iter().enumerate() {
                let mut branch = state.clone();
                exit(&mut branch, id);
                check_state_based(&mut branch);
                assert!(branch.unit_index(id).is_none());
                for (seat, before) in state.players.iter().enumerate() {
                    let mut expected = before.clone();
                    if physical && seat == usize::from(owner) {
                        let face = unit(&state, id).physical_card();
                        match kind {
                            0 | 1 => expected.cemetery.push(face),
                            2 => expected.hand.push(face),
                            3 => expected.banished.push(face),
                            _ => unreachable!(),
                        }
                    }
                    let after = &branch.players[seat];
                    assert_eq!(after.hand, expected.hand);
                    assert_eq!(after.cemetery, expected.cemetery);
                    assert_eq!(after.banished, expected.banished);
                    assert_eq!(after.atlas, expected.atlas);
                    assert_eq!(after.spellbook, expected.spellbook);
                    assert_eq!(after.collection, expected.collection);
                }
            }
        }
    }
}
