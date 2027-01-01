use super::*;
use sorcery_engine::engine::{DamagePrevention, DamageRedirect, PreventionKind, UnitEffect};

fn summon(state: &mut GameState, name: &str, sq: u8) -> u16 {
    let seat = state.active_player;
    for (idx, site) in state.sites.iter_mut().enumerate() {
        let face = ["Valley", "Spire", "Arid Desert", "Stream"][idx % 4];
        *site = Some(Site::played(card(face), seat, idx as u8));
    }
    state.players[seat as usize].hand = vec![card(name)];
    state.gain_mana(seat, 20);
    act(
        state,
        seat,
        Action::CastMinion {
            hand_idx: 0,
            sq,
            region: Region::Surface,
        },
    );
    state
        .units
        .iter()
        .find(|u| u.card == card(name) && u.controller == seat)
        .unwrap()
        .id
}

// Codex, Modifying Damage. A voluntary redirect is the controller's decision,
// including damage and strikes that occur before a summon finishes.
#[test]
fn a_bodyguard_may_accept_or_decline_damage_from_each_kind_of_genesis() {
    let mut skipped = vec![];
    for seat in [0, 1] {
        for (name, origin) in [
            ("Vile Imp", 6),
            ("Lava Elemental", 6),
            ("Static Servant", 7),
            ("Flayer", 6),
            ("Wraetannis Titan", 7),
            ("Archangel Michael", 6),
            ("Archangel Raphael", 6),
            ("Dreadwing", 6),
        ] {
            let mut state = realm(seat);
            let defending = if name == "Dreadwing" { seat } else { 1 - seat };
            let from = state.players[defending as usize].avatar_unit_id;
            get_mut(&mut state, from).sq = 7;
            let guard = minion(&mut state, "Royal Bodyguard", defending, 8);
            get_mut(&mut state, guard).ward = true;
            if name == "Lava Elemental" {
                minion(&mut state, "Bosk Troll", seat, 5);
            }
            let source = summon(&mut state, name, origin);
            if matches!(name, "Archangel Michael" | "Archangel Raphael") {
                act(&mut state, seat, Action::OrderEntryKeyword { unit_id: source });
            }
            let amount = match name {
                "Vile Imp" | "Lava Elemental" => {
                    act(
                        &mut state,
                        seat,
                        Action::ChooseEntity {
                            entity_id: Some(from),
                        },
                    );
                    2
                }
                "Archangel Michael" => {
                    act(
                        &mut state,
                        seat,
                        Action::ChooseUnitStep {
                            unit_id: source,
                            dest: surface(7),
                        },
                    );
                    4
                }
                "Archangel Raphael" => {
                    act(
                        &mut state,
                        seat,
                        Action::ChooseUnitEffect {
                            unit_id: from,
                            effect: UnitEffect::Strike,
                        },
                    );
                    4
                }
                "Dreadwing" => 4,
                "Wraetannis Titan" => 6,
                _ => 1,
            };
            if !state.has_pending_response() {
                skipped.push((name, seat, get(&state, from).life));
                continue;
            }
            assert_eq!(get(&state, from).life, 20, "{name}");
            assert!(get(&state, guard).ward);
            for accept in [false, true] {
                let mut branch = state.clone();
                let choice = accept.then_some(DamageRedirect::Printed { unit_id: guard });
                act(
                    &mut branch,
                    defending,
                    Action::ChooseDamageRedirect { from, choice },
                );
                assert_eq!(get(&branch, guard).ward, !accept, "{name}");
                assert_eq!(
                    get(&branch, from).life,
                    if accept { 20 } else { 20 - amount },
                    "{name}"
                );
                assert!(!branch.has_pending_response(), "{name}");
            }
        }
    }
    assert!(
        skipped.is_empty(),
        "skipped redirects (source, active seat, life after hit) {skipped:?}"
    );
}

fn prevent(unit_id: u16, effect: DamagePrevention) -> Action {
    Action::ChooseDamagePrevention { unit_id, effect }
}

// Codex, Preventing Damage. Active player first even if the other victim
// entered earlier. All damage waits until the last prevention decision.
#[test]
fn a_genesis_batch_waits_for_both_players_prevention_choices_before_landing() {
    for seat in [0, 1] {
        for name in ["Flayer", "Static Servant"] {
            let mut s = realm(seat);
            let enemy = minion(&mut s, "Tufted Turtles", 1 - seat, 7);
            let ally = minion(&mut s, "Tufted Turtles", seat, 7);
            let other = minion(&mut s, "Bosk Troll", 1 - seat, 7);
            for id in [enemy, ally] {
                get_mut(&mut s, id).ward = true;
            }
            summon(&mut s, name, 7);
            for first in [
                DamagePrevention::Ward,
                DamagePrevention::Spend(PreventionKind::Printed),
            ] {
                let mut b = s.clone();
                assert_eq!(get(&b, other).damage, 0, "{name}");
                assert!(choices(&b, 1 - seat).is_empty());
                act(&mut b, seat, prevent(ally, first));
                assert_eq!(get(&b, other).damage, 0);
                assert!(get(&b, enemy).ward);
                assert_eq!(get(&b, ally).ward, first != DamagePrevention::Ward);
                act(&mut b, 1 - seat, prevent(enemy, DamagePrevention::Ward));
                assert!(!get(&b, enemy).ward);
                for id in [enemy, ally] {
                    assert_eq!(get(&b, id).damage, 0);
                }
                assert_eq!(get(&b, other).damage, 1);
                assert!(!b.has_pending_response());
            }
        }
    }
}

// Codex, Strike and End Phase. A fixed amount is still a strike and its
// prevention choices resolve before the turn passes and damage clears.
#[test]
fn end_phase_waits_for_prevention_of_a_strike_using_a_rolled_amount() {
    for seat in [0, 1] {
        let mut s = realm(seat);
        minion(&mut s, "Tusslin' Trolls", seat, 6);
        // A friendly target keeps Ward through targeting, so both effects
        // can prevent the strike itself.
        let target = minion(&mut s, "Tufted Turtles", seat, 7);
        get_mut(&mut s, target).ward = true;
        act(&mut s, seat, Action::EndTurn);
        act(
            &mut s,
            seat,
            Action::ChooseEntity {
                entity_id: Some(target),
            },
        );
        assert_eq!(s.active_player, seat);
        assert!(get(&s, target).ward);
        assert!(choices(&s, seat).contains(&prevent(
            target,
            DamagePrevention::Spend(PreventionKind::Printed)
        )));
        act(&mut s, seat, prevent(target, DamagePrevention::Ward));
        assert!(!get(&s, target).ward);
        assert_eq!(s.active_player, 1 - seat);
    }
}

// Codex, Modifying Damage. Redirecting a hit changes the recipient, not
// the declared target of the move or activation that generated it.
#[test]
fn activated_and_movement_damage_allow_a_bodyguard_to_intervene() {
    use sorcery_engine::effects::conjure_artifact_for;
    use sorcery_engine::engine::Activation;
    use sorcery_engine::grid::CardinalDirection;
    let mut skipped = vec![];
    for seat in [0, 1] {
        for (name, damage) in [
            ("Gloam Toads", None),
            ("Far East Assassin", Some(3)),
            ("Balor of the Evil Eye", Some(2)),
            ("Slag Slug", Some(2)),
        ] {
            let mut state = realm(seat);
            let source = minion(&mut state, name, seat, 6);
            let from = state.players[(1 - seat) as usize].avatar_unit_id;
            get_mut(&mut state, from).sq = if name == "Slag Slug" { 6 } else { 7 };
            let guard = minion(&mut state, "Royal Bodyguard", 1 - seat, 11);
            get_mut(&mut state, guard).ward = true;
            let target_square = if matches!(name, "Gloam Toads" | "Slag Slug") {
                6
            } else {
                7
            };
            let activation = |ability| Action::ActivateAbility {
                source_id: source,
                ability,
            };
            let action = match name {
                "Slag Slug" => Action::MoveUnit {
                    unit_id: source,
                    dest: surface(7),
                },
                "Balor of the Evil Eye" => activation(Activation::Aim(CardinalDirection::East)),
                "Far East Assassin" => {
                    conjure_artifact_for(
                        &mut state,
                        "All-terrain Vestments",
                        seat,
                        6,
                        Region::Surface,
                        Some(source),
                    );
                    activation(Activation::ThrowArtifact {
                        artifact_id: state.artifacts[0].id,
                        target_id: from,
                    })
                }
                _ => activation(Activation::Printed {
                    slot: 0,
                    target_unit: Some(from),
                    target_sq: Some(6),
                }),
            };
            act(&mut state, seat, action);
            let accept = Action::ChooseDamageRedirect {
                from,
                choice: Some(DamageRedirect::Printed { unit_id: guard }),
            };
            if !choices(&state, 1 - seat).contains(&accept) {
                skipped.push((name, seat, get(&state, from).life));
                continue;
            }
            assert_eq!(get(&state, from).life, 20);
            let mut decline = state.clone();
            act(
                &mut decline,
                1 - seat,
                Action::ChooseDamageRedirect { from, choice: None },
            );
            assert_eq!(
                get(&decline, from).life,
                20 - damage.unwrap_or_else(|| i16::from(card(name).def().attack.unwrap()))
            );
            assert!(get(&decline, guard).ward);
            act(&mut state, 1 - seat, accept);
            assert_eq!(get(&state, from).life, 20);
            assert_eq!(get(&state, from).sq, target_square);
            assert!(!get(&state, guard).ward);
            assert_eq!(get(&state, guard).sq, 11);
        }
    }
    assert!(skipped.is_empty(), "skipped redirects {skipped:?}");
}

// Codex, New Events Interrupt the Storyline. The second step of a Genesis
// waits for the first step's strike including any damage decisions.
#[test]
fn a_rolling_striker_waits_for_prevention_and_resumes_its_second_step_once() {
    for (seat, origin, dest) in [(0, 6, 16), (1, 16, 6)] {
        let mut s = realm(seat);
        let first = minion(&mut s, "Tufted Turtles", 1 - seat, 11);
        get_mut(&mut s, first).ward = true;
        let second = minion(&mut s, "Bosk Troll", 1 - seat, dest);
        let wheel = summon(&mut s, "Hotwheel", origin);
        assert_eq!(get(&s, wheel).sq, 11);
        assert_eq!(get(&s, second).damage, 0);
        for effect in [
            DamagePrevention::Ward,
            DamagePrevention::Spend(PreventionKind::Printed),
        ] {
            let mut b = s.clone();
            act(&mut b, 1 - seat, prevent(first, effect));
            assert_eq!(get(&b, first).ward, effect != DamagePrevention::Ward);
            assert_eq!(get(&b, first).damage, 0);
            assert_eq!(get(&b, wheel).sq, dest);
            assert_eq!(get(&b, second).damage, 2);
            assert!(!b.has_pending_response());
        }
    }
}

// Codex, Damage. The affected player selects a redirect when two mandatory
// effects apply. Neither card can consume the same hit twice.
#[test]
fn either_gawain_can_take_a_chosen_genesis_hit_before_prevention() {
    for name in ["Bitten", "Hailstriker", "Clamor of Harpies"] {
        let mut s = realm(0);
        let sq = if name == "Clamor of Harpies" { 6 } else { 7 };
        let victim = minion(
            &mut s,
            if name == "Clamor of Harpies" {
                "Foot Soldier"
            } else {
                "Hellhounds"
            },
            1,
            sq,
        );
        let guards = [sq - 5, sq + 5].map(|loc| minion(&mut s, "Sir Gawain", 1, loc));
        for id in guards {
            get_mut(&mut s, id).ward = true;
        }
        summon(&mut s, name, 6);
        let id = (name != "Hailstriker").then_some(victim);
        let at = (name != "Bitten").then_some(surface(sq));
        act(&mut s, 0, Action::ChooseGenesisTarget { id, at });
        for guard in guards {
            let mut b = s.clone();
            act(
                &mut b,
                1,
                Action::ChooseDamageRedirect {
                    from: victim,
                    choice: Some(DamageRedirect::Printed { unit_id: guard }),
                },
            );
            assert_eq!(get(&b, victim).damage, 0);
            assert_eq!(get(&b, victim).is_disabled(), name == "Hailstriker");
            for other in guards {
                assert_eq!(get(&b, other).ward, other != guard);
            }
            assert!(!b.has_pending_response());
        }
    }
}

// Codex, Strike. The next step of a charge must wait for every recipient of
// the preceding strike, even if different players prevent different hits.
#[test]
fn a_charge_waits_for_both_sides_of_a_simultaneous_strike() {
    use sorcery_engine::engine::Activation;
    for seat in [0, 1] {
        let mut s = realm(seat);
        let source_id = minion(&mut s, "Bull Demons of Adum", seat, 5);
        let first = minion(&mut s, "Tufted Turtles", 1 - seat, 6);
        let ally = minion(&mut s, "Tufted Turtles", seat, 6);
        for id in [first, ally] {
            get_mut(&mut s, id).ward = true;
        }
        let last = minion(&mut s, "Foot Soldier", 1 - seat, 8);
        act(
            &mut s,
            seat,
            Action::ActivateAbility {
                source_id,
                ability: Activation::Printed {
                    slot: 0,
                    target_sq: Some(8),
                    target_unit: None,
                },
            },
        );
        assert_eq!(get(&s, source_id).sq, 6);
        act(&mut s, seat, prevent(ally, DamagePrevention::Ward));
        assert_eq!(get(&s, source_id).sq, 6);
        assert!(s.unit_index(last).is_some());
        act(
            &mut s,
            1 - seat,
            prevent(first, DamagePrevention::Spend(PreventionKind::Printed)),
        );
        assert_eq!(get(&s, source_id).sq, 8);
        assert!(!get(&s, ally).ward);
        assert!(get(&s, first).ward);
        assert!(s.unit_index(last).is_none());
        assert!(!s.has_pending_response());
    }
}

// Codex, Modifying Damage. A replacement neither cancels the independent
// healing nor allows it to happen before the damage decision.
#[test]
fn a_lure_finishes_the_move_then_the_damage_then_the_heal() {
    use sorcery_engine::engine::Activation;
    let mut s = realm(0);
    let source_id = minion(&mut s, "Abaddon Succubus", 0, 6);
    let avatar = s.players[0].avatar_unit_id;
    get_mut(&mut s, avatar).life = 15;
    let from = minion(&mut s, "Amazon Warriors", 1, 7);
    let guards = [1, 11].map(|sq| minion(&mut s, "Sir Gawain", 1, sq));
    act(
        &mut s,
        0,
        Action::ActivateAbility {
            source_id,
            ability: Activation::Printed {
                slot: 0,
                target_sq: None,
                target_unit: Some(from),
            },
        },
    );
    assert_eq!(get(&s, from).sq, 6);
    assert_eq!(get(&s, avatar).life, 15);
    for guard in guards {
        let mut b = s.clone();
        act(
            &mut b,
            1,
            Action::ChooseDamageRedirect {
                from,
                choice: Some(DamageRedirect::Printed { unit_id: guard }),
            },
        );
        assert_eq!(get(&b, guard).damage, 2);
        assert_eq!(get(&b, from).damage, 0);
        assert_eq!(get(&b, avatar).life, 17);
        assert!(!b.has_pending_response());
    }
}

// Codex, Modifying Damage. A standalone hit uses the same replies as a cast.
#[test]
fn low_level_damage_and_strikes_offer_both_bodyguard_replies() {
    for seat in [0, 1] {
        for strike in [false, true] {
            let mut state = realm(seat);
            let defender = 1 - seat;
            let from = state.players[defender as usize].avatar_unit_id;
            get_mut(&mut state, from).sq = 7;
            let guard = minion(&mut state, "Royal Bodyguard", defender, 8);
            get_mut(&mut state, guard).ward = true;
            let attacker = minion(&mut state, "Bosk Troll", seat, 7);
            if strike {
                sorcery_engine::engine::strike_unit(&mut state, attacker, from);
            } else {
                sorcery_engine::effects::deal_damage_from(&mut state, card("Zap!"), [(from, 1)]);
            }
            assert_eq!(state.response_player(), Some(defender), "strike={strike}");
            // A second event cannot overwrite an unanswered redirect.
            sorcery_engine::engine::strike_unit(&mut state, attacker, guard);
            sorcery_engine::effects::deal_damage_from(&mut state, card("Zap!"), [(guard, 1)]);
            assert_eq!(get(&state, from).life, 20);
            assert!(get(&state, guard).ward);
            for accept in [false, true] {
                let mut branch = state.clone();
                let choice = accept.then_some(DamageRedirect::Printed { unit_id: guard });
                act(
                    &mut branch,
                    defender,
                    Action::ChooseDamageRedirect { from, choice },
                );
                assert_eq!(get(&branch, guard).ward, !accept);
                let damage = if strike { 3 } else { 1 };
                assert_eq!(
                    get(&branch, from).life,
                    if accept { 20 } else { 20 - damage }
                );
                assert!(!branch.has_pending_response());
            }
        }
    }
}

// Codex, Preventing Damage. A choice holds back the whole simultaneous batch.
#[test]
fn low_level_prevention_waits_for_the_owner_before_any_hit_lands() {
    for seat in [0, 1] {
        for strike in [false, true] {
            let mut state = realm(seat);
            let victim = minion(&mut state, "Tufted Turtles", 1 - seat, 7);
            get_mut(&mut state, victim).ward = true;
            let other = minion(&mut state, "Bosk Troll", seat, 7);
            if strike {
                sorcery_engine::engine::strike_unit(&mut state, other, victim);
            } else {
                sorcery_engine::effects::deal_damage_from(
                    &mut state,
                    card("Minor Explosion"),
                    [(other, 1), (victim, 1)],
                );
            }
            assert_eq!(state.response_player(), Some(1 - seat), "strike={strike}");
            assert!(get(&state, victim).ward);
            assert_eq!(get(&state, other).damage, 0);
            for effect in [
                DamagePrevention::Ward,
                DamagePrevention::Spend(PreventionKind::Printed),
            ] {
                let mut branch = state.clone();
                act(&mut branch, 1 - seat, prevent(victim, effect));
                assert_eq!(get(&branch, victim).ward, effect != DamagePrevention::Ward);
                assert_eq!(get(&branch, victim).damage, 0);
                assert_eq!(get(&branch, other).damage, i16::from(!strike));
                assert!(!branch.has_pending_response());
            }
        }
    }
}

#[test]
fn low_level_damage_starts_sanctuary_flight_after_the_last_prevention() {
    for delayed in [false, true] {
        let mut state = realm(1);
        state.sites[6] = Some(Site::played(card("Mount Ussar Sanctuary"), 0, 6));
        let avatar = state.players[0].avatar_unit_id;
        let turtles = minion(&mut state, "Tufted Turtles", 1, 7);
        get_mut(&mut state, turtles).ward = delayed;
        sorcery_engine::effects::deal_damage_from(
            &mut state,
            card("Minor Explosion"),
            [(avatar, 20), (turtles, 1)],
        );
        if delayed {
            assert_eq!(get(&state, avatar).life, 20);
            act(&mut state, 1, prevent(turtles, DamagePrevention::Ward));
        }
        assert_eq!(get(&state, avatar).life, 0);
        assert_eq!(state.response_player(), Some(0));
        let routes = choices(&state, 0);
        assert_eq!(routes.len(), 2);
        for route in routes {
            assert!(matches!(route, Action::MoveByPath { unit_id, .. } if unit_id == avatar));
            let mut branch = state.clone();
            act(&mut branch, 0, route);
            assert_eq!(get(&branch, avatar).sq, 6);
            assert!(get(&branch, avatar).ward);
            assert!(!branch.has_pending_response());
        }
    }
}
