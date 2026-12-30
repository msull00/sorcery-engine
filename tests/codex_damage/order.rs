//! Codex, Nearby, Adjacent and Oversized Units. Interactions depend on
//! occupied locations, independent of which corner stores the unit ID.
use super::*;
use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities};

const ORDER: &str = "Order of the White Wing";
const GIANT: &str = "Mountain Giant";

fn in_range(sq: u8, diagonal: bool) -> bool {
    [6u8, 7, 11, 12].into_iter().any(|part| {
        let dx = (sq % 5).abs_diff(part % 5);
        let dy = (sq / 5).abs_diff(part / 5);
        if diagonal {
            dx.max(dy) <= 1
        } else {
            dx + dy <= 1
        }
    })
}

// Order's replacement happens instead of entry, before any Genesis.
#[test]
fn the_order_sees_all_portions_of_an_incoming_minion() {
    for player in 0..2 {
        for sq in 0..20 {
            for (name, dest, blocked) in [
                (GIANT, 6, in_range(sq, true)),
                ("Jormungand", 0, true),
                ("Yog-Sothoth", 0, true),
            ] {
                let mut s = realm(player);
                minion(&mut s, ORDER, player, sq);
                let owner = 1 - player;
                let id = summon_token_at(&mut s, name, owner, dest, Region::Surface);
                assert_eq!(id.is_none(), blocked, "{name} with Order at {sq}");
                assert_eq!(
                    s.players[owner as usize].banished.contains(&card(name)),
                    blocked
                );
            }
        }
    }
}

#[test]
fn a_granted_replacement_uses_the_bearers_area_and_region() {
    for sq in 0..20 {
        for underground in [false, true] {
            let mut s = realm(0);
            let id = minion(&mut s, GIANT, 0, 6);
            grant_abilities(&mut s, id, card(ORDER), GrantDuration::ThisTurn);
            let region = if underground {
                Region::Underground
            } else {
                Region::Surface
            };
            let entrant = summon_token_at(&mut s, "Root Spider", 1, sq, region);
            assert_eq!(
                entrant.is_none(),
                !underground && in_range(sq, true),
                "square {sq} in {region:?}"
            );
        }
    }
}

#[test]
fn an_oversized_hand_cast_is_exempt_from_the_order() {
    for sq in [6, 13] {
        let mut s = realm(0);
        minion(&mut s, ORDER, 1, sq);
        s.gain_mana(0, 9);
        s.players[0].hand.push(card(GIANT));
        act(
            &mut s,
            0,
            Action::CastMinion {
                hand_idx: 0,
                sq: 6,
                region: Region::Surface,
            },
        );
        assert!(s.units.iter().any(|u| u.card == card(GIANT)));
        assert!(s.players[0].banished.is_empty());
    }
}

// Direct summons from a revealed hand are not casts. A replaced summon
// must consume exactly one physical card without triggering its Genesis.
#[test]
fn a_revealed_summon_replaced_by_banish_has_one_destination() {
    let mut s = realm(0);
    minion(&mut s, ORDER, 0, 18);
    for sq in 0..3 {
        s.sites[sq] = Some(Site::played(card("Red Desert"), 0, sq as u8));
    }
    let revealed = card("The Inquisition");
    s.gain_mana(0, 8);
    s.players[1].hand.push(revealed);
    s.players[0].hand.extend([revealed, card("Field Laborers")]);
    act(
        &mut s,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    act(&mut s, 0, Action::FinishSelection);
    act(
        &mut s,
        1,
        Action::SummonRevealed {
            card: revealed,
            sq: 19,
            region: Region::Surface,
        },
    );
    assert_eq!(s.players[1].banished.as_slice(), [revealed]);
    assert!(s.players[1].hand.is_empty());
    assert!(!s.players[1].cemetery.contains(&revealed));
    assert!(!s.units.iter().any(|u| u.card == revealed && u.owner == 1));
    assert!(!s.has_pending_response());
}

#[test]
fn adjacent_support_reaches_each_portion_but_stays_in_region() {
    for sq in 0..20 {
        for name in ["Profane Revenant", "Revered Revenant"] {
            let mut s = realm(0);
            let ally = minion(&mut s, GIANT, 0, 6);
            let id = minion(&mut s, name, 0, sq);
            if name == "Revered Revenant" {
                get_mut(&mut s, ally).ward = true;
            } else {
                s.persecutor_brand = Some(ally);
            }
            let expected = if in_range(sq, false) { 3 } else { 0 };
            assert_eq!(s.unit_attack(get(&s, id)), expected, "{name} at {sq}");
            get_mut(&mut s, id).region = Region::Underground;
            assert_eq!(s.unit_attack(get(&s, id)), 0, "{name} beneath {sq}");
        }
    }
}

#[test]
fn a_granted_power_condition_uses_the_receivers_footprint() {
    for sq in 0..20 {
        let mut s = realm(0);
        let id = minion(&mut s, GIANT, 0, 6);
        grant_abilities(
            &mut s,
            id,
            card("Profane Revenant"),
            GrantDuration::ThisTurn,
        );
        minion(&mut s, "Skeleton", 0, sq);
        let expected = if in_range(sq, false) { 8 } else { 0 };
        assert_eq!(s.unit_attack(get(&s, id)), expected, "ally at {sq}");
    }
}

// The interrupted spell is still on the Storyline when its cast trigger
// resolves. Only an Order still in the realm can replace the later summon.
#[test]
fn the_order_must_still_be_present_after_cast_triggers() {
    use sorcery_engine::effects::conjure_artifact_for;
    use sorcery_engine::engine::{CastSource, CastTarget};
    for lethal in [true, false] {
        let mut s = realm(0);
        let caster_id = s.players[0].avatar_unit_id;
        let id = minion(&mut s, ORDER, 1, 1);
        get_mut(&mut s, id).ward = false;
        get_mut(&mut s, id).damage = if lethal { 2 } else { 0 };
        let c = card("Field Laborers");
        s.players[1].cemetery.push(c);
        s.gain_mana(0, 9);
        conjure_artifact_for(
            &mut s,
            "Book of the Dead",
            0,
            0,
            Region::Surface,
            Some(caster_id),
        );
        let artifact_id = s.artifacts.last().unwrap().id;
        conjure_artifact_for(
            &mut s,
            "Ring of Morrigan",
            0,
            0,
            Region::Surface,
            Some(caster_id),
        );
        act(
            &mut s,
            0,
            Action::CastSpell {
                caster_id,
                source: CastSource::Document {
                    artifact_id,
                    owner: 1,
                    index: 0,
                },
                target: CastTarget::minion(surface(6)),
            },
        );
        assert!(!s.units.iter().any(|u| u.card == c));
        act(
            &mut s,
            0,
            Action::ChooseTarget {
                target_id: Some(id),
            },
        );
        assert_eq!(s.unit_index(id).is_none(), lethal);
        assert_eq!(s.units.iter().any(|u| u.card == c), lethal);
        assert_eq!(s.players[1].banished.contains(&c), !lethal);
    }
}

// The final size comes from the chosen copy. A direct summon and a
// cemetery cast both reach the Order at 13. A hand cast remains exempt.
#[test]
fn copying_a_giant_extends_the_area_checked_for_replacement() {
    use sorcery_engine::effects::conjure_artifact_for;
    use sorcery_engine::engine::{CastSource, CastTarget};
    for source in ["hand", "book", "raise"] {
        let mut s = realm(0);
        for (sq, name) in [(0, "Pond"), (1, "Pond"), (2, "Spire"), (3, "Spire")] {
            s.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
        }
        let giant = minion(&mut s, GIANT, 1, 6);
        minion(&mut s, ORDER, 1, 13);
        let copy = card("Selfsame Simulacrum");
        s.gain_mana(0, 9);
        let caster_id = s.players[0].avatar_unit_id;
        match source {
            "hand" => {
                s.players[0].hand.push(copy);
                act(
                    &mut s,
                    0,
                    Action::CastMinion {
                        hand_idx: 0,
                        sq: 6,
                        region: Region::Surface,
                    },
                );
            }
            "book" => {
                s.players[1].cemetery.push(copy);
                conjure_artifact_for(
                    &mut s,
                    "Book of the Dead",
                    0,
                    0,
                    Region::Surface,
                    Some(caster_id),
                );
                let artifact_id = s.artifacts.last().unwrap().id;
                act(
                    &mut s,
                    0,
                    Action::CastSpell {
                        caster_id,
                        source: CastSource::Document {
                            artifact_id,
                            owner: 1,
                            index: 0,
                        },
                        target: CastTarget::minion(surface(6)),
                    },
                );
            }
            _ => {
                s.players[1].cemetery.push(copy);
                cast_unbound(&mut s, "Raise Dead");
                act(&mut s, 0, Action::RaiseMinion { dest: surface(6) });
            }
        }
        act(
            &mut s,
            0,
            Action::ChooseEntity {
                entity_id: Some(giant),
            },
        );
        assert_eq!(
            s.units
                .iter()
                .any(|u| u.card == card(GIANT) && u.physical_card() == copy),
            source == "hand",
            "{source}"
        );
        assert_eq!(
            s.players[1].banished.contains(&copy),
            source != "hand",
            "{source}"
        );
        assert!(!s.players[1].cemetery.contains(&copy));
    }
}

fn free_minion(s: &GameState, spell: CardId, at: Loc) -> Action {
    let target = sorcery_engine::engine::CastTarget::minion(at);
    choices(s, 0).into_iter().find(|a| {
        matches!(a, Action::CastFree { card, target: placement, .. } if *card == spell && *placement == target)
    }).expect("free minion cast")
}

#[test]
fn a_free_cast_from_hand_is_still_a_hand_cast() {
    let mut s = realm(0);
    minion(&mut s, ORDER, 1, 7);
    s.sites[6] = Some(Site::played(card("The Base of Babel"), 0, 6));
    let spell = card("Field Laborers");
    s.players[0].spellbook.push(spell);
    s.players[0].hand.push(card("The Apex of Babel"));
    act(&mut s, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    assert!(s.players[0].hand.contains(&spell));
    let choice = free_minion(&s, spell, surface(6));
    act(&mut s, 0, choice);
    assert!(s.units.iter().any(|u| u.card == spell));
    assert!(!s.players[0].banished.contains(&spell));
}

#[test]
fn a_free_cast_from_the_revealed_spellbook_is_still_blocked() {
    let mut s = realm(0);
    minion(&mut s, ORDER, 1, 7);
    for sq in 0..3 {
        s.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    let spell = card("Field Laborers");
    s.players[0].spellbook.push(spell);
    let unit_id = s.players[0].avatar_unit_id;
    cast_unbound(&mut s, "Dhol Chants");
    act(&mut s, 0, Action::TapForReveal { unit_id });
    act(&mut s, 0, Action::FinishSelection);
    let choice = free_minion(&s, spell, surface(6));
    act(&mut s, 0, choice);
    assert!(!s.units.iter().any(|u| u.card == spell));
    assert_eq!(s.players[0].banished.as_slice(), [spell]);
}

fn summon_mimic(seat: u8, avatar: bool, blocked: bool) -> (GameState, u16) {
    use sorcery_engine::effects::conjure_artifact_for;
    let mut s = realm(seat);
    let player = usize::from(seat);
    let here = s.avatar_of(seat).unwrap().sq;
    conjure_artifact_for(
        &mut s,
        "Toolbox",
        1 - seat,
        19 - here,
        Region::Surface,
        None,
    );
    let artifact = s.artifacts[0].id;
    s.artifacts[0].tapped = true;
    s.turn += 1;
    let source_id = if avatar {
        for i in 0..3 {
            let sq = seat * 10 + i;
            s.sites[usize::from(sq)] = Some(Site::played(card("Spire"), seat, sq));
        }
        s.gain_mana(seat, 6);
        s.players[player].hand.push(card("Mephistopheles"));
        act(
            &mut s,
            seat,
            Action::CastMinion {
                hand_idx: 0,
                sq: here,
                region: Region::Surface,
            },
        );
        s.players[player].avatar_unit_id
    } else {
        minion(&mut s, "Mephistopheles", seat, here)
    };
    let dest = surface(if seat == 0 { 1 } else { 18 });
    s.sites[usize::from(dest.sq)] = Some(Site::played(card("Valley"), 1 - seat, dest.sq));
    if blocked {
        minion(&mut s, ORDER, 1 - seat, dest.sq);
    }
    let mana = s.available_mana(seat);
    s.players[player]
        .hand
        .extend([card("Mimic"), card("Bull Demons of Adum")]);
    act(
        &mut s,
        seat,
        Action::SummonEvil {
            source_id,
            hand_idx: 0,
            dest,
        },
    );
    assert_eq!(s.available_mana(seat), mana);
    assert_eq!(
        s.players[player].hand.as_slice(),
        [card("Bull Demons of Adum")]
    );
    (s, artifact)
}

// Codex, Transform. A direct summon still offers Mimic's transformation.
// The artifact keeps its entry turn and tapped state as control changes.
#[test]
fn mephistopheles_can_transform_an_opposing_artifact_or_summon_mimic_normally() {
    for seat in 0..2 {
        for avatar in [false, true] {
            let (s, artifact) = summon_mimic(seat, avatar, false);
            assert!(!s.units.iter().any(|u| u.card == card("Mimic")));
            for transform in [true, false] {
                let mut b = s.clone();
                act(
                    &mut b,
                    seat,
                    Action::ChooseArtifact {
                        artifact_id: transform.then_some(artifact),
                    },
                );
                let mimic = b.units.iter().find(|u| u.card == card("Mimic")).unwrap();
                assert_eq!((mimic.owner, mimic.controller), (seat, seat));
                assert_eq!(b.available_mana(seat), s.available_mana(seat));
                if transform {
                    assert_eq!((mimic.id, mimic.sq), (artifact, s.artifacts[0].sq));
                    assert!(mimic.tapped && mimic.entered_turn < b.turn);
                    assert!(b.artifacts.is_empty());
                    assert_eq!(
                        b.players[usize::from(1 - seat)].banished.as_slice(),
                        [card("Toolbox")]
                    );
                } else {
                    assert_eq!(mimic.sq, if seat == 0 { 1 } else { 18 });
                    assert_eq!(mimic.entered_turn, b.turn);
                    assert!(!mimic.tapped);
                    assert_eq!(b.artifacts[0].id, artifact);
                }
                assert!(!b.has_pending_response());
                assert!(
                    !choices(&b, seat)
                        .iter()
                        .any(|a| matches!(a, Action::SummonEvil { .. }))
                );
            }
        }
    }
}

// The Order replaces the direct summon before an artifact can be chosen,
// even when the minion came from the hand.
#[test]
fn the_order_stops_mephistopheles_before_mimics_transformation_choice() {
    for seat in 0..2 {
        let (s, artifact) = summon_mimic(seat, false, true);
        assert!(!s.has_pending_response());
        assert!(!s.units.iter().any(|u| u.card == card("Mimic")));
        assert_eq!(
            s.players[usize::from(seat)].banished.as_slice(),
            [card("Mimic")]
        );
        assert_eq!(s.artifacts[0].id, artifact);
        assert!(
            !choices(&s, seat)
                .iter()
                .any(|a| matches!(a, Action::SummonEvil { .. }))
        );
    }
}
