//! Codex: ordering-ongoing-effects-the-layer-system, cant-be-modified,
//! apply-all-ongoing-effects-before-checking-for-minions-dying, silenced.
use sorcery_engine::session::Player;
use sorcery_engine::engine::Placement;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{NoopRegistry, deal_damage_to_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_without_hooks, check_state_based,
    create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};

/// Golden Dawn: deal each card to the first site offered.
fn deal<R: sorcery_engine::effects::ScriptRegistry>(state: &mut GameState, registry: &R) -> Vec<sorcery_engine::effects::TraceHit> {
    let mut trace = vec![];
    while let Some(site) = sorcery_engine::actions::expand_actions_with(state, 0, registry)
        .into_iter().find(|action| matches!(action, Action::ChooseSquare { .. }))
    {
        sorcery_engine::engine::apply_action_with::<true, _>(state, 0, site, registry, &mut trace).unwrap();
    }
    trace
}

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    realm_with_avatar("Avatar of Earth")
}

fn realm_with_avatar(avatar: &str) -> GameState {
    let deck = || DeckSpec {
        collection: vec![],
        avatar: card(avatar),
        spellbook: vec![],
        atlas: vec![],
    };
    let mut s = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    s.phase = Phase::Main;
    s.turn = 3;
    for (sq, site) in s.sites.iter_mut().enumerate() {
        *site = Some(Site::played(
            card(if sq == 0 { "Pond" } else { "Valley" }),
            0,
            sq as u8,
        ));
    }
    s
}

fn minion(s: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    summon_token_at(s, name, owner, sq, Region::Surface).unwrap()
}
fn unit(s: &GameState, id: u16) -> &Unit {
    &s.units[s.unit_index(id).unwrap()]
}
fn equip(s: &mut GameState, id: u16, name: &str) {
    let bearer = *unit(s, id);
    let artifact = s.alloc_id();
    s.artifacts.push(Artifact {
        id: artifact,
        card: card(name),
        owner: bearer.owner,
        controller: bearer.controller,
        sq: bearer.sq,
        region: bearer.region,
        carried_by: Some(id),
        tapped: false,
        facing: 0,
    });
    check_state_based(s);
}

#[test]
fn power_reduction_enables_control_and_the_bot_view_matches_live_stats() {
    use sorcery_engine::ecs::query::BoardEvaluation;
    for reverse in [false, true] {
        let mut s = realm();
        let bears = minion(&mut s, "Polar Bears", 1, 7);
        let mut sources = [("Wicked Witch", 6), ("Pied Piper of Hameln", 4)];
        if reverse { sources.reverse(); }
        for (name, sq) in sources { minion(&mut s, name, 0, sq); }
        for _ in 0..2 {
            check_state_based(&mut s);
            let target = unit(&s, bears);
            assert_eq!((target.owner, target.controller, s.unit_power(target)), (1, 0, 1));
            let view = BoardEvaluation::new(&s);
            for u in &s.units {
                assert_eq!(view.effective_stats(u), s.effective_stats(u));
            }
        }
        let idx = s.units.iter().position(|u| u.card == card("Wicked Witch")).unwrap();
        s.remove_unit(idx);
        check_state_based(&mut s);
        let target = unit(&s, bears);
        assert_eq!((target.controller, s.unit_power(target)), (1, 3));
    }
}

#[test]
fn nearby_grants_stack_only_on_matching_recipients() {
    let mut s = realm();
    let banner = minion(&mut s, "House Arn Bannerman", 0, 6);
    let witch = minion(&mut s, "Wicked Witch", 1, 8);
    let ally = minion(&mut s, "Polar Bears", 0, 7);
    let enemy = minion(&mut s, "Polar Bears", 1, 7);
    let distant = minion(&mut s, "Polar Bears", 0, 19);
    check_state_based(&mut s);
    let attack = |id| s.unit_attack(unit(&s, id));
    assert_eq!(attack(banner), 2);
    assert_eq!(attack(witch), 2);
    assert_eq!(attack(ally), attack(distant) - 1);
    assert_eq!(attack(enemy), attack(distant) - 2);
}

#[test]
fn piper_checks_power_once_after_equipment_and_bannerman() {
    let mut s = realm();
    let skeleton = minion(&mut s, "Skeleton", 1, 7);
    let soldier = minion(&mut s, "Foot Soldier", 1, 7);
    equip(&mut s, soldier, "Sword and Shield");
    minion(&mut s, "House Arn Bannerman", 0, 6);
    let piper = minion(&mut s, "Pied Piper of Hameln", 0, 4);
    for _ in 0..3 {
        check_state_based(&mut s);
        assert_eq!(
            (
                unit(&s, skeleton).controller,
                unit(&s, skeleton).owner,
                s.unit_attack(unit(&s, skeleton))
            ),
            (0, 1, 1)
        );
        assert_eq!(
            (
                unit(&s, soldier).controller,
                s.unit_attack(unit(&s, soldier))
            ),
            (1, 3)
        );
    }
    let mut branch = s.clone();
    let newer = minion(&mut branch, "Pied Piper of Hameln", 1, 12);
    // Swap removal must not make the older Piper newest.
    branch.remove_unit(branch.unit_index(soldier).unwrap());
    check_state_based(&mut branch);
    assert_eq!(unit(&branch, skeleton).controller, 1);
    branch.remove_unit(branch.unit_index(newer).unwrap());
    assert_eq!(unit(&branch, skeleton).controller, 0);
    s.remove_unit(s.unit_index(piper).unwrap());
    assert_eq!(unit(&s, skeleton).controller, 1);
    assert_eq!(unit(&branch, skeleton).controller, 0);
}

#[test]
fn all_power_modifiers_settle_before_a_lethal_scan() {
    for order in [false, true] {
        let mut s = realm();
        let troll = minion(&mut s, "Bosk Troll", 0, 7);
        let monks = minion(&mut s, "Monks of Kobalsa", 0, 7);
        let mut sources = [("Wicked Witch", 1, 6), ("House Arn Bannerman", 0, 13)];
        if order {
            sources.reverse();
        }
        for (name, player, sq) in sources {
            minion(&mut s, name, player, sq);
        }
        deal_damage_to_unit_id(&mut s, troll, 1);
        check_state_based(&mut s);
        assert_eq!(s.unit_defence(unit(&s, troll)), 2);
        assert_eq!(s.unit_attack(unit(&s, monks)), 4);
        let banner = s
            .units
            .iter()
            .position(|u| u.card == card("House Arn Bannerman"))
            .unwrap();
        s.units[banner].silenced = true;
        check_state_based(&mut s);
        assert!(s.unit_index(troll).is_none());
    }
}

#[test]
fn coral_enables_bound_spirit_and_only_grants_water_casts() {
    let mut s = realm();
    let spirit = minion(&mut s, "Bound Spirit", 0, 10);
    assert!(unit(&s, spirit).is_disabled());
    let troll = minion(&mut s, "Bosk Troll", 0, 11);
    equip(&mut s, troll, "Eerie Coral");
    assert!(!unit(&s, spirit).is_disabled());
    s.remove_unit(s.unit_index(troll).unwrap());
    assert!(unit(&s, spirit).is_disabled());
    equip(&mut s, spirit, "Eerie Coral");
    assert!(!unit(&s, spirit).is_disabled());
    assert_eq!(s.unit_attack(unit(&s, spirit)), 5);
    s.players[0].hand.push(card("Shrink"));
    s.players[0].hand.push(card("Overpower"));
    let cast = |hand_idx| Action::CastMagic {
        hand_idx,
        caster_id: spirit,
        target_sq: (hand_idx == 0).then_some(10),
        target_unit: (hand_idx == 0).then_some(spirit),
    };
    let offers = expand_actions_with(&s, 0, &NoopRegistry);
    assert!(offers.contains(&cast(0)));
    assert!(
        !offers
            .iter()
            .any(|a| matches!(a,Action::CastMagic {hand_idx:1,caster_id,..} if *caster_id==spirit))
    );
    let before = format!("{s:?}");
    assert!(apply_action_without_hooks(&mut s, 0, cast(1)).is_err());
    assert_eq!(before, format!("{s:?}"));
    apply_action_without_hooks(&mut s, 0, cast(0)).unwrap();
    assert_eq!(s.unit_attack(unit(&s, spirit)), 1);
}

#[test]
fn elemental_relics_grant_power_and_only_offer_matching_thresholds() {
    let relics = [
        "Sensu of the Fang",
        "Mandrake Jars",
        "Hand of Glory",
        "Eerie Coral",
    ];
    let spells = ["Zap!", "Overpower", "Firebolts", "Shrink"];
    for (element, relic) in relics.into_iter().enumerate() {
        let mut s = realm();
        s.sites[1] = Some(Site::played(card("Spire"), 0, 1));
        s.sites[2] = Some(Site::played(card("Wasteland"), 0, 2));
        let bearer = minion(&mut s, "Bosk Troll", 0, 10);
        s.players[0].hand.push(card(relic));
        apply_action_without_hooks(
            &mut s,
            0,
            Action::CastCarriedArtifact {
                hand_idx: 0,
                unit_id: bearer,
            },
        )
        .unwrap();
        assert_eq!(s.unit_attack(unit(&s, bearer)), 4, "Frames {relic}");
        assert!(s.unit_keywords(unit(&s, bearer)).has(Keywords::SPELLCASTER));
        s.players[0].hand.extend(spells.map(card));
        let offered = expand_actions_with(&s, 0, &NoopRegistry);
        let mut cast = None;
        for (index, spell) in spells.into_iter().enumerate() {
            let action = offered.iter().copied().find(|action| {
                matches!(action, Action::CastMagic { hand_idx, caster_id, .. }
                    if usize::from(*hand_idx) == index && *caster_id == bearer)
            });
            assert_eq!(
                action.is_some(),
                index == element,
                "Frames {relic} {spell}"
            );
            if action.is_some() {
                cast = action;
            }
        }
        let mut departed = s.clone();
        let artifact_id = departed.artifacts[0].id;
        apply_action_without_hooks(
            &mut departed,
            0,
            Action::Drop {
                unit_id: bearer,
                artifact_id,
            },
        )
        .unwrap();
        assert_eq!(departed.unit_attack(unit(&departed, bearer)), 3);
        assert!(
            !departed
                .unit_keywords(unit(&departed, bearer))
                .has(Keywords::SPELLCASTER)
        );
        let before = format!("{departed:?}");
        let cast = cast.unwrap();
        assert!(apply_action_without_hooks(&mut departed, 0, cast).is_err());
        assert_eq!(format!("{departed:?}"), before);

        apply_action_without_hooks(&mut s, 0, cast).unwrap();
        assert!(!s.players[0].hand.contains(&card(spells[element])));
    }
}

#[test]
fn relic_spellcaster_permissions_combine_then_fall_away_under_acid_rain() {
    let mut s = realm();
    s.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    s.sites[2] = Some(Site::played(card("Wasteland"), 0, 2));
    let bearer = minion(&mut s, "Wind Sylph", 0, 10);
    equip(&mut s, bearer, "Hand of Glory");
    equip(&mut s, bearer, "Mandrake Jars");
    s.players[0]
        .hand
        .extend(["Zap!", "Firebolts", "Overpower", "Shrink", "Acid Rain"].map(card));
    assert_eq!(s.unit_attack(unit(&s, bearer)), 3);
    let offered_by_bearer = |s: &GameState| {
        expand_actions_with(s, 0, &NoopRegistry)
            .into_iter()
            .filter_map(|action| match action {
                Action::CastMagic {
                    hand_idx,
                    caster_id,
                    ..
                } if caster_id == bearer => Some(hand_idx),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(offered_by_bearer(&s), [0, 1, 2].into());
    apply_action_without_hooks(
        &mut s,
        0,
        Action::CastAura {
            hand_idx: 4,
            anchor_sq: 10,
        },
    )
    .unwrap();
    assert_eq!(s.unit_attack(unit(&s, bearer)), 1);
    assert_eq!(offered_by_bearer(&s), [0].into());
}

#[test]
fn shrink_sets_base_before_additions_and_expires_before_untap() {
    let mut s = realm();
    let caster = s.players[0].avatar_unit_id;
    let troll = minion(&mut s, "Bosk Troll", 1, 3);
    let distant = minion(&mut s, "Bosk Troll", 1, 13);
    equip(&mut s, troll, "Sword and Shield");
    s.players[0].hand.push(card("Shrink"));
    let cast = |target| Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(target),
    };
    let before = format!("{s:?}");
    assert!(apply_action_without_hooks(&mut s, 0, cast(distant)).is_err());
    assert_eq!(before, format!("{s:?}"));
    apply_action_without_hooks(&mut s, 0, cast(troll)).unwrap();
    assert_eq!(s.unit_attack(unit(&s, troll)), 2);
    assert_eq!(s.unit_defence(unit(&s, troll)), 2);
    let mut unequipped = s.clone();
    let gear = unequipped.artifacts[0].id.try_into().unwrap();
    sorcery_engine::ecs::attachment::set_carrier(
        &mut unequipped,
        sorcery_engine::ecs::attachment::Cargo::Artifact(gear),
        None,
    )
    .unwrap();
    assert_eq!(unequipped.unit_attack(unit(&unequipped, troll)), 0);
    assert!(s.players[0].cemetery.contains(&card("Shrink")));
    s.players[1].atlas.push(card("Valley"));
    apply_action_without_hooks(&mut s, 0, Action::EndTurn).unwrap();
    assert_eq!(s.unit_attack(unit(&s, troll)), 2);
    apply_action_without_hooks(
        &mut s,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    )
    .unwrap();
    apply_action_without_hooks(&mut s, 1, Action::EndTurn).unwrap();
    assert_eq!(s.unit_attack(unit(&s, troll)), 5);
}

#[test]
fn plate_uses_final_power_and_prevents_once_per_turn() {
    let mut s = realm();
    let troll = minion(&mut s, "Bosk Troll", 0, 7);
    equip(&mut s, troll, "Plate of the Whale");
    let slot = s.unit_index(troll).unwrap();
    let immobile = |s: &GameState| s.unit_keywords(unit(s, troll)).has(Keywords::IMMOBILE);
    s.units[slot].temp_power = -1;
    assert!(immobile(&s));
    s.units[slot].temp_power = 0;
    assert!(!immobile(&s));
    deal_damage_to_unit_id(&mut s, troll, 1);
    assert_eq!(unit(&s, troll).damage, 1);
    s.units[slot].temp_power = 1;
    deal_damage_to_unit_id(&mut s, troll, 1);
    assert_eq!(unit(&s, troll).damage, 1);
    deal_damage_to_unit_id(&mut s, troll, 1);
    assert_eq!(unit(&s, troll).damage, 2);
    s.turn += 1;
    deal_damage_to_unit_id(&mut s, troll, 1);
    assert_eq!(unit(&s, troll).damage, 2);
}

#[test]
fn shrink_respects_ward_protection_and_silenced_marks() {
    use sorcery_engine::ecs::query::View;
    let mut s = realm();
    let caster_id = s.players[0].avatar_unit_id;
    let target = minion(&mut s, "Bosk Troll", 1, 3);
    let slot = s.unit_index(target).unwrap();
    let key = target.try_into().unwrap();
    s.units[slot].silenced = true;
    s.units[slot].ward = true;
    s.units[slot].temp_keywords.0 |= Keywords::AIRBORNE;
    let before = View::new(&s).effective_unit(key).unwrap();
    assert!(before.keywords.has(Keywords::WARD));
    assert!(before.keywords.has(Keywords::AIRBORNE));
    s.players[0].hand.push(card("Shrink"));
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(3),
        target_unit: Some(target),
    };
    let mut amulet = s.clone();
    equip(&mut amulet, target, "Amulet of Niniane");
    assert!(
        View::new(&amulet)
            .effective_unit(key)
            .unwrap()
            .protected_from_magic
    );
    assert!(!expand_actions_with(&amulet, 0, &NoopRegistry).contains(&cast));
    assert!(apply_action_without_hooks(&mut amulet, 0, cast).is_err());
    assert!(unit(&amulet, target).ward);
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&cast));
    apply_action_without_hooks(&mut s, 0, cast).unwrap();
    let after = View::new(&s).effective_unit(key).unwrap();
    assert!(!after.keywords.has(Keywords::WARD));
    assert_eq!(after.attack, 3);
}

#[test]
fn piper_control_is_public_and_reverts_when_power_changes() {
    use sorcery_engine::ecs::observation::observe;
    let mut s = realm();
    let soldier = minion(&mut s, "Foot Soldier", 1, 7);
    equip(&mut s, soldier, "Amulet of Niniane");
    minion(&mut s, "Pied Piper of Hameln", 0, 4);
    for expected in [0, 1] {
        for seat in [0u8, 1] {
            let view = observe(&s, seat.try_into().unwrap(), &NoopRegistry);
            let bearer = view.units.iter().find(|u| u.id == soldier).unwrap();
            let expected = (Player::P1, Player::try_from(expected).unwrap());
            assert_eq!((bearer.owner, bearer.controller), expected);
            assert_eq!(
                (view.artifacts[0].owner, view.artifacts[0].controller),
                expected
            );
        }
        if expected == 0 {
            equip(&mut s, soldier, "Sword and Shield");
        }
    }
}

#[test]
fn overpower_chooses_an_ally_after_payment_and_expires_at_turn_end() {
    use sorcery_engine::ecs::observation::observe;
    let mut s = realm();
    let avatar = s.players[0].avatar_unit_id;
    let troll = minion(&mut s, "Bosk Troll", 0, 7);
    equip(&mut s, troll, "Amulet of Niniane");
    let monks = minion(&mut s, "Monks of Kobalsa", 0, 6);
    let enemy = minion(&mut s, "Bosk Troll", 1, 13);
    let spell = card("Overpower");
    s.players[0].hand.push(spell);
    let mana = s.available_mana(0);
    let cast = |target_unit| Action::CastMagic {
        hand_idx: 0,
        caster_id: avatar,
        target_sq: None,
        target_unit,
    };
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&cast(None)));
    assert!(apply_action_without_hooks(&mut s, 0, cast(Some(troll))).is_err());
    apply_action_without_hooks(&mut s, 0, cast(None)).unwrap();
    assert_eq!(s.available_mana(0), mana - 1);
    assert!(s.players[0].hand.is_empty() && s.players[0].cemetery.is_empty());
    let pick = |unit_id| Action::ChooseUnit { unit_id };
    let offers = observe(&s, 0u8.try_into().unwrap(), &NoopRegistry).visible_choices;
    assert_eq!(offers, [pick(avatar), pick(troll), pick(monks)]);
    assert!(
        observe(&s, 1u8.try_into().unwrap(), &NoopRegistry)
            .visible_choices
            .is_empty()
    );
    let before = format!("{s:?}");
    assert!(apply_action_without_hooks(&mut s, 1, pick(enemy)).is_err());
    assert!(apply_action_without_hooks(&mut s, 0, pick(enemy)).is_err());
    assert_eq!(before, format!("{s:?}"));
    let mut branch = s.clone();
    apply_action_without_hooks(&mut branch, 0, pick(monks)).unwrap();
    assert_eq!(branch.unit_attack(unit(&branch, monks)), 4);
    apply_action_without_hooks(&mut s, 0, pick(troll)).unwrap();
    assert_eq!(s.unit_attack(unit(&s, troll)), 5);
    assert_eq!(s.players[0].cemetery.as_slice(), [spell]);
    assert!(apply_action_without_hooks(&mut s, 0, pick(troll)).is_err());
    apply_action_without_hooks(&mut s, 0, Action::EndTurn).unwrap();
    assert_eq!(s.unit_attack(unit(&s, troll)), 3);
}

#[test]
fn boneyard_orders_passive_kings_active_first_even_though_genesis_is_reversed() {
    let mut s = realm();
    let soldier = minion(&mut s, "Foot Soldier", 1, 14);
    let king = card("King of the Realm");
    for seat in &mut s.players {
        seat.cemetery.push(king);
    }
    s.sites[3] = None;
    s.players[0].hand.push(card("Boneyard"));
    apply_action_without_hooks(&mut s, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    for player in [1, 0] {
        assert_eq!(s.action_player(), player);
        let pick = Action::ChoosePlacement {
            placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
        };
        apply_action_without_hooks(&mut s, player, pick).unwrap();
    }
    let kings: Vec<_> = s.units.iter().filter(|u| u.card == king).copied().collect();
    assert_eq!(kings.len(), 2);
    for _ in 0..2 {
        check_state_based(&mut s);
        for k in &kings {
            let current = unit(&s, k.id);
            assert_eq!((current.controller, s.unit_attack(current)), (0, 4));
        }
        assert_eq!(
            (
                unit(&s, soldier).controller,
                s.unit_attack(unit(&s, soldier))
            ),
            (0, 3)
        );
    }
    let first = kings.iter().find(|k| k.owner == 0).unwrap().id;
    s.remove_unit(s.unit_index(first).unwrap());
    check_state_based(&mut s);
    assert_eq!(
        (
            unit(&s, soldier).controller,
            s.unit_attack(unit(&s, soldier))
        ),
        (1, 2)
    );
}

#[test]
fn mesmerizing_a_king_changes_his_grants_and_deed_before_settlement() {
    let mut s = realm();
    for sq in 0..4 {
        s.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let king = minion(&mut s, "King of the Realm", 1, 3);
    let soldier = minion(&mut s, "Foot Soldier", 1, 8);
    equip(&mut s, soldier, "Land Deed");
    assert_eq!(s.sites[8].unwrap().controller, 1);
    let mana = s.available_mana(0);
    s.players[0].hand.push(card("Mesmerism"));
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: s.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: Some(king),
    };
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&cast));
    apply_action_without_hooks(&mut s, 0, cast).unwrap();
    for _ in 0..3 {
        check_state_based(&mut s);
        assert_eq!(
            (unit(&s, king).controller, unit(&s, soldier).controller),
            (0, 0)
        );
        assert_eq!(s.sites[8].unwrap().controller, 0);
    }
    assert_eq!(
        s.available_mana(0),
        mana + 1 - card("Mesmerism").def().cost.unwrap() as u16
    );
    s.remove_unit(s.unit_index(king).unwrap());
    assert_eq!(unit(&s, soldier).controller, 1);
    assert_eq!(s.sites[8].unwrap().controller, 1);
    s.artifacts.clear();
    check_state_based(&mut s);
    assert_eq!(s.sites[8].unwrap().controller, 0);
}

#[test]
fn competing_sisters_restore_control_and_power_when_the_older_source_leaves() {
    let mut s = realm();
    let undead = minion(&mut s, "Bone Rabble", 1, 13);
    let king = minion(&mut s, "Returned King", 0, 6);
    let older = minion(&mut s, "Sisters of Silence", 1, 7);
    let newer = minion(&mut s, "Sisters of Silence", 0, 8);
    let protected = minion(&mut s, "Monks of Kobalsa", 1, 7);
    for _ in 0..2 {
        check_state_based(&mut s);
        assert!(unit(&s, king).silenced && unit(&s, newer).silenced);
        assert!(!unit(&s, older).silenced && !unit(&s, protected).silenced);
        assert_eq!(
            (unit(&s, undead).controller, s.unit_attack(unit(&s, undead))),
            (1, 1)
        );
    }
    s.remove_unit(s.unit_index(older).unwrap());
    assert!(!unit(&s, king).silenced && !unit(&s, newer).silenced);
    assert_eq!(
        (unit(&s, undead).controller, s.unit_attack(unit(&s, undead))),
        (0, 2)
    );
}

#[test]
fn silence_affects_whole_sites_and_keeps_marks_grants_and_oversized_shape() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Pond"), 0, 1));
    state.sites[13] = None;
    let caster = state.players[0].avatar_unit_id;
    let caster_slot = state.unit_index(caster).unwrap();
    state.units[caster_slot].sq = 8;
    let wizard = minion(&mut state, "Apprentice Wizard", 0, 8);
    let slot = state.unit_index(wizard).unwrap();
    state.units[slot].ward = true;
    state.units[slot].stealth = true;
    equip(&mut state, wizard, "Wings of Invention");
    let giant = minion(&mut state, "Mountain Giant", 1, 6);
    let giant_shape = sorcery_engine::ecs::geometry::occupied_squares(unit(&state, giant));
    let monks = minion(&mut state, "Monks of Kobalsa", 1, 7);
    let submerged = summon_token_at(&mut state, "Hounds of Ondaros", 1, 12, Region::Underground).unwrap();
    let voidwalker = summon_token_at(&mut state, "Lacuna Entity", 1, 13, Region::Void).unwrap();

    state.players[0].hand = vec![card("Silence")];
    apply_action_without_hooks(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 }).unwrap();
    let affected = unit(&state, wizard);
    assert!(affected.silenced && affected.ward && affected.stealth);
    let keywords = state.unit_keywords(affected);
    assert!(!keywords.has(Keywords::SPELLCASTER));
    assert!(keywords.has(Keywords::AIRBORNE));
    assert!(unit(&state, giant).silenced);
    assert_eq!(sorcery_engine::ecs::geometry::occupied_squares(unit(&state, giant)), giant_shape);
    assert!(!unit(&state, monks).silenced);
    assert!(!unit(&state, caster).silenced);
    assert!(!unit(&state, voidwalker).silenced);
    assert!(state.unit_index(submerged).is_none());
    assert!(state.players[1].cemetery.contains(&card("Hounds of Ondaros")));

    state.players[0].hand = vec![card("Dispel")];
    apply_action_without_hooks(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id: caster, target_sq: Some(7), target_unit: None,
    }).unwrap();
    assert!(!unit(&state, giant).silenced);
    assert!(!unit(&state, wizard).silenced);
    assert!(state.unit_keywords(unit(&state, wizard)).has(Keywords::SPELLCASTER));
    assert!(state.auras.is_empty());
}

#[test]
fn bower_replaces_printed_mortal_and_silences_both_sisters() {
    for name in ["Sisters of Silence", "Sister Stefánia"] {
        let mut state = realm();
        let sisters = minion(&mut state, name, 1, 7);
        let beast = minion(&mut state, "Brown Bears", 1, 8);
        state.sites[3] = Some(Site::played(card("Bower of Bliss"), 0, 3));
        check_state_based(&mut state);
        assert!(unit(&state, sisters).silenced);
        assert!(!unit(&state, beast).silenced);
        let view = sorcery_engine::ecs::query::View::new(&state);
        let current = view.effective_unit(sisters.try_into().unwrap()).unwrap();
        assert!(current.matches_tribes(sorcery_engine::tribes::Beast));
        assert!(!current.matches_tribes(sorcery_engine::tribes::Mortal));
    }
}

#[test]
fn silent_hills_stops_animated_rain_before_bower_silences_the_sisters() {
    for name in ["Sisters of Silence", "Sister Stefánia"] {
        let mut state = realm_with_avatar("Enchantress");
        let caster = state.players[0].avatar_unit_id;
        let play = |state: &mut GameState, action| {
            assert!(expand_actions_with(state, 0, &NoopRegistry).contains(&action), "{action:?}");
            apply_action_without_hooks(state, 0, action).unwrap();
        };
        state.sites[1] = None;
        state.players[0].hand = vec![card("Silent Hills")];
        play(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
        let sisters = minion(&mut state, name, 1, 9);
        let sparrow = minion(&mut state, "Grain Sparrow", 1, 14);
        let mut bower = Site::played(card("Bower of Bliss"), 0, 3);
        bower.bower_after = Some(sparrow);
        state.sites[3] = Some(bower);
        state.players[0].hand = vec![card("Acid Rain")];
        play(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 });
        let rain = state.auras[0].id;
        state.players[0].hand = vec![card("Kythera Mechanism")];
        play(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: caster });
        play(&mut state, Action::AnimateAura { aura_id: Some(rain) });
        assert!(!state.has_pending_response());
        check_state_based(&mut state);
        assert!(unit(&state, rain).silenced);
        assert!(!state.site_is_silenced(3));
        assert!(unit(&state, sisters).silenced);
        assert!(!unit(&state, sparrow).silenced, "{name}");
        assert!(state.unit_keywords(unit(&state, sparrow)).has(Keywords::AIRBORNE));
    }
}

fn animated_rain_with_bower(name: &str, order: &str) -> (GameState, u16, u16) {
    let mut state = realm_with_avatar("Enchantress");
    state.sites[3] = None;
    let caster = state.players[0].avatar_unit_id;
    let mut sisters = 0;
    let play = |state: &mut GameState, action| {
        assert!(expand_actions_with(state, 0, &NoopRegistry).contains(&action), "{action:?}");
        apply_action_without_hooks(state, 0, action).unwrap();
    };
    for source in order.chars() {
        match source {
            'B' => {
                state.players[0].hand = vec![card("Bower of Bliss")];
                play(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 });
            }
            'R' => {
                state.players[0].hand = vec![card("Acid Rain")];
                play(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 });
            }
            'G' | 'C' | 'H' => {
                use sorcery_engine::engine::CemeteryCard;
                let sq = match source {
                    'H' => 14,
                    'G' => 9,
                    _ => 7,
                };
                sisters = minion(&mut state, name, 0, sq);
                state.players[0].cemetery.push(card("Sister Stefánia"));
                state.players[0].hand = vec![card("The Pallid Bust")];
                play(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: sisters });
                if !state.auras.is_empty() {
                    play(&mut state, Action::AnimateAura { aura_id: None });
                }
                play(&mut state, Action::ChooseCemeteryCard {
                    card: Some(CemeteryCard { owner: 0, index: 0 }),
                });
            }
            'L' => {
                let slot = state.unit_index(caster).unwrap();
                state.units[slot].tapped = false;
                state.units[slot].sq = 18;
                state.sites[19] = None;
                state.players[0].hand = vec![card("Silent Hills")];
                play(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 19 });
                state.units[slot].sq = 2;
            }
            _ => sisters = minion(&mut state, name, 1, 7),
        }
    }
    let rain = state.auras[0].id;
    state.players[0].hand = vec![card("Kythera Mechanism")];
    play(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: caster });
    play(&mut state, Action::AnimateAura { aura_id: Some(rain) });
    assert!(!state.has_pending_response());
    (state, sisters, rain)
}

#[test]
fn a_younger_rest_watcher_disables_rain_before_it_can_silence_bower() {
    for name in ["Sisters of Silence", "Sister Stefánia"] {
        for (watcher, sq) in [("Hillock Basilisk", 2), ("Stone-gaze Gorgons", 1)] {
            let (mut state, sisters, rain) = animated_rain_with_bower(name, "RBS");
            let slot = state.unit_index(sisters).unwrap();
            state.units[slot].sq = 9;
            minion(&mut state, watcher, 0, sq);
            let sparrow = minion(&mut state, "Grain Sparrow", 1, 14);
            for _ in 0..2 {
                check_state_based(&mut state);
                assert!(unit(&state, rain).is_disabled());
                assert!(!state.site_is_silenced(3), "{watcher} with {name}");
                assert!(unit(&state, sisters).silenced);
                assert!(state.unit_keywords(unit(&state, sparrow)).has(Keywords::AIRBORNE));
            }
        }
    }
}

fn protected_site_under_rain(site: &str) -> (GameState, u16) {
    let (mut state, sisters, _) = animated_rain_with_bower("Sisters of Silence", "RBS");
    let slot = state.unit_index(sisters).unwrap();
    state.units[slot].sq = 9;
    let bluecap = minion(&mut state, "Bluecap Knockers", 0, 7);
    state.sites[7] = Some(Site::played(card(site), 0, 7));
    check_state_based(&mut state);
    assert!(!state.site_is_silenced(3), "{site}");
    assert!(!state.site_is_silenced(7), "{site}");
    assert!(!state.acid_rain_at(7));
    (state, bluecap)
}

#[test]
fn bluecap_keeps_the_normal_site_and_equipment_result() {
    for site in [
        "Donnybrook Inn", "Tournament Grounds", "Court of Equity", "Mock Court", "Mobbed Court",
        "Bureau of Occult Control", "Elder Ruins", "Kingdom of Agartha", "Haystack", "Purgatory",
        "Maelström",
    ] {
        let (mut state, bluecap) = protected_site_under_rain(site);
        let power = state.unit_attack(unit(&state, bluecap));
        equip(&mut state, bluecap, "Sword and Shield");
        assert_eq!(state.unit_attack(unit(&state, bluecap)), power + 2, "{site}");
    }
}

#[test]
fn bluecap_keeps_the_void_active_under_animated_rain() {
    let (mut state, sisters, rain) = animated_rain_with_bower("Sisters of Silence", "RBS");
    let slot = state.unit_index(sisters).unwrap();
    state.units[slot].sq = 9;
    let bluecap = minion(&mut state, "Bluecap Knockers", 0, 7);
    state.sites[7] = Some(Site::played(card("The Void"), 0, 7));
    check_state_based(&mut state);
    // Neither minion has Voidwalk. Even 1 portion of Rain in the void is enough.
    assert!(state.unit_index(bluecap).is_none());
    assert!(state.unit_index(rain).is_none());
    assert!(state.players[0].banished.contains(&card("Acid Rain")));
    assert!(unit(&state, sisters).silenced);
}

#[test]
fn bluecap_preserves_destination_discounts_under_animated_rain() {
    for (site, name, cost) in [
        ("Hamlet", "Brown Bears", 3),
        ("Town", "Dwarven Digging Team", 1),
        ("Major City", "Angel Ascendant", 1),
        ("Camelot", "Crown Prince", 2),
        ("Dragonlord's Lair", "Ancient Dragon", 6),
    ] {
        let (mut state, _) = protected_site_under_rain(site);
        if name == "Ancient Dragon" {
            assert!(!state.thresholds_of(0).meets(card(name).def().thresholds));
        }
        state.players[0].hand = vec![card(name)];
        assert!(state.pay_mana(0, (state.available_mana(0) - cost) as u8));
        let cast = Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface };
        assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&cast), "{site}");
        apply_action_without_hooks(&mut state, 0, cast).unwrap();
        assert_eq!(state.available_mana(0), 0);
        if state.has_pending_response() {
            let decline = Action::AnimateAura { aura_id: None };
            assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&decline));
            apply_action_without_hooks(&mut state, 0, decline).unwrap();
        }
        assert!(!state.has_pending_response());
        assert!(state.units.iter().any(|unit| unit.card == card(name) && unit.sq == 7));
    }
}

#[test]
fn bust_bearers_keep_the_normal_silence_order() {
    for name in ["Sisters of Silence", "Sister Stefánia"] {
        for order in ["BGR", "BRG", "GBR", "GRB", "RBG", "RGB"] {
            let (mut state, sisters, rain) = animated_rain_with_bower(name, order);
            state.sites[7] = Some(Site::played(card("Sinkhole"), 0, 7));
            check_state_based(&mut state);
            assert!(!unit(&state, sisters).silenced, "{order}");
            assert!(unit(&state, rain).silenced, "{order}");
            assert!(!state.site_is_silenced(7), "{order}");
            sacrifice_sinkhole(state);
        }

        let (state, sisters, rain) = animated_rain_with_bower(name, "BCR");
        assert!(!unit(&state, sisters).silenced);
        assert!(unit(&state, rain).silenced);
        assert!(!state.site_is_silenced(7));
    }
}

#[test]
fn silent_hills_on_a_second_bust_bearer_keeps_sinkhole_available() {
    let (mut state, bearer, rain) = animated_rain_with_bower("Sisters of Silence", "BSHLR");
    state.sites[7] = Some(Site::played(card("Sinkhole"), 0, 7));
    check_state_based(&mut state);
    assert!(unit(&state, bearer).silenced);
    assert!(unit(&state, rain).silenced);
    sacrifice_sinkhole(state);
}

#[test]
fn bluecap_allows_sinkhole_sacrifice_under_animated_rain() {
    let (state, _) = protected_site_under_rain("Sinkhole");
    sacrifice_sinkhole(state);
}

fn sacrifice_sinkhole(mut state: GameState) {
    let destroy = Action::ActivateSite { sq: 7, target: sorcery_engine::engine::SiteTarget::Site(12) };
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&destroy));
    apply_action_without_hooks(&mut state, 0, destroy).unwrap();
    assert!(!state.has_pending_response());
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(state.sites[12].unwrap().is_rubble);
    assert!(state.players[0].cemetery.contains(&card("Sinkhole")));
}

#[test]
fn bluecap_keeps_summon_bans_under_animated_rain() {
    let (mut state, _) = protected_site_under_rain("No Man's Land");
    state.players[0].hand = vec![card("Brown Bears")];
    let actions = expand_actions_with(&state, 0, &NoopRegistry);
    for sq in [7, 12] {
        assert!(!actions.contains(&Action::CastMinion { hand_idx: 0, sq, region: Region::Surface }));
    }
}

#[test]
fn bluecap_keeps_the_bridge_border_under_animated_rain() {
    let (state, bluecap) = protected_site_under_rain("Perilous Bridge");
    let reach = state.reachable_by(unit(&state, bluecap), state.terrain_masks(), 1);
    assert_eq!(reach[Region::Surface as usize] & (1 << 12), 0);
}

#[test]
fn rain_suppresses_hamlet_discount_only_when_it_applies() {
    for (order, cost) in [("RBS", 4), ("SBR", 3)] {
        let (mut state, _, _) = animated_rain_with_bower("Sisters of Silence", order);
        state.sites[7] = Some(Site::played(card("Hamlet"), 0, 7));
        check_state_based(&mut state);
        state.players[0].hand = vec![card("Brown Bears")];
        let cast = Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface };
        assert!(state.pay_mana(0, (state.available_mana(0) - 3) as u8));
        assert_eq!(expand_actions_with(&state, 0, &NoopRegistry).contains(&cast), cost == 3);
        if cost == 4 {
            state.gain_mana(0, 1);
            assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&cast));
        }
        apply_action_without_hooks(&mut state, 0, cast).unwrap();
        assert_eq!(state.available_mana(0), 0);
        if state.has_pending_response() {
            let decline = Action::AnimateAura { aura_id: None };
            assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&decline));
            apply_action_without_hooks(&mut state, 0, decline).unwrap();
        }
        assert!(!state.has_pending_response());
        assert!(state.units.iter().any(|unit| unit.card == card("Brown Bears") && unit.sq == 7));
    }
}

#[test]
fn bower_rain_and_sisters_apply_once_in_entry_order() {
    for name in ["Sisters of Silence", "Sister Stefánia"] {
        for order in ["BSR", "BRS", "RBS", "RSB", "SBR", "SRB"] {
            let (mut state, sisters, rain) = animated_rain_with_bower(name, order);
            for _ in 0..2 {
                check_state_based(&mut state);
                assert_eq!(unit(&state, sisters).silenced, !order.starts_with('R'), "{name} {order}");
                assert_eq!(unit(&state, rain).silenced, !order.starts_with('B'), "{name} {order}");
                assert_eq!(state.site_is_silenced(3), !order.starts_with('S'), "{name} {order}");
                let view = sorcery_engine::ecs::query::View::new(&state);
                let current = view.effective_unit(sisters.try_into().unwrap()).unwrap();
                assert_eq!(current.matches_tribes(sorcery_engine::tribes::Beast), !order.starts_with('R'));
                assert_eq!(current.matches_tribes(sorcery_engine::tribes::Mortal), order.starts_with('R'));
            }

            // A disabled Sister cannot close the cycle.
            let slot = state.unit_index(sisters).unwrap();
            state.units[slot].disabled = true;
            check_state_based(&mut state);
            assert!(state.site_is_silenced(3));
            assert!(!unit(&state, sisters).silenced);
            assert!(!unit(&state, rain).silenced);
            state.units[slot].disabled = false;

            // Another site silence breaks the cycle. Only the Sisters apply.
            state.sites[3].as_mut().unwrap().silenced = true;
            check_state_based(&mut state);
            assert!(!unit(&state, sisters).silenced);
            assert!(unit(&state, rain).silenced);
            assert!(!state.acid_rain_at(3));

            // With the Sisters out of reach, even a younger Rain stops the Bower.
            state.sites[3].as_mut().unwrap().silenced = false;
            state.units[slot].sq = 19;
            check_state_based(&mut state);
            assert!(!unit(&state, sisters).silenced);
            assert!(!unit(&state, rain).silenced);
            assert!(state.site_is_silenced(3));

            // Silence reaches the Sisters but not Rain. Bower cannot affect a distant Mortal.
            state.units[slot].sq = 12;
            let soldier = minion(&mut state, "Foot Soldier", 1, 16);
            let silence = sorcery_engine::state::Aura {
                id: state.alloc_id(),
                card: card("Silence"),
                sq_mask: (1 << 12) | (1 << 13) | (1 << 17) | (1 << 18),
                animation: None,
                ..state.auras[0]
            };
            state.auras.push(silence);
            check_state_based(&mut state);
            assert!(unit(&state, sisters).silenced);
            assert!(!unit(&state, soldier).silenced);
            assert!(state.site_is_silenced(3));
        }
    }
}

#[test]
fn animated_silence_keeps_its_effect_unless_an_older_remover_applies_first() {
    for sisters_first in [false, true] {
        let mut state = realm_with_avatar("Enchantress");
        state.sites[1] = Some(Site::played(card("Pond"), 0, 1));
        let caster = state.players[0].avatar_unit_id;
        let caster_slot = state.unit_index(caster).unwrap();
        state.units[caster_slot].sq = 0;
        let below = summon_token_at(&mut state, "Hounds of Ondaros", 1, 12, Region::Underground).unwrap();
        let slot = state.unit_index(below).unwrap();
        state.units[slot].extra_keywords = Keywords(Keywords::BURROWING);
        let older_sisters = sisters_first.then(|| minion(&mut state, "Sisters of Silence", 1, 6));
        state.players[0].hand = vec![card("Silence")];
        apply_action_without_hooks(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 6 }).unwrap();
        let aura = state.auras[0].id;
        assert!(unit(&state, below).silenced);
        let sisters = older_sisters.unwrap_or_else(|| minion(&mut state, "Sisters of Silence", 1, 6));

        state.players[0].hand = vec![card("Kythera Mechanism")];
        apply_action_without_hooks(&mut state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: caster }).unwrap();
        apply_action_without_hooks(&mut state, 0, Action::AnimateAura { aura_id: Some(aura) }).unwrap();
        for _ in 0..2 {
            check_state_based(&mut state);
            assert!(unit(&state, aura).silenced);
            assert_eq!(unit(&state, below).silenced, !sisters_first);
            assert_eq!(unit(&state, sisters).silenced, !sisters_first);
        }
    }
}

// The other Silence isn't a minion, so nothing can silence it. It applies first, even if it is the younger one.
#[test]
fn animated_silence_has_no_effect_while_another_silence_affects_it() {
    for anchors in [[6, 7], [7, 6]] {
        let mut state = realm_with_avatar("Enchantress");
        state.sites[1] = Some(Site::played(card("Pond"), 0, 1));
        let caster = state.players[0].avatar_unit_id;
        let caster_slot = state.unit_index(caster).unwrap();
        state.units[caster_slot].sq = 0;
        let soldier = minion(&mut state, "Foot Soldier", 1, 8);
        for anchor_sq in anchors {
            state.players[0].hand = vec![card("Silence")];
            apply_action_without_hooks(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq }).unwrap();
            if state.has_pending_response() {
                apply_action_without_hooks(&mut state, 0, Action::AnimateAura { aura_id: None }).unwrap();
            }
        }
        let animated = state.auras[anchors.iter().position(|&sq| sq == 7).unwrap()].id;
        assert!(unit(&state, soldier).silenced);
        state.players[0].hand = vec![card("Kythera Mechanism")];
        apply_action_without_hooks(&mut state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: caster }).unwrap();
        apply_action_without_hooks(&mut state, 0, Action::AnimateAura { aura_id: Some(animated) }).unwrap();
        check_state_based(&mut state);
        assert!(!unit(&state, soldier).silenced, "{anchors:?}");
    }
}

// The Sisters silence the Society, so the Globe connects the edges and is next to them.
#[test]
fn sisters_of_silence_reach_what_comes_near_as_they_silence_it() {
    let mut state = realm();
    state.sites[3] = Some(Site::played(card("Infusion Factory"), 0, 3));
    for sq in [4, 13, 19] {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card("Magellan Globe"), owner: 0, controller: 0, sq: 4, region: Region::Surface, carried_by: None, tapped: false, facing: 0,
    });
    let society = minion(&mut state, "Flat Realm Society", 0, 13);
    check_state_based(&mut state);
    assert!(!unit(&state, id).silenced, "an Automaton");
    minion(&mut state, "Sisters of Silence", 0, 19);
    for _ in 0..2 {
        state.units.reverse();
        check_state_based(&mut state);
        assert!(unit(&state, society).silenced && unit(&state, id).silenced);
    }
}

#[test]
fn tabula_can_be_cast_on_an_enemy_and_removes_a_control_source_until_detached() {
    let mut s = realm();
    let soldier = minion(&mut s, "Foot Soldier", 0, 8);
    let king = minion(&mut s, "King of the Realm", 1, 12);
    assert_eq!(unit(&s, soldier).controller, 1);
    s.players[0].hand.push(card("Tabula Rasa"));
    let cast = Action::CastCarriedArtifact {
        hand_idx: 0,
        unit_id: king,
    };
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&cast));
    apply_action_without_hooks(&mut s, 0, cast).unwrap();
    assert!(unit(&s, king).silenced);
    assert_eq!(unit(&s, soldier).controller, 0);
    s.artifacts.clear();
    check_state_based(&mut s);
    assert!(!unit(&s, king).silenced);
    assert_eq!(unit(&s, soldier).controller, 1);
}

#[test]
fn crown_remembers_a_kill_before_equipping_and_excludes_prevented_or_unrelated_deaths() {
    use sorcery_engine::engine::strike_unit;
    for victim in ["Black Cat", "Foot Soldier"] {
        let mut s = realm();
        let killer = minion(&mut s, "Bosk Troll", 0, 8);
        let target = minion(&mut s, victim, 1, 8);
        let power = s.unit_attack(unit(&s, killer));
        strike_unit(&mut s, killer, target);
        check_state_based(&mut s);
        let unrelated = minion(&mut s, "Skeleton", 1, 9);
        deal_damage_to_unit_id(&mut s, unrelated, 9);
        check_state_based(&mut s);
        equip(&mut s, killer, "Crown of the Victor");
        assert_eq!(
            s.unit_attack(unit(&s, killer)),
            power + if victim == "Black Cat" { 0 } else { 3 }
        );
    }
}

// Codex, Lance: "if the minion is immediately disabled or silenced when entering the realm due to an
// ongoing ability, it will not actually gain a Lance token." Ward and Stealth are gained the same way.
#[test]
fn minions_dealt_beside_the_sisters_gain_no_marks_on_either_side() {
    for name in ["Kingswood Poachers", "Holy Warrior", "Blue Knight", "Sister Stefánia"] {
        for dealt in [[name, "Sisters of Silence"], ["Sisters of Silence", name]] {
            let mut state = realm();
            let caster_id = state.players[0].avatar_unit_id;
            state.players[0].hand.push(card("Golden Dawn"));
            state.players[0].spellbook.extend(["Blink", "Shrink", "Lash", dealt[1], dealt[0]].map(card));
            let cast = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
            apply_action_without_hooks(&mut state, 0, cast).unwrap();
            deal(&mut state, &NoopRegistry);
            for first in expand_actions_with(&state, 0, &NoopRegistry) {
                let mut state = state.clone();
                apply_action_without_hooks(&mut state, 0, first).unwrap();
                let minion = state.units.iter().find(|unit| unit.card == card(name)).unwrap();
                let marked = minion.stealth || minion.ward || state.artifacts.iter().any(|item| item.carried_by == Some(minion.id));
                assert_eq!(marked, !minion.silenced, "{dealt:?} {first:?}");
            }
        }
    }
}

#[test]
fn golden_dawn_lets_the_player_order_simultaneous_sisters_without_changing_locations() {
    let mut s = realm();
    let caster_id = s.players[0].avatar_unit_id;
    let avatar = s.unit_index(caster_id).unwrap();
    s.units[avatar].deaths_door = true;
    s.players[0].hand.push(card("Golden Dawn"));
    s.players[0].spellbook.extend(
        [
            "Foot Soldier",
            "Blink",
            "Shrink",
            "Lash",
            "Sisters of Silence",
            "Sisters of Silence",
        ]
        .map(card),
    );
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: None,
    };
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&cast));
    apply_action_without_hooks(&mut s, 0, cast).unwrap();
    deal(&mut s, &NoopRegistry);
    assert_eq!(s.players[0].spellbook.last(), Some(&card("Foot Soldier")));
    let actions = expand_actions_with(&s, 0, &NoopRegistry);
    assert_eq!(actions.len(), 2);
    for action in actions {
        let Action::OrderPassiveEntry { unit_id } = action else {
            panic!()
        };
        let mut branch = s.clone();
        let before = format!("{branch:?}");
        assert!(apply_action_without_hooks(&mut branch, 1, action).is_err());
        assert_eq!(before, format!("{branch:?}"));
        apply_action_without_hooks(&mut branch, 0, action).unwrap();
        for u in branch.units.iter().filter(|u| !u.is_avatar) {
            assert_eq!(u.sq, unit(&s, u.id).sq);
            assert_eq!(u.silenced, u.id != unit_id);
            assert!(branch.unit_keywords(u).has(Keywords::CHARGE));
        }
        assert_eq!(
            branch.players[0].cemetery.as_slice(),
            &[card("Golden Dawn")]
        );
        assert!(!branch.has_pending_response());
    }
}

#[test]
fn minions_that_enter_with_the_saint_of_redemption_enter_tapped_wherever_they_are_dealt() {
    for spells in [["Foot Soldier", "Saint of Redemption"], ["Saint of Redemption", "Foot Soldier"]] {
        let mut s = realm();
        let caster_id = s.players[0].avatar_unit_id;
        s.players[0].hand.push(card("Golden Dawn"));
        s.players[0].spellbook.extend(["Blink", "Shrink", "Lash"].into_iter().chain(spells).map(card));
        let cast = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
        apply_action_without_hooks(&mut s, 0, cast).unwrap();
        deal(&mut s, &NoopRegistry);
        while let [action, ..] = expand_actions_with(&s, 0, &NoopRegistry)[..] {
            if !matches!(action, Action::OrderPassiveEntry { .. }) { break; }
            assert!(s.units.iter().all(|unit| unit.is_avatar || unit.tapped), "before the order is chosen");
            apply_action_without_hooks(&mut s, 0, action).unwrap();
        }
        let entered: Vec<_> = s.units.iter().filter(|unit| !unit.is_avatar).map(|unit| unit.tapped).collect();
        assert_eq!(entered, [true, true], "{spells:?}");
    }
}

#[test]
fn crown_credits_the_spellcaster_and_the_retaliating_defender() {
    let mut s = realm();
    s.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    let caster_id = s.players[0].avatar_unit_id;
    let target = minion(&mut s, "Skeleton", 1, 7);
    s.players[0].hand.push(card("Zap!"));
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: Some(target),
    };
    apply_action_without_hooks(&mut s, 0, cast).unwrap();
    assert!(s.unit_index(target).is_none());
    let base = s.unit_attack(unit(&s, caster_id));
    equip(&mut s, caster_id, "Crown of the Victor");
    assert_eq!(s.unit_attack(unit(&s, caster_id)), base + 3);
    let attacker_id = minion(&mut s, "Foot Soldier", 0, 7);
    let i = s.unit_index(attacker_id).unwrap();
    s.units[i].entered_turn = 1;
    let target_id = minion(&mut s, "Bosk Troll", 1, 7);
    apply_action_without_hooks(
        &mut s,
        0,
        Action::AttackUnit {
            attacker_id,
            target_id,
        },
    )
    .unwrap();
    assert!(s.unit_index(attacker_id).is_none());
    equip(&mut s, target_id, "Crown of the Victor");
    assert_eq!(s.unit_attack(unit(&s, target_id)), 6);
}

#[test]
fn golden_dawn_orders_genesis_separately_and_checks_deaths_door_after_the_last_hook() {
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry};
    use sorcery_engine::engine::apply_action_with;
    struct ObserveGenesis;
    fn observe(s: &mut GameState, ctx: &EffectCtx) {
        let u = unit(s, ctx.source_unit.unwrap());
        assert!(!s.unit_keywords(u).has(Keywords::CHARGE));
        s.players[0].hand.push(ctx.source_card);
        let i = s.unit_index(s.players[0].avatar_unit_id).unwrap();
        s.units[i].deaths_door = true;
    }
    impl ScriptRegistry for ObserveGenesis {
        fn genesis(&self, card: CardId) -> Option<HookFn> {
            matches!(card.def().name, "Bosk Troll" | "Field Laborers").then_some(observe)
        }
    }
    let mut s = realm();
    let caster_id = s.players[0].avatar_unit_id;
    s.players[0].hand.push(card("Golden Dawn"));
    s.players[0]
        .spellbook
        .extend(["Field Laborers", "Bosk Troll"].map(card));
    let act =
        |s: &mut GameState, a| apply_action_with::<false, _>(s, 0, a, &ObserveGenesis, &mut vec![]);
    act(
        &mut s,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    )
    .unwrap();
    deal(&mut s, &ObserveGenesis);
    let first = expand_actions_with(&s, 0, &ObserveGenesis)[0];
    let Action::OrderPassiveEntry { unit_id } = first else {
        panic!()
    };
    let last = unit(&s, unit_id).card;
    act(&mut s, first).unwrap();
    let choices = expand_actions_with(&s, 0, &ObserveGenesis);
    assert_eq!(choices.len(), 2);
    assert!(act(&mut s, first).is_err());
    let choice = choices
        .into_iter()
        .find(|a| matches!(a,Action::OrderGenesis{unit_id:other} if *other!=unit_id))
        .unwrap();
    act(&mut s, choice).unwrap();
    assert_eq!(s.players[0].hand.len(), 2);
    assert_eq!(s.players[0].hand[1], last);
    for u in s.units.iter().filter(|u| !u.is_avatar) {
        assert!(s.unit_keywords(u).has(Keywords::CHARGE));
    }
}

#[test]
fn corruptor_adds_types_before_control_and_keeps_the_original_tribe() {
    let mut s = realm();
    let avatar = s.unit_index(s.players[0].avatar_unit_id).unwrap();
    s.units[avatar].card = card("Corruptor");
    let mortal = minion(&mut s, "Foot Soldier", 0, 7);
    let beast = minion(&mut s, "Wild Boars", 0, 8);
    let angel = minion(&mut s, "Silver Valkyries", 0, 9);
    use sorcery_engine::{ecs::query::View, tribes::{Angel, Beast, Demon, Monster, Mortal, Undead}};
    let effective = |id: u16| View::new(&s).effective_unit(id.try_into().unwrap()).unwrap();
    assert!(effective(mortal).matches_tribes(Mortal & Undead));
    assert!(effective(beast).matches_tribes(Beast & Monster));
    assert!(effective(angel).matches_tribes(Angel & Demon));
    assert!(!effective(beast).matches_tribes(Demon | Undead));
    assert!(effective(angel).matches_tribes(!Undead));
    for id in [mortal, beast, angel] {
        assert!(s.treats_as_evil(unit(&s, id), 1));
    }
    let king = minion(&mut s, "Returned King", 1, 14);
    for _ in 0..3 {
        check_state_based(&mut s);
        assert_eq!(unit(&s, mortal).controller, 1);
        assert_eq!(s.unit_attack(unit(&s, mortal)), 2);
    }
    s.remove_unit(s.unit_index(king).unwrap());
    minion(&mut s, "King of the Realm", 1, 14);
    assert_eq!(unit(&s, mortal).controller, 1);
    s.units[avatar].silenced = true;
    check_state_based(&mut s);
    assert!(!s.treats_as_evil(unit(&s, mortal), 1));
    assert_eq!(unit(&s, mortal).controller, 1);
}

#[test]
fn watchtower_checks_site_silence_and_enemy_control_and_consumes_only_current_stealth() {
    let mut s = realm();
    s.sites[7] = Some(Site::played(card("Watchtower"), 0, 7));
    s.sites[7].as_mut().unwrap().silenced = true;
    let enemy = minion(&mut s, "Bosk Troll", 1, 8);
    let ally = minion(&mut s, "Bosk Troll", 0, 8);
    for id in [enemy, ally] {
        let slot = s.unit_index(id).unwrap();
        s.units[slot].stealth = true;
    }
    check_state_based(&mut s);
    assert!(unit(&s, enemy).stealth);
    s.sites[7].as_mut().unwrap().silenced = false;
    check_state_based(&mut s);
    assert!(!unit(&s, enemy).stealth && unit(&s, ally).stealth);
    s.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    check_state_based(&mut s);
    assert!(!unit(&s, enemy).stealth);
    let slot = s.unit_index(enemy).unwrap();
    s.units[slot].stealth = true;
    check_state_based(&mut s);
    assert!(unit(&s, enemy).stealth);
}

#[test]
fn airborne_loss_overrides_later_equipment_but_leaves_the_movement_grant() {
    use sorcery_engine::grid::Loc;
    let mut s = realm();
    let id = minion(&mut s, "Foot Soldier", 0, 6);
    let i = s.unit_index(id).unwrap();
    s.units[i].entered_turn = 1;
    let baron = minion(&mut s, "Sky Baron", 1, 16);
    let movement = Action::MoveUnit {
        unit_id: id,
        dest: Loc {
            sq: 8,
            region: Region::Surface,
        },
    };
    assert!(!expand_actions_with(&s, 0, &NoopRegistry).contains(&movement));
    equip(&mut s, id, "Wings of Invention");
    assert!(!s.unit_keywords(unit(&s, id)).has(Keywords::AIRBORNE));
    assert!(s.unit_keywords(unit(&s, baron)).has(Keywords::AIRBORNE));
    assert!(expand_actions_with(&s, 0, &NoopRegistry).contains(&movement));
    let mut branch = s.clone();
    apply_action_without_hooks(&mut branch, 0, movement).unwrap();
    assert_eq!(unit(&branch, id).sq, 8);
    s.remove_unit(s.unit_index(baron).unwrap());
    assert!(s.unit_keywords(unit(&s, id)).has(Keywords::AIRBORNE));
}

#[test]
fn nearby_hounds_strip_enemy_stealth_only_while_the_source_is_active() {
    for source in ["Scent Hounds", "Hounds of Ondaros"] {
        let mut s = realm();
        let enemy = minion(&mut s, "Bosk Troll", 1, 7);
        let hound = minion(&mut s, source, 0, 8);
        let slot = s.unit_index(hound).unwrap();
        let target = s.unit_index(enemy).unwrap();
        s.units[slot].silenced = true;
        s.units[target].stealth = true;
        check_state_based(&mut s);
        assert!(unit(&s, enemy).stealth);
        s.units[slot].silenced = false;
        check_state_based(&mut s);
        assert!(!unit(&s, enemy).stealth);
    }
}

#[test]
fn ward_benefits_follow_live_marks_on_units_and_sites_across_the_realm() {
    use sorcery_engine::engine::apply_action_with;
    use sorcery_engine::StaticScriptRegistry;
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].card = card("Savior");
    state.sites[3] = Some(Site::played(card("Spire"), 0, 3));
    state.sites[6].as_mut().unwrap().ward = true;
    state.sites[18] = Some(Site::played(card("Valley"), 1, 18));
    state.sites[18].as_mut().unwrap().ward = true;
    let act = |state: &mut GameState, action| {
        assert!(
            expand_actions_with(state, 0, &registry).contains(&action),
            "{action:?}"
        );
        apply_action_with::<false, _>(state, 0, action, &registry, &mut vec![]).unwrap();
    };
    let cast = |state: &mut GameState, name, sq| {
        state.players[0].hand.push(card(name));
        act(
            state,
            Action::CastMinion {
                hand_idx: 0,
                sq,
                region: Region::Surface,
            },
        );
        state
            .units
            .iter()
            .find(|unit| unit.card == card(name))
            .unwrap()
            .id
    };

    let faith = cast(&mut state, "Faith Incarnate", 6);
    let angel = cast(&mut state, "Angel Ascendant", 7);
    let stats = |state: &GameState, id| {
        (
            state.unit_attack(unit(state, id)),
            state.unit_defence(unit(state, id)),
        )
    };
    assert_eq!(stats(&state, faith), (4, 4));
    assert_eq!(stats(&state, angel), (2, 2));
    assert!(
        !state
            .unit_keywords(unit(&state, angel))
            .has(Keywords::AIRBORNE)
    );

    act(
        &mut state,
        Action::ActivateAbility {
            source_id: avatar,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(angel) },
        },
    );
    assert_eq!(stats(&state, faith), (6, 6));
    assert_eq!(stats(&state, angel), (3, 3));
    assert!(
        state
            .unit_keywords(unit(&state, angel))
            .has(Keywords::AIRBORNE)
    );

    let mut silenced = state.clone();
    let slot = silenced.unit_index(angel).unwrap();
    silenced.units[slot].silenced = true;
    assert_eq!(stats(&silenced, angel), (2, 2));
    assert_eq!(stats(&silenced, faith), (6, 6));

    for (first_strike, expected_damage) in [(false, 3), (true, 2)] {
        let mut combat = state.clone();
        let defender = minion(&mut combat, "White Knight", 1, 7);
        if first_strike {
            equip(&mut combat, defender, "Lance");
        }
        let slot = combat.unit_index(angel).unwrap();
        combat.units[slot].entered_turn = 1;
        act(
            &mut combat,
            Action::AttackUnit {
                attacker_id: angel,
                target_id: defender,
            },
        );
        assert!(!unit(&combat, angel).ward);
        assert_eq!(unit(&combat, defender).damage, expected_damage);
    }

    state.players[0].hand.push(card("Zap!"));
    act(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: avatar,
            target_sq: Some(7),
            target_unit: Some(angel),
        },
    );
    assert_eq!(stats(&state, faith), (4, 4));
    assert_eq!(stats(&state, angel), (2, 2));
    assert!(
        !state
            .unit_keywords(unit(&state, angel))
            .has(Keywords::AIRBORNE)
    );

    state.players[0].hand.push(card("Holy Nova"));
    act(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: avatar,
            target_sq: Some(6),
            target_unit: None,
        },
    );
    assert!(!state.sites[6].as_ref().unwrap().ward);
    assert!(state.sites[18].as_ref().unwrap().ward);
    assert_eq!(stats(&state, faith), (2, 2));
}

#[test]
fn power_control_matches_lean_before_and_after_bonus_removal() {
    let cases = include_str!("../verification/fixtures/power-control.txt");
    assert_eq!(cases.lines().count(), 54);
    for line in cases.lines() {
        let mut fields = line.split_whitespace().map(|x| x.parse::<u8>().unwrap());
        let [owner, piper, left, right, controller, power] =
            std::array::from_fn(|_| fields.next().unwrap());
        assert!(fields.next().is_none());
        for piper_first in [true, false] {
            let mut s = realm();
            let id = minion(&mut s, "Skeleton", owner, 7);
            let mut banners = Vec::new();
            for early in [true, false] {
                if early == piper_first {
                    if piper < 2 {
                        minion(&mut s, "Pied Piper of Hameln", piper, 4);
                    }
                } else {
                    for (seat, count) in [(0, left), (1, right)] {
                        for _ in 0..count {
                            banners.push(minion(&mut s, "House Arn Bannerman", seat, 6));
                        }
                    }
                }
                check_state_based(&mut s);
            }
            let observe = |s: &GameState| {
                let u = unit(s, id);
                (u.owner, u.controller, s.unit_attack(u))
            };
            for _ in 0..3 {
                assert_eq!(
                    observe(&s),
                    (owner, controller, i16::from(power)),
                    "{line}, early Piper {piper_first}"
                );
                check_state_based(&mut s);
            }
            for banner in banners {
                s.remove_unit(s.unit_index(banner).unwrap());
                check_state_based(&mut s);
            }
            let restored = if piper < 2 { piper } else { owner };
            assert_eq!(observe(&s), (owner, restored, 1), "removed bonuses: {line}");
        }
    }
}

#[test]
fn conditional_control_uses_current_silence_and_timestamp_after_compaction() {
    let mut state = realm();
    let skeleton = minion(&mut state, "Skeleton", 1, 7);
    minion(&mut state, "Pied Piper of Hameln", 0, 4);
    minion(&mut state, "Pied Piper of Hameln", 1, 19);
    let silence = minion(&mut state, "Sisters of Silence", 1, 10);
    let newest = minion(&mut state, "Pied Piper of Hameln", 0, 11);

    // Three printed sources, but the newest is currently silenced.
    check_state_based(&mut state);
    assert!(unit(&state, newest).silenced);
    assert_eq!(unit(&state, skeleton).controller, 1);

    // Removing the silencer also moves the newest source into its slot.
    state.remove_unit(state.unit_index(silence).unwrap());
    check_state_based(&mut state);
    assert!(!unit(&state, newest).silenced);
    assert_eq!(unit(&state, skeleton).controller, 0);
    assert_eq!(unit(&state, skeleton).owner, 1);
}

#[test]
fn restoring_ownership_does_not_make_conditional_control_permanent() {
    let mut state = realm();
    let skeleton = minion(&mut state, "Skeleton", 1, 7);
    let piper = minion(&mut state, "Pied Piper of Hameln", 0, 4);
    assert_eq!(unit(&state, skeleton).controller, 0);
    let king = minion(&mut state, "King Arthur", 1, 19);
    for _ in 0..3 {
        check_state_based(&mut state);
        assert_eq!(unit(&state, skeleton).controller, 1);
    }
    for order in [[piper, king], [king, piper]] {
        let mut branch = state.clone();
        for id in order {
            branch.remove_unit(branch.unit_index(id).unwrap());
            check_state_based(&mut branch);
            let expected = if id == king && branch.unit_index(piper).is_some() { 0 } else { 1 };
            assert_eq!(unit(&branch, skeleton).controller, expected);
            assert_eq!(unit(&branch, skeleton).owner, 1);
        }
    }
}

#[test]
fn power_control_matches_lean_for_every_source_removal_order() {
    fn visit(
        state: &GameState,
        target: u16,
        ids: &[u16; 5],
        live: usize,
        row: &[u8],
    ) -> usize {
        let u = unit(state, target);
        let offset = 2 + 2 * live;
        assert_eq!(
            (u.owner, u.controller, state.unit_attack(u)),
            (row[0], row[offset], i16::from(row[offset + 1])),
            "owner {}, Piper seats {:03b}, live sources {live:05b}",
            row[0], row[1]
        );
        let mut visits = 1;
        for (slot, &id) in ids.iter().enumerate() {
            if live & (1 << slot) == 0 {
                continue;
            }
            let mut branch = state.clone();
            branch.remove_unit(branch.unit_index(id).unwrap());
            check_state_based(&mut branch);
            visits += visit(&branch, target, ids, live ^ (1 << slot), row);
        }
        visits
    }

    let cases = include_str!("../verification/fixtures/power-removal.txt");
    assert_eq!(cases.lines().count(), 16);
    for (index, line) in cases.lines().enumerate() {
        let row: Vec<u8> = line.split_whitespace().map(|x| x.parse().unwrap()).collect();
        assert_eq!(row.len(), 2 + 32 * 2);
        assert_eq!(&row[..2], &[(index / 8) as u8, (index % 8) as u8]);
        let mut state = realm();
        let target = minion(&mut state, "Skeleton", row[0], 7);
        let ids = std::array::from_fn(|slot| {
            if slot < 3 {
                minion(&mut state, "Pied Piper of Hameln", (row[1] >> slot) & 1, 4)
            } else {
                minion(&mut state, "House Arn Bannerman", (slot - 3) as u8, 6)
            }
        });
        check_state_based(&mut state);
        // All prefixes of the 120 permutations, including the initial board.
        assert_eq!(visit(&state, target, &ids, 31, &row), 326);
    }
}

#[test]
fn boneyard_pipers_apply_active_first_after_power_in_both_seats() {
    for active in [0, 1] {
        let mut s = realm();
        s.active_player = active;
        for site in s.sites.iter_mut().flatten() {
            site.controller = active;
        }
        let other = 1 - active;
        let target = minion(&mut s, "Skeleton", active, 7);
        minion(&mut s, "House Arn Bannerman", other, 6);
        let piper = card("Pied Piper of Hameln");
        for seat in &mut s.players {
            seat.cemetery.push(piper);
        }
        let sq = if active == 0 { 3 } else { 16 };
        s.sites[sq as usize] = None;
        s.players[active as usize].hand.push(card("Boneyard"));
        apply_action_without_hooks(&mut s, active, Action::AvatarPlaySite { hand_idx: 0, sq }).unwrap();
        for player in [other, active] {
            let pick = Action::ChoosePlacement {
                placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
            };
            apply_action_without_hooks(&mut s, player, pick).unwrap();
        }
        assert_eq!(s.units.iter().filter(|u| u.card == piper).count(), 2);
        for _ in 0..2 {
            check_state_based(&mut s);
            let u = unit(&s, target);
            assert_eq!((u.owner, u.controller, s.unit_attack(u)), (active, other, 1));
        }
        let newer = s.units.iter().find(|u| u.card == piper && u.owner == other).unwrap().id;
        s.remove_unit(s.unit_index(newer).unwrap());
        check_state_based(&mut s);
        assert_eq!(unit(&s, target).controller, active);
    }
}

#[test]
fn printed_movement_extends_legal_paths_until_silenced() {
    use sorcery_engine::grid::Loc;
    use sorcery_engine::movement::MovePath;

    for (name, range) in [
        ("Adtonitum", 2),
        ("Fine Courser", 2),
        ("Rimland Nomads", 2),
        ("Barging Barghest", 2),
        ("Ravenous Werewolf", 2),
        ("Snallygaster", 2),
        ("Cloud Spirit", 3),
    ] {
        let mut state = realm();
        let id = minion(&mut state, name, 0, 5);
        let slot = state.unit_index(id).unwrap();
        state.units[slot].entered_turn = 1;
        let steps = [6, 7, 8].map(|sq| Loc {
            sq,
            region: Region::Surface,
        });
        let path = &steps[..range as usize];
        let moves = [
            Action::MoveUnit {
                unit_id: id,
                dest: *path.last().unwrap(),
            },
            Action::MoveByPath {
                unit_id: id,
                path: MovePath::from_steps(path).unwrap(),
                attack: None,
            },
        ];
        assert_eq!(state.movement_range(unit(&state, id)), range, "{name}");
        let offers = state.actions(Player::P0);
        let action = moves.into_iter().find(|a| offers.contains(a)).expect(name);
        let mut moved = state.clone();
        moved.apply(Player::P0, action).unwrap();
        assert_eq!(unit(&moved, id).sq, 5 + range, "{name}");

        state.units[slot].silenced = true;
        assert_eq!(state.movement_range(unit(&state, id)), 1, "{name}");
        let offers = state.actions(Player::P0);
        for action in moves {
            assert!(!offers.contains(&action), "{name}");
        }
        // Codex, Path. A destination request must be reachable. In an
        // explicit declaration the first step succeeds before the second
        // encounters the missing Movement bonus.
        assert!(state.apply(Player::P0, moves[0]).is_err(), "{name}");
        assert_eq!(unit(&state, id).sq, 5, "{name}");
        assert!(!unit(&state, id).tapped, "{name}");
        let first = MovePath::from_steps(&steps[..1]).unwrap();
        assert!(state.route_extensions(id, first).is_empty(), "{name}");
        let host = sorcery_engine::session::Session::from_study_state(state.clone());
        let request = host.decision(0.try_into().unwrap()).unwrap();
        assert!(request.route_choice(id, MovePath::from_steps(path).unwrap()).is_none(), "{name}");
        state.apply(Player::P0, moves[1]).unwrap();
        assert_eq!(unit(&state, id).sq, 6, "{name}");
        assert!(unit(&state, id).tapped, "{name}");
    }
}

#[test]
fn adjacent_support_uses_the_pre_piper_controller_on_every_refresh() {
    for seat in [0, 1] {
        let mut s = realm();
        let ally = minion(&mut s, "Skeleton", seat, 7);
        let revenant = minion(&mut s, "Profane Revenant", seat, 6);
        let piper = minion(&mut s, "Pied Piper of Hameln", 1 - seat, 18);
        for _ in 0..3 {
            check_state_based(&mut s);
            assert_eq!(unit(&s, ally).controller, 1 - seat);
            assert_eq!(unit(&s, revenant).controller, seat);
            assert_eq!(s.unit_power(unit(&s, revenant)), 3);
        }
        s.remove_unit(s.unit_index(piper).unwrap());
        assert_eq!(unit(&s, ally).controller, seat);
        s.remove_unit(s.unit_index(ally).unwrap());
        assert_eq!(s.unit_power(unit(&s, revenant)), 0);
    }
}

// October 2026, Silence Is Still Golden. A printed mark is granted only at entry.
#[test]
fn silence_at_entry_prevents_marks_and_lances_but_preserves_existing_ones() {
    for name in ["Holy Warrior", "Arctic Fox", "Blue Knight", "Thankless Squire"] {
        for first in [false, true] {
            let mut s = realm();
            let mut source = None;
            if first {
                source = Some(minion(&mut s, "Sisters of Silence", 1, 7));
            }
            let id = minion(&mut s, name, 0, 6);
            let source = source.unwrap_or_else(|| minion(&mut s, "Sisters of Silence", 1, 7));
            assert!(unit(&s, id).silenced, "{name}");
            for after_departure in [false, true] {
                if after_departure {
                    sorcery_engine::effects::banish_minion(&mut s, source, false);
                    check_state_based(&mut s);
                    assert!(!unit(&s, id).silenced);
                }
                let u = unit(&s, id);
                assert_eq!(u.ward, !first && name == "Holy Warrior", "{name}, first={first}");
                assert_eq!(u.stealth, !first && name == "Arctic Fox", "{name}, first={first}");
                let lances = s.artifacts.iter().filter(|a| a.carried_by == Some(id) && a.card == card("Lance")).count();
                let expected = match name { "Blue Knight" => 1, "Thankless Squire" => 3, _ => 0 };
                assert_eq!(lances, if first { 0 } else { expected }, "{name}, first={first}");
            }
        }
    }
}

#[test]
fn protected_units_cross_site_restrictions_and_cannot_be_targeted_by_rivers() {
    use sorcery_engine::engine::SiteTarget;
    use sorcery_engine::grid::Loc;

    for grant in [None, Some("Key to the City"), Some("Highgate Guide")] {
        let mut s = realm();
        s.sites[6] = Some(Site::played(card("Gnome Hollows"), 1, 6));
        s.sites[7] = Some(Site::played(card("Spring River"), 0, 7));
        s.sites[8] = Some(Site::played(card("River Rapids"), 0, 8));
        let id = minion(&mut s, "Brown Bears", 0, 7);
        if let Some(name) = grant {
            if name == "Highgate Guide" {
                minion(&mut s, name, 0, 12);
            } else {
                equip(&mut s, id, name);
            }
        }
        s.turn = 5;
        let actions = s.actions(Player::P0);
        let enter = Action::MoveUnit { unit_id: id, dest: Loc { sq: 6, region: Region::Surface } };
        let push = Action::ActivateSite { sq: 8, target: SiteTarget::Move { unit_id: id, dest: 2 } };
        assert_eq!(actions.contains(&enter), grant.is_some(), "{grant:?}");
        assert_eq!(actions.contains(&push), grant.is_none(), "{grant:?}");
        if grant.is_some() {
            s.apply(Player::P0, enter).unwrap();
            assert_eq!(unit(&s, id).sq, 6);
        }
    }
}

#[test]
fn site_protection_does_not_prevent_an_aura_from_disabling_a_mortal() {
    let mut s = realm();
    for sq in [3, 4] {
        s.sites[sq] = Some(Site::played(card("Windmill"), 0, sq as u8));
    }
    let mortal = minion(&mut s, "Foot Soldier", 0, 7);
    minion(&mut s, "Sling Pixies", 0, 7);
    equip(&mut s, mortal, "Key to the City");
    s.gain_mana(0, 5);
    s.players[0].hand.push(card("A Midsummer Night's Dream"));
    s.apply(Player::P0, Action::CastAura { hand_idx: 0, anchor_sq: 7 }).unwrap();
    assert!(unit(&s, mortal).is_disabled());
}

#[test]
fn protected_minions_count_toward_thin_ice_and_keep_their_equipment() {
    let mut s = realm();
    s.sites[6] = Some(Site::played(card("Thin Ice"), 0, 6));
    s.players[1].atlas.push(card("Valley"));
    let bearer = minion(&mut s, "Bosk Troll", 0, 6);
    let other = minion(&mut s, "Bosk Troll", 0, 6);
    equip(&mut s, bearer, "Key to the City");
    assert!(s.unit_power(unit(&s, other)) < 5);
    s.apply(Player::P0, Action::EndTurn).unwrap();
    assert!(s.unit_index(other).is_none());
    assert_eq!(unit(&s, bearer).region, Region::Surface);
    assert_eq!(s.artifacts[0].carried_by, Some(bearer));
    assert_eq!(s.artifacts[0].region, Region::Surface);
}

#[test]
fn site_protection_prevents_both_parts_of_a_continuous_type_change() {
    let mut s = realm();
    s.sites[6] = Some(Site::played(card("Bower of Bliss"), 0, 6));
    s.players[1].atlas.push(card("Valley"));
    let bearer = minion(&mut s, "Foot Soldier", 0, 6);
    let other = minion(&mut s, "Foot Soldier", 0, 6);
    equip(&mut s, bearer, "Key to the City");
    s.apply(Player::P0, Action::EndTurn).unwrap();
    assert!(unit(&s, other).silenced);
    assert!(!unit(&s, bearer).silenced);
    let view = sorcery_engine::ecs::query::View::new(&s);
    let protected = view.effective_unit(bearer.try_into().unwrap()).unwrap();
    let changed = view.effective_unit(other.try_into().unwrap()).unwrap();
    assert!(protected.matches_tribes(sorcery_engine::tribes::Mortal));
    assert!(changed.matches_tribes(sorcery_engine::tribes::Beast));
}

#[test]
fn site_targeting_checks_protection_and_breaks_ward_before_the_heal() {
    use sorcery_engine::engine::SiteTarget;

    for protected in [false, true] {
        let mut s = realm();
        for sq in [1, 2, 3, 4] {
            s.sites[sq] = Some(Site::played(card("Windmill"), 0, sq as u8));
        }
        s.sites[6] = Some(Site::played(card("The Manor at Daperyll Hill"), 0, 6));
        let id = minion(&mut s, "Brown Bears", 1, 6);
        let index = s.unit_index(id).unwrap();
        s.units[index].ward = true;
        if protected {
            equip(&mut s, id, "Key to the City");
        }
        let avatar = s.unit_index(s.players[0].avatar_unit_id).unwrap();
        s.units[avatar].life = 10;
        let action = Action::ActivateSite { sq: 6, target: SiteTarget::Unit(id) };
        assert_eq!(s.actions(Player::P0).contains(&action), !protected);
        if protected {
            assert!(s.apply(Player::P0, action).is_err());
        } else {
            s.apply(Player::P0, action).unwrap();
        }
        assert_eq!(unit(&s, id).ward, protected);
        assert_eq!(unit(&s, id).damage, 0);
        assert_eq!(s.avatar_of(0).unwrap().life, 10);
        assert!(!s.actions(Player::P0).contains(&action));
    }
}

#[test]
fn damage_to_heal_requires_the_full_hit_on_the_original_target() {
    use sorcery_engine::engine::{DamageRedirect, SiteTarget};
    for (target, redirect, healed) in [
        ("Shellycoat", false, 0),
        ("Queen Guinevere", false, 3),
        ("Queen Guinevere", true, 0),
    ] {
        let mut s = realm();
        for sq in [1, 2, 3, 4] {
            s.sites[sq] = Some(Site::played(card("Windmill"), 0, sq as u8));
        }
        s.sites[6] = Some(Site::played(card("The Manor at Daperyll Hill"), 0, 6));
        let id = minion(&mut s, target, 1, 6);
        let slot = s.unit_index(id).unwrap();
        s.units[slot].power_mod = 5;
        let guard = minion(&mut s, "Royal Bodyguard", 1, 7);
        let avatar = s.unit_index(s.players[0].avatar_unit_id).unwrap();
        s.units[avatar].life = 10;
        let action = Action::ActivateSite { sq: 6, target: SiteTarget::Unit(id) };
        s.apply(Player::P0, action).unwrap();
        if target == "Queen Guinevere" {
            assert_eq!(s.action_player(), 1);
            assert_eq!(s.avatar_of(0).unwrap().life, 10);
            s.apply(Player::P1, Action::ChooseDamageRedirect {
                from: id,
                choice: redirect.then_some(DamageRedirect::Printed { unit_id: guard }),
            }).unwrap();
        }
        assert_eq!(unit(&s, guard).damage, if redirect { 3 } else { 0 });
        let expected = if redirect { 0 } else if target == "Shellycoat" { 2 } else { 3 };
        assert_eq!(unit(&s, id).damage, expected);
        assert_eq!(s.avatar_of(0).unwrap().life, 10 + healed);
        assert!(!s.actions(Player::P0).contains(&action));
    }
}
