//! Interact and Drop. Stealth and permission to drop are independent, observable
//! consequences of an interaction. Check the transition through real action windows.
use super::*;
use sorcery_engine::effects::conjure_artifact_for;
use sorcery_engine::engine::{Activation, CemeteryCard};
use sorcery_engine::grid::CardinalDirection;

fn give_artifact(s: &mut GameState, id: u16) -> Action {
    let u = *get(s, id);
    conjure_artifact_for(s, "Amethyst Core", u.controller, u.sq, u.region, Some(id));
    let drop = Action::Drop {
        unit_id: id,
        artifact_id: s.artifacts.last().unwrap().id,
    };
    assert!(choices(s, u.controller).contains(&drop));
    drop
}

#[test]
fn basic_movement_pauses_drop_while_an_attack_is_pending() {
    for (player, from, to) in [(0, 7, 12), (1, 12, 7)] {
        let mut state = realm(player);
        let id = minion(&mut state, "Bosk Troll", player, from);
        get_mut(&mut state, id).stealth = true;
        let drop = give_artifact(&mut state, id);
        act(
            &mut state,
            player,
            Action::MoveUnit {
                unit_id: id,
                dest: surface(to),
            },
        );
        assert!(!choices(&state, player).contains(&drop));
        assert!(
            apply_action_with::<false, _>(&mut state.clone(), player, drop, &*CARDS, &mut vec![])
                .is_err()
        );
        act(
            &mut state,
            player,
            Action::ChooseMoveAttack {
                attacker_id: id,
                target: None,
            },
        );
        assert!(get(&state, id).tapped);
        assert!(get(&state, id).stealth);
        act(&mut state, player, drop);
        assert!(get(&state, id).stealth);
    }
}

#[test]
fn replacing_a_site_strike_with_a_rescue_still_interacts() {
    for (player, sq) in [(0, 12), (1, 7)] {
        let mut state = realm(player);
        let attacker_id = minion(&mut state, "Dame Britomart", player, sq);
        let drop = give_artifact(&mut state, attacker_id);
        let owner = player as usize;
        state.players[owner].cemetery.push(card("Field Laborers"));
        let enemy_life = state.avatar_of(1 - player).unwrap().life;
        act(&mut state, player, Action::AttackSite { attacker_id, sq });
        act(
            &mut state,
            player,
            Action::ChooseCemeteryCard {
                card: Some(CemeteryCard {
                    owner: player,
                    index: 0,
                }),
            },
        );
        assert!(state.players[owner].cemetery.is_empty());
        assert_eq!(state.avatar_of(1 - player).unwrap().life, enemy_life);
        assert!(!state.has_pending_response());
        assert!(!choices(&state, player).contains(&drop));
    }
}

#[test]
fn activating_an_ability_interacts_even_if_the_projectile_misses() {
    for direction in CardinalDirection::ALL {
        let mut state = realm(0);
        let source_id = minion(&mut state, "Cherubim", 0, 7);
        get_mut(&mut state, source_id).stealth = true;
        let drop = give_artifact(&mut state, source_id);
        act(
            &mut state,
            0,
            Action::ActivateAbility {
                source_id,
                ability: Activation::Aim(direction),
            },
        );
        assert!(!get(&state, source_id).stealth);
        assert!(!choices(&state, 0).contains(&drop));
    }
}

#[test]
fn an_end_trigger_interacts_only_on_a_hit_including_prevented_damage() {
    for (direction, sq) in [(CardinalDirection::East, 8), (CardinalDirection::West, 6)] {
        for hit in [false, true] {
            for ward in [false, true] {
                let mut state = realm(0);
                let source = minion(&mut state, "Colicky Dragonettes", 0, 7);
                get_mut(&mut state, source).stealth = true;
                let target = minion(&mut state, "Bosk Troll", 1, if hit { sq } else { 12 });
                get_mut(&mut state, target).ward = ward;
                act(&mut state, 0, Action::EndTurn);
                assert_eq!(state.active_player, 0);
                act(&mut state, 0, Action::ChooseDirection { direction });
                assert_eq!(state.active_player, 1);
                assert_eq!(get(&state, target).ward, ward && !hit);
                assert_eq!(get(&state, source).stealth, !hit, "hit {hit}, Ward {ward}");
            }
        }
    }
}

#[test]
fn immobile_units_may_attack_here_but_only_take_forced_movement() {
    for player in 0..=1 {
        let mut state = realm(player);
        let attacker_id = minion(&mut state, "Pudge Butcher", player, 7);
        let target_id = minion(&mut state, "Foot Soldier", 1 - player, 7);
        assert!(!choices(&state, player).iter().any(|a| matches!(a,
            Action::MoveUnit{unit_id,dest} if *unit_id==attacker_id && *dest!=surface(7)
        )));
        act(
            &mut state,
            player,
            Action::AttackUnit {
                attacker_id,
                target_id,
            },
        );
        assert!(state.unit_index(target_id).is_none());
    }
}

// Interact 7–8. An end trigger without a recipient leaves Stealth intact.
// A prevented hit still interacts, whether the source checks here or adjacent.
#[test]
fn triggered_area_damage_interacts_if_and_only_if_something_is_hit() {
    for (name, near) in [("Infernal Legion", true), ("Redbreast Robin", false)] {
        for (sq, hit) in [(6, true), (7, near), (12, false)] {
            for ward in [true, false] {
                let mut state = realm(0);
                let source = minion(&mut state, name, 0, 6);
                get_mut(&mut state, source).stealth = true;
                let target = minion(&mut state, "Amazon Warriors", 1, sq);
                get_mut(&mut state, target).ward = ward;
                act(&mut state, 0, Action::EndTurn);
                assert_eq!(state.active_player, 1);
                assert_eq!(get(&state, target).ward, ward && !hit, "{name} {sq}");
                assert_eq!(get(&state, source).stealth, !hit, "{name} {sq} {ward}");
            }
        }
    }
}

// §116.7–8. A triggered site hit counts even if the site spends Ward.
#[test]
fn an_end_trigger_hitting_a_warded_site_still_interacts() {
    for active in 0..=1 {
        for ward in [false, true] {
            let mut s = realm(active);
            s.sites[7] = Some(Site::played(card("Valley"), 1 - active, 7));
            s.sites[7].as_mut().unwrap().ward = ward;
            let source = minion(&mut s, "Orm Infestor", active, 7);
            get_mut(&mut s, source).stealth = true;
            act(&mut s, active, Action::EndTurn);
            assert_eq!(s.active_player, 1 - active);
            assert_eq!(
                s.avatar_of(1 - active).unwrap().life,
                if ward { 20 } else { 19 }
            );
            assert!(!s.sites[7].unwrap().ward);
            assert!(!get(&s, source).stealth, "seat {active}, Ward {ward}");
        }
    }
}

// §116.3. A legal cast consumes the caster's interaction even if a Ward
// nullifies the spell. A rejected declaration leaves that permission intact.
#[test]
fn ward_cannot_restore_drop_or_stealth_to_the_spellcaster() {
    for active in 0..=1 {
        for ward in [false, true] {
            let mut s = realm(active);
            let player = active as usize;
            let first = 10 * player;
            s.sites[first] = Some(Site::played(card("Wasteland"), active, first as u8));
            let caster_id = minion(&mut s, "Apprentice Wizard", active, 7);
            let other = minion(&mut s, "Apprentice Wizard", active, 7);
            let victim = minion(&mut s, "Bosk Troll", 1 - active, 7);
            get_mut(&mut s, victim).ward = ward;
            get_mut(&mut s, caster_id).stealth = true;
            get_mut(&mut s, other).stealth = true;
            let drop = give_artifact(&mut s, caster_id);
            let ally_drop = give_artifact(&mut s, other);
            s.players[player].hand = vec![card("Zap!")];
            s.gain_mana(active, 3);
            let zap = |target_unit| Action::CastMagic {
                hand_idx: 0,
                caster_id,
                target_sq: Some(7),
                target_unit: Some(target_unit),
            };
            let rejected = zap(u16::MAX);
            let original = choices(&s, active);
            assert!(!original.contains(&rejected));
            assert!(
                apply_action_with::<false, _>(&mut s, active, rejected, &*CARDS, &mut vec![])
                    .is_err()
            );
            assert_eq!(choices(&s, active), original);
            assert!(get(&s, caster_id).stealth);
            act(&mut s, active, zap(victim));
            assert_eq!(get(&s, victim).damage, i16::from(!ward));
            assert!(!get(&s, victim).ward);
            assert!(!get(&s, caster_id).stealth);
            assert!(get(&s, other).stealth);
            assert!(!choices(&s, active).contains(&drop));
            assert!(
                apply_action_with::<false, _>(&mut s, active, drop, &*CARDS, &mut vec![]).is_err()
            );
            act(&mut s, active, ally_drop);
        }
    }
}

#[test]
fn avatar_site_ability_blocks_single_and_grouped_drops() {
    use sorcery_engine::cards::CardType;

    for avatar in sorcery_engine::generated_cards::CARDS
        .iter()
        .filter(|c| c.card_type == CardType::Avatar && !matches!(c.name, "Magician" | "Pathfinder"))
    {
        let mut state = realm_with_avatar(0, avatar.name);
        state.sites[1] = None;
        state.players[0].hand.push(card("Valley"));
        let unit_id = state.players[0].avatar_unit_id;
        let play = Action::AvatarPlaySite { hand_idx: 0, sq: 1 };
        for count in 1..=2 {
            give_artifact(&mut state, unit_id);
            let drops: Vec<_> = choices(&state, 0)
                .into_iter()
                .filter(|a| matches!(a, Action::Drop { .. } | Action::DropArtifacts { .. }))
                .collect();
            assert_eq!(
                drops.len(),
                if count == 1 { 1 } else { 3 },
                "{}",
                avatar.name
            );
            for action in [play, Action::AvatarDrawSite] {
                let mut next = state.clone();
                act(&mut next, 0, action);
                let offers = choices(&next, 0);
                for &drop in &drops {
                    assert!(
                        !offers.contains(&drop),
                        "{} offered {drop:?} after {action:?}",
                        avatar.name
                    );
                    assert!(
                        apply_action_with::<false, _>(&mut next, 0, drop, &*CARDS, &mut vec![])
                            .is_err(),
                        "{} accepted {drop:?} after {action:?}",
                        avatar.name
                    );
                }
            }
        }
    }
}

#[test]
fn start_draw_leaves_drop_available_on_the_next_turn() {
    use sorcery_engine::engine::DeckChoice;

    let mut state = realm_with_avatar(0, "Animist");
    let id = state.players[0].avatar_unit_id;
    let drop = give_artifact(&mut state, id);
    let mut empty = state.clone();
    empty.players[0].atlas.clear();
    assert!(
        apply_action_with::<false, _>(&mut empty, 0, Action::AvatarDrawSite, &*CARDS, &mut vec![])
            .is_err()
    );
    act(&mut empty, 0, drop);

    act(&mut state, 0, Action::AvatarDrawSite);
    assert!(!choices(&state, 0).contains(&drop));
    let draw = Action::DrawChoice {
        deck: DeckChoice::Atlas,
    };
    for player in [0, 1] {
        act(&mut state, player, Action::EndTurn);
        act(&mut state, 1 - player, draw);
    }
    act(&mut state, 0, drop);
}
