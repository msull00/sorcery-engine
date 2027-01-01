use sorcery_engine::session::Player;
use super::*;
use sorcery_engine::abilities_layer::{has_source, minion_types};
use sorcery_engine::cards::Keywords;
use sorcery_engine::effects::move_unit_to;
use sorcery_engine::engine::{CastSource, CastTarget, CemeteryCard};

// Codex, Ongoing Effect. Quagmire marks a fixed area until the caster's
// next turn. The set of units in that area can change at any time.
#[test]
fn quagmire_follows_the_area_and_expires_on_its_controllers_next_turn() {
    let mut state = realm();
    let id = put(&mut state, "Bosk Troll", 1, surface(13));
    state.sites[6] = None;
    state.players[0].hand.push(card("Quagmire"));
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    let immobile = |s: &GameState| s.unit_keywords(unit(s, id)).has(Keywords::IMMOBILE);
    assert!(!immobile(&state));
    for sq in 0u8..20 {
        move_unit_to(&mut state, id, sq, Surface);
        settle(&mut state);
        let near = (sq % 5).abs_diff(1) <= 1 && (sq / 5).abs_diff(1) <= 1;
        assert_eq!(immobile(&state), near, "square {sq}");
    }
    move_unit_to(&mut state, id, 12, Surface);
    pass_turn(&mut state);
    assert!(immobile(&state));
    pass_turn(&mut state);
    assert!(!immobile(&state));
}

#[test]
fn a_wounded_troll_enters_the_witch_and_bannerman_areas_at_once() {
    for seat in [0, 1] {
        for reverse in [false, true] {
            let mut state = realm();
            state.active_player = seat;
            let troll = put(&mut state, "Bosk Troll", seat, surface(5));
            let mut sources = [
                ("Wicked Witch", 1 - seat, 7),
                ("House Arn Bannerman", seat, 12),
            ];
            if reverse {
                sources.reverse();
            }
            for (name, owner, sq) in sources {
                put(&mut state, name, owner, surface(sq));
            }
            unit_mut(&mut state, troll).damage = 1;
            assert_eq!(state.unit_defence(unit(&state, troll)), 3);
            act(
                &mut state,
                seat,
                Action::MoveUnit {
                    unit_id: troll,
                    dest: surface(6),
                },
            );
            assert_eq!(state.unit_defence(unit(&state, troll)), 2);
            assert_eq!(unit(&state, troll).damage, 1);
        }
    }
}

#[test]
fn gabriels_recipient_alone_can_cast_its_private_card() {
    let (mut state, chosen, other) = gabriel_draw("Toolbox");
    let private = |caster_id| Action::CastSpell {
        source: CastSource::Private(0),
        caster_id,
        target: CastTarget::Artifact(surface(7)),
    };
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.private_spell_at(chosen, 0, 0), Some(card("Toolbox")));
    assert_eq!(state.private_spell_at(chosen, 0, 1), None);
    for caster in [state.players[0].avatar_unit_id, other] {
        assert!(!state.actions(Player::P0).contains(&private(caster)));
        assert!(state.clone().apply(Player::P0, private(caster)).is_err());
    }
    act(&mut state, 0, private(chosen));
    assert_eq!(state.private_spell_at(chosen, 0, 0), None);
    assert!(state.artifacts.iter().any(|item| item.card == card("Toolbox") && item.sq == 7));
    assert!(!state.unit_keywords(unit(&state, chosen)).has(Keywords::SPELLCASTER));
}

fn gabriel_draw(name: &str) -> (GameState, u16, u16) {
    let mut state = realm();
    let chosen = put(&mut state, "Foot Soldier", 0, surface(7));
    let other = put(&mut state, "Foot Soldier", 0, surface(8));
    state.players[0].spellbook.push(card(name));
    state.players[0].hand.push(card("Archangel Gabriel"));
    act(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Surface,
        },
    );
    let unit_id = state.units.last().unwrap().id;
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id });
    act(
        &mut state,
        0,
        Action::ChooseEntity {
            entity_id: Some(chosen),
        },
    );
    (state, chosen, other)
}

// Codex, Only It Can Cast. The permission belongs to a particular card,
// including when its caster holds an identical spell in an ordinary hand.
#[test]
fn private_casts_preserve_the_same_named_hand_card_and_normal_restrictions() {
    for name in ["Bosk Troll", "Zap!"] {
        let (mut state, caster_id, other) = gabriel_draw(name);
        state.players[0].hand.push(card(name));
        let target = if name == "Zap!" {
            CastTarget::Magic { target_sq: Some(unit(&state, other).sq), target_unit: Some(other) }
        } else {
            CastTarget::minion(surface(7))
        };
        let private = Action::CastSpell { source: CastSource::Private(0), caster_id, target };
        let hand = if name == "Zap!" {
            Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(unit(&state, other).sq), target_unit: Some(other) }
        } else {
            Action::CastMinionWithCaster { hand_idx: 0, caster_id, sq: 7, region: Surface }
        };
        for disabled in [false, true] {
            let mut sample = state.clone();
            unit_mut(&mut sample, caster_id).disabled = disabled;
            let offers = sample.actions(Player::P0);
            assert_eq!(offers.contains(&private), !disabled, "{name}");
            assert!(!offers.contains(&hand));
            assert!(sample.clone().apply(Player::P0, hand).is_err());
            assert_eq!(sample.apply(Player::P0, private).is_ok(), !disabled);
            assert_eq!(sample.private_spell_at(caster_id, 0, 0), disabled.then(|| card(name)));
            assert_eq!(sample.players[0].hand, [card(name)]);
            assert!(!sample.unit_keywords(unit(&sample, caster_id)).has(Keywords::SPELLCASTER));
            assert!(!sample.actions(Player::P0).contains(&hand));
            assert!(sample.apply(Player::P0, hand).is_err());
        }
    }
}

// Codex, Ordering Ongoing Effects. Power setting, additions and multiplication
// have a fixed order even when the spells resolve in a different order.
#[test]
fn every_resolution_order_sets_then_adds_then_multiplies_power() {
    for shrink in 0..3 {
        for warp in 0..3 {
            if shrink == warp {
                continue;
            }
            let mut state = realm();
            let troll = put(&mut state, "Bosk Troll", 0, surface(7));
            artifact(&mut state, "Sword and Shield", 0, surface(7), Some(troll));
            let (mut base, mut added, mut factor) = (3, 2, 1);
            for index in 0..3 {
                if index == shrink {
                    cast_on(&mut state, "Shrink", troll);
                    base = 0;
                } else {
                    let spell = if index == warp {
                        factor = 2;
                        "Warp Spasm"
                    } else {
                        added += 2;
                        "Overpower"
                    };
                    cast_spell(&mut state, spell);
                    act(&mut state, 0, Action::ChooseUnit { unit_id: troll });
                }
                let expected = (base + added) * factor;
                assert_eq!(state.unit_attack(unit(&state, troll)), expected);
                assert_eq!(state.unit_defence(unit(&state, troll)), expected);
            }
        }
    }
}

#[test]
fn phyxis_silences_a_type_changing_factory_before_it_can_animate() {
    for (controller, fields) in [(0, 7), (1, 17)] {
        for fields_first in [false, true] {
            let mut state = realm();
            let id = artifact(&mut state, "Sword and Shield", 0, surface(13), None);
            site(&mut state, fields, controller, "Fields of Phyxis");
            site(&mut state, 12, 0, "Infusion Factory");
            state.sites[usize::from(fields)]
                .as_mut()
                .unwrap()
                .entered_at = if fields_first { 1 } else { 2 };
            state.sites[12].as_mut().unwrap().entered_at = if fields_first { 2 } else { 1 };
            settle(&mut state);
            assert!(state.site_is_silenced(12));
            assert!(state.unit_index(id).is_none());
            assert!(state.artifacts.iter().any(|artifact| artifact.id == id));
            site(&mut state, fields, controller, "Valley");
            settle(&mut state);
            assert!(state.unit_index(id).is_some());
        }
    }
}

#[test]
fn two_kings_resolve_oldest_first_in_either_seat_and_storage_order() {
    for first in [0, 1] {
        for reverse in [false, true] {
            let mut state = realm();
            let older = put(&mut state, "King of the Realm", first, surface(0));
            let newer = put(&mut state, "King of the Realm", 1 - first, surface(19));
            let subject = put(&mut state, "Foot Soldier", 1 - first, surface(8));
            if reverse {
                state.units.as_mut_slice().reverse();
            }
            settle(&mut state);
            for id in [older, newer, subject] {
                assert_eq!(unit(&state, id).controller, first);
            }
            state.remove_unit(state.unit_index(older).unwrap());
            settle(&mut state);
            assert_eq!(unit(&state, newer).controller, 1 - first);
            assert_eq!(unit(&state, subject).controller, 1 - first);
        }
    }
}

#[test]
fn a_second_mesmerism_reclaims_the_target_for_its_owner() {
    for first in [0usize, 1] {
        let mut state = realm();
        for sq in 0..20 {
            site(&mut state, sq, u8::from(sq >= 10), "Pond");
        }
        for p in 0..2 {
            let avatar = state.players[p].avatar_unit_id;
            unit_mut(&mut state, avatar).sq = 6 + p as u8;
        }
        let owner = 1 - first as u8;
        let id = put(&mut state, "Bosk Troll", owner, surface(7));
        for p in [first, 1 - first] {
            state.active_player = p as u8;
            state.players[p].hand = vec![card("Mesmerism")];
            let action = state
                .actions(Player::try_from(p as u8).unwrap())
                .into_iter()
                .find(|action| {
                    matches!(
                        action, Action::CastMagic { target_unit: Some(target), .. } if *target == id
                    )
                })
                .unwrap();
            act(&mut state, p as u8, action);
            settle(&mut state);
            assert_eq!(unit(&state, id).controller, p as u8);
            assert_eq!(unit(&state, id).owner, owner);
        }
    }
}

// Codex, Pallid Bust vs. Acid Rain. Include a non-Mortal control so the
// Sisters' additional type is observable separately from their ability.
#[test]
fn acid_rain_suppresses_both_types_and_abilities_from_the_pallid_bust() {
    for name in ["Foot Soldier", "Bosk Troll"] {
        let mut state = realm();
        let id = put(&mut state, name, 0, surface(6));
        let printed_types = minion_types(&state, unit(&state, id));
        let sisters = card("Sisters of Silence");
        state.players[0].cemetery.push(sisters);
        state.players[0].hand.push(card("The Pallid Bust"));
        act(
            &mut state,
            0,
            Action::CastCarriedArtifact {
                hand_idx: 0,
                unit_id: id,
            },
        );
        act(
            &mut state,
            0,
            Action::ChooseCemeteryCard {
                card: Some(CemeteryCard { owner: 0, index: 0 }),
            },
        );
        assert!(state.players[0].banished.contains(&sisters));
        assert!(has_source(&state, unit(&state, id), sisters));
        if name == "Bosk Troll" {
            assert_ne!(minion_types(&state, unit(&state, id)), printed_types);
        }
        cast_aura(&mut state, "Acid Rain", 6);
        assert!(state.acid_rain_at(6));
        assert!(!has_source(&state, unit(&state, id), sisters));
        assert_eq!(minion_types(&state, unit(&state, id)), printed_types);
    }
}

// Outerbound persists while disabled. A connected realm has four neighbours
// at every square, so the usual fourteen edge squares cease to qualify.
#[test]
fn outerbound_tracks_every_square_as_the_edges_connect_and_disconnect() {
    for sq in 0u8..20 {
        let mut state = realm();
        let id = put(&mut state, "A Yeti So Shy", 0, surface(sq));
        let outer = matches!(sq % 5, 0 | 4) || matches!(sq / 5, 0 | 3);
        settle(&mut state);
        assert_eq!(
            unit(&state, id).is_disabled(),
            !outer,
            "starting square {sq}"
        );
        artifact(&mut state, "Magellan Globe", 1, surface(12), None);
        settle(&mut state);
        assert!(unit(&state, id).is_disabled(), "connected square {sq}");
        assert!(!unit(&state, id).stealth);
        state.artifacts.clear();
        settle(&mut state);
        assert_eq!(unit(&state, id).is_disabled(), !outer);
    }
}

#[test]
fn the_last_of_flood_and_drought_controls_the_shared_sites() {
    for first in ["Drought", "Flood"] {
        let mut state = realm();
        let last = if first == "Flood" { "Drought" } else { "Flood" };
        cast_aura(&mut state, first, 6);
        cast_aura(&mut state, last, 7);
        for sq in [6, 7, 8, 11, 12, 13] {
            let winner = if sq % 5 == 1 { first } else { last };
            assert_eq!(
                state.terrain_masks().water & (1 << sq) != 0,
                winner == "Flood",
                "first {first}, square {sq}"
            );
        }
    }
}

#[test]
fn an_omphalos_must_cast_a_private_minion_here_and_still_control_the_site() {
    let mut state = realm();
    site(&mut state, 7, 0, "Pond");
    let omphalos = artifact(&mut state, "Algor Omphalos", 0, surface(7), None);
    state.players[0].spellbook.push(card("Coral-Reef Kelpie"));
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert_eq!(
        state.private_spell_at(omphalos, 0, 0),
        Some(card("Coral-Reef Kelpie"))
    );
    let spell = |sq| Action::CastSpell {
        source: CastSource::Private(0),
        caster_id: omphalos,
        target: CastTarget::minion(surface(sq)),
    };
    for owner in [0, 1] {
        site(&mut state, 7, owner, "Pond");
        for sq in [6, 7, 8] {
            let legal = owner == 0 && sq == 7;
            assert_eq!(state.actions(Player::P0).contains(&spell(sq)), legal);
            assert_eq!(state.clone().apply(Player::P0, spell(sq)).is_ok(), legal);
        }
    }
}

#[test]
fn taking_morgana_moves_private_permissions_but_still_requires_threshold() {
    let mut state = realm();
    for sq in 15..20 {
        site(&mut state, sq, 1, "Pond");
    }
    let zap = card("Zap!");
    state.players[0]
        .spellbook
        .extend([card("Toolbox"), card("Toolbox"), zap]);
    state.players[0].hand.push(card("Morgana le Fay"));
    act(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 12,
            region: Surface,
        },
    );
    let morgana = state
        .units
        .iter()
        .find(|u| u.card == card("Morgana le Fay"))
        .unwrap()
        .id;
    act(&mut state, 0, Action::OrderGenesis { unit_id: morgana });
    let find_zap = |s: &GameState, p| {
        s.actions(p).into_iter().find(|a| matches!(
        a, Action::CastSpell { source: CastSource::Private(0), caster_id, .. } if *caster_id == morgana
    ))
    };
    assert!(find_zap(&state, Player::P0).is_some());
    unit_mut(&mut state, morgana).stealth = false;
    state.active_player = 1;
    state.players[1].hand.push(card("Mesmerism"));
    let mesmerize = state
        .actions(Player::P1)
        .into_iter()
        .find(|a| {
            matches!(
                a, Action::CastMagic { target_unit: Some(id), .. } if *id == morgana
            )
        })
        .unwrap();
    act(&mut state, 1, mesmerize);
    assert_eq!(state.private_spell_at(morgana, 0, 0), None);
    assert_eq!(state.private_spell_at(morgana, 0, 1), Some(zap));
    assert_eq!(find_zap(&state, Player::P1), None);
    site(&mut state, 14, 1, "Spire");
    let cast = find_zap(&state, Player::P1).expect("the new controller meets the threshold");
    act(&mut state, 1, cast);
    assert!(state.players[0].cemetery.contains(&zap));
}

// The layers chapter's Pallid Bust example grants the banished card's
// passive abilities to its bearer. Check their actual effect on a second
// unit or a site as well as the presence of the borrowed source.
#[test]
fn a_bust_grant_applies_the_same_passive_effect_as_the_printed_source() {
    let mut mismatches = Vec::new();
    for source in [
        "Sisters of Silence",
        "Stone-gaze Gorgons",
        "King of the Realm",
        "Pied Piper of Hameln",
        "Wicked Witch",
        "House Arn Bannerman",
        "Tide Naiads",
    ] {
        let effect = |borrowed| {
            let mut state = realm();
            let owner = u8::from(source != "House Arn Bannerman");
            let subject = if matches!(source, "King of the Realm" | "Pied Piper of Hameln") {
                "Foot Soldier"
            } else {
                "Bosk Troll"
            };
            let target = put(&mut state, subject, owner, surface(7));
            let id = put(
                &mut state,
                if borrowed { "Bosk Troll" } else { source },
                0,
                surface(6),
            );
            if borrowed {
                state.players[0].cemetery.push(card(source));
                state.players[0].hand.push(card("The Pallid Bust"));
                act(
                    &mut state,
                    0,
                    Action::CastCarriedArtifact {
                        hand_idx: 0,
                        unit_id: id,
                    },
                );
                act(
                    &mut state,
                    0,
                    Action::ChooseCemeteryCard {
                        card: Some(CemeteryCard { owner: 0, index: 0 }),
                    },
                );
            }
            settle(&mut state);
            assert!(has_source(&state, unit(&state, id), card(source)));
            let target = unit(&state, target);
            match source {
                "Sisters of Silence" => target.silenced,
                "Stone-gaze Gorgons" => target.is_disabled(),
                "King of the Realm" | "Pied Piper of Hameln" => target.controller == 0,
                "Wicked Witch" => state.unit_attack(target) == 1,
                "House Arn Bannerman" => state.unit_attack(target) == 4,
                "Tide Naiads" => state.terrain_masks().water & (1 << 6) != 0,
                _ => unreachable!(),
            }
        };
        assert!(
            effect(false),
            "the printed {source} must have an observable effect"
        );
        if !effect(true) {
            mismatches.push(source);
        }
    }
    assert!(
        mismatches.is_empty(),
        "missing borrowed effects: {mismatches:?}"
    );
}

// Tide Naiads can't cross underground without Burrowing. Having arrived,
// they flood the site even after they descend from its surface.
#[test]
fn a_source_at_depth_keeps_its_site_flooded() {
    use sorcery_engine::grid::Region;
    let mut state = realm();
    let id = put(&mut state, "Tide Naiads", 0, surface(6));
    let at = Loc {
        sq: 6,
        region: Region::Underwater,
    };
    act(
        &mut state,
        0,
        Action::MoveUnit {
            unit_id: id,
            dest: at,
        },
    );
    assert_ne!(state.terrain_masks().water & (1 << 6), 0);
    assert_eq!(unit(&state, id).region, at.region);
    assert!(state.units.iter().any(|u| u.id == id && u.is_alive()));
}

// King Arthur's FAQ distinguishes control of the item from access to
// bearer abilities. The artifact continues to track the same bearer.
#[test]
fn owner_control_ends_with_the_printed_or_granted_ability() {
    use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities};
    for borrowed in [false, true] {
        let mut state = realm();
        let bearer = state.players[0].avatar_unit_id;
        let ring = artifact(&mut state, "Ring of Morrigan", 1, surface(2), Some(bearer));
        let item = ring.try_into().unwrap();
        assert_eq!(state.realm.controller(item), Some(0));
        let source = if borrowed {
            "Bosk Troll"
        } else {
            "King Arthur"
        };
        let id = put(&mut state, source, 1, surface(12));
        if borrowed {
            grant_abilities(&mut state, id, card("King Arthur"), GrantDuration::ThisTurn);
        }
        for disabled in [false, true, false] {
            unit_mut(&mut state, id).disabled = disabled;
            settle(&mut state);
            assert_eq!(state.realm.controller(item), Some(u8::from(!disabled)));
            assert_eq!(state.realm.entity(item).unwrap().carrier(), Some(bearer));
        }
    }
}
