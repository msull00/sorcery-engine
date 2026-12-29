use sorcery_engine::engine::HandChoice;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{
    query::{View, validate_world},
};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, SwapTarget, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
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

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn act(state: &mut GameState, action: Action) {
    act_as(state, 0, action);
}

#[track_caller]
fn act_as(state: &mut GameState, player: u8, action: Action) {
    let registry = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, player, &registry).contains(&action),
        "{action:?}"
    );
    apply_action_with::<true, _>(state, player, action, &registry, &mut vec![]).unwrap();
}

fn realm() -> (GameState, u16, u16) {
    realm_with_mount("War Horse")
}

fn realm_with_mount(mount: &str) -> (GameState, u16, u16) {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.turn = 3;
    state.phase = Phase::Main;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 6;
    let horse = summon_token_at(&mut state, mount, 0, 6, Region::Surface).unwrap();
    (state, horse, avatar)
}

fn selection(state: &GameState, unit_id: u16) -> u64 {
    1 << state.unit_index(unit_id).unwrap()
}

fn pickup(unit_id: u16, units: u64, artifacts: u16) -> Action {
    Action::PickUpCargo {
        unit_id,
        artifacts,
        units,
    }
}

#[test]
fn war_horse_picks_up_either_friendly_unit_including_the_avatar_with_capacity_one() {
    let registry = StaticScriptRegistry::build();
    let (mut state, horse, avatar) = realm();
    let friend = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let relic = state.alloc_id();
    state.artifacts.push(Artifact {
        id: relic,
        card: card("Bull Whip"),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    let ride = selection(&state, avatar);
    let friendly = selection(&state, friend);
    let choices = expand_actions_with(&state, 0, &registry);
    assert!(choices.contains(&pickup(horse, ride, 1)));
    assert!(choices.contains(&pickup(horse, friendly, 0)));
    let before = format!("{state:?}");
    for forbidden in [
        pickup(horse, ride | friendly, 0),
        pickup(horse, selection(&state, enemy), 0),
    ] {
        assert!(!choices.contains(&forbidden));
        assert!(
            apply_action_with::<true, _>(&mut state, 0, forbidden, &registry, &mut vec![])
                .is_err()
        );
        assert_eq!(format!("{state:?}"), before);
    }

    act(&mut state, pickup(horse, ride, 1));
    assert_eq!(unit(&state, avatar).carried_by, Some(horse));
    assert_eq!(state.artifacts[0].carried_by, Some(horse));
    // A later turn permits another Pick Up, but the passenger slot is occupied.
    for player in &mut state.players {
        player.spellbook.push(card("Zap!"));
    }
    let draw = Action::DrawChoice {
        deck: DeckChoice::Spellbook,
    };
    act(&mut state, Action::EndTurn);
    act_as(&mut state, 1, draw);
    act_as(&mut state, 1, Action::EndTurn);
    act(&mut state, draw);
    let replacement = pickup(horse, friendly, 0);
    assert!(!expand_actions_with(&state, 0, &registry).contains(&replacement));
    let before = format!("{state:?}");
    assert!(
        apply_action_with::<true, _>(&mut state, 0, replacement, &registry, &mut vec![])
            .is_err()
    );
    assert_eq!(format!("{state:?}"), before);
    let mut released = state.clone();
    act(
        &mut released,
        Action::DropCargo {
            unit_id: horse,
            artifacts: 1,
            units: ride,
        },
    );
    assert_eq!(unit(&released, avatar).carried_by, None);
    assert_eq!(released.artifacts[0].carried_by, None);

    let slot = state.unit_index(horse).unwrap();
    state.units[slot].silenced = true;
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(unit(&state, avatar).carried_by, None);
    assert_eq!(state.artifacts[0].carried_by, Some(horse));
}

#[test]
fn fine_courser_uses_the_same_printed_single_ally_rule() {
    let registry = StaticScriptRegistry::build();
    let (mut state, horse, avatar) = realm_with_mount("Fine Courser");
    let friend = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let ride = selection(&state, avatar);
    let friendly = selection(&state, friend);
    let choices = expand_actions_with(&state, 0, &registry);
    assert!(choices.contains(&pickup(horse, friendly, 0)));
    assert!(!choices.contains(&pickup(horse, ride | friendly, 0)));
    act(&mut state, pickup(horse, ride, 0));
    assert_eq!(unit(&state, avatar).carried_by, Some(horse));
}

#[test]
fn troll_bridge_ignores_a_mounted_pair_then_strikes_a_lone_entrant() {
    let (mut state, horse, avatar) = realm();
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 1, 7));
    let ride = selection(&state, avatar);
    act(&mut state, pickup(horse, ride, 0));
    act(&mut state, Action::MoveUnit { unit_id: horse, dest: surface(7) });
    assert_eq!(unit(&state, avatar).sq, 7);
    act(&mut state, Action::ChooseMoveAttack { attacker_id: horse, target: None });
    let lone = summon_token_at(&mut state, "Foot Soldier", 0, 8, Region::Surface).unwrap();
    let slot = state.unit_index(lone).unwrap();
    state.units[slot].entered_turn = 1;
    act(&mut state, Action::MoveUnit { unit_id: lone, dest: surface(7) });
    act(&mut state, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert!(state.unit_index(lone).is_none());
    assert_eq!(unit(&state, horse).damage, 0);
    assert_eq!(unit(&state, avatar).life, 20);
}

#[test]
fn troll_bridge_counts_a_blinking_mount_and_rider_together() {
    let (mut state, horse, avatar) = realm();
    state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 1, 7));
    state.gain_mana(0, 2);
    state.players[0].hand.push(card("Blink"));
    state.players[0].spellbook.push(card("Bone Spear"));
    let ride = selection(&state, avatar);
    act(&mut state, pickup(horse, ride, 0));
    act(&mut state, Action::CastMagic {
        hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: None,
    });
    act(&mut state, Action::Teleport { unit_id: horse, dest: surface(7) });
    assert_eq!(unit(&state, avatar).sq, 7);
    act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert!(!state.has_pending_response());
}

#[test]
fn troll_bridge_counts_a_walking_avatar_as_a_unit() {
    let (mut state, _, avatar) = realm();
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 1, 7));
    let life = unit(&state, avatar).life;
    act(&mut state, Action::MoveUnit { unit_id: avatar, dest: surface(7) });
    act(&mut state, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert_eq!(unit(&state, avatar).life, life - 3);
}

#[test]
fn charged_war_horse_delivers_its_avatar_to_a_vault_stop() {
    let (mut state, horse, avatar) = realm();
    state.sites[7] = Some(Site::played(card("Vaults of Zul"), 0, 7));
    state.players[0].spellbook.extend([card("Bone Spear"); 4]);
    let ride = selection(&state, avatar);
    act(&mut state, pickup(horse, ride, 0));
    act(
        &mut state,
        Action::MoveUnit {
            unit_id: horse,
            dest: surface(7),
        },
    );
    assert_eq!(
        (unit(&state, avatar).sq, unit(&state, avatar).carried_by),
        (7, Some(horse))
    );
    assert!(state.sites[7].unwrap().vault_claimed);
    act(&mut state, Action::DeclareDrawSplit { sites: 0 });
    for _ in 0..3 {
        act(
            &mut state,
            Action::DrawChoice {
                deck: DeckChoice::Spellbook,
            },
        );
    }
    assert_eq!(state.players[0].hand.as_slice(), &[card("Bone Spear"); 3]);
    assert!(!state.has_pending_response());
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn blink_waits_for_the_carried_avatars_vault_stop_before_its_own_draw() {
    let registry = StaticScriptRegistry::build();
    let (mut state, horse, avatar) = realm();
    state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    state.sites[7] = Some(Site::played(card("Vaults of Zul"), 0, 7));
    state.gain_mana(0, 2);
    state.players[0].hand.push(card("Blink"));
    state.players[0].spellbook.extend([card("Bone Spear"); 4]);
    let rider = selection(&state, avatar);
    act(&mut state, pickup(horse, rider, 0));
    act(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: avatar,
            target_sq: None,
            target_unit: None,
        },
    );
    act(
        &mut state,
        Action::Teleport {
            unit_id: horse,
            dest: surface(7),
        },
    );
    assert_eq!(
        (unit(&state, avatar).sq, unit(&state, avatar).carried_by),
        (7, Some(horse))
    );
    assert!(state.sites[7].unwrap().vault_claimed);
    let blink_draw = Action::DrawChoice {
        deck: DeckChoice::Spellbook,
    };
    assert!(!expand_actions_with(&state, 0, &registry).contains(&blink_draw));
    act(&mut state, Action::DeclareDrawSplit { sites: 0 });
    for _ in 0..3 {
        act(
            &mut state,
            Action::DrawChoice {
                deck: DeckChoice::Spellbook,
            },
        );
    }
    assert_eq!(state.players[0].hand.len(), 3);
    act(&mut state, blink_draw);
    assert_eq!(state.players[0].hand.as_slice(), &[card("Bone Spear"); 4]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Blink")]);
    assert!(!state.has_pending_response());
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn war_horse_cannot_carry_an_avatar_off_the_surface() {
    let (mut state, horse, avatar) = realm();
    let slot = state.unit_index(horse).unwrap();
    state.units[slot].extra_keywords = Keywords(Keywords::BURROWING | Keywords::VOIDWALK);
    state.sites[7] = None;
    let minion = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let mut ordinary_rider = state.clone();
    let cargo = selection(&ordinary_rider, minion);
    act(&mut ordinary_rider, pickup(horse, cargo, 0));
    let void = Loc {
        sq: 7,
        region: Region::Void,
    };
    act(
        &mut ordinary_rider,
        Action::MoveUnit {
            unit_id: horse,
            dest: void,
        },
    );
    let rider = unit(&ordinary_rider, minion);
    assert_eq!(
        (rider.sq, rider.region, rider.carried_by),
        (7, Region::Void, Some(horse))
    );
    assert!(ordinary_rider.unit_keywords(rider).has(Keywords::VOIDWALK));

    let ride = selection(&state, avatar);
    act(&mut state, pickup(horse, ride, 0));
    for dest in [
        Loc {
            sq: 6,
            region: Region::Underground,
        },
        Loc {
            sq: 7,
            region: Region::Void,
        },
    ] {
        let mut branch = state.clone();
        act(
            &mut branch,
            Action::MoveUnit {
                unit_id: horse,
                dest,
            },
        );
        assert_eq!(
            (unit(&branch, horse).sq, unit(&branch, horse).region),
            (dest.sq, dest.region)
        );
        assert_eq!(
            (
                unit(&branch, avatar).sq,
                unit(&branch, avatar).region,
                unit(&branch, avatar).carried_by
            ),
            (6, Region::Surface, None)
        );
        assert!(validate_world(View::new(&branch)).is_ok());
    }
}

#[test]
fn swap_transfers_the_war_horses_single_cargo_slot_atomically() {
    let (mut state, horse, _) = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
    state.gain_mana(0, 3);
    let incoming =
        summon_token_at(&mut state, "Field Laborers", 0, 8, Region::Surface).unwrap();
    let outgoing = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let passenger = selection(&state, outgoing);
    act(&mut state, pickup(horse, passenger, 0));
    state.players[0].hand.push(card("Swap"));
    let caster_id = state.players[0].avatar_unit_id;
    let target = |unit_id, sq| SwapTarget::Minion {
        unit_id,
        at: surface(sq),
        placement: None,
    };
    act(
        &mut state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Swap {
                first: target(incoming, 8),
                second: target(outgoing, 6),
            },
        },
    );
    assert_eq!(
        (unit(&state, incoming).sq, unit(&state, incoming).carried_by),
        (6, Some(horse))
    );
    assert_eq!(
        (unit(&state, outgoing).sq, unit(&state, outgoing).carried_by),
        (8, None)
    );
    assert!(validate_world(View::new(&state)).is_ok());
}

#[test]
fn displace_waits_for_a_carried_avatars_vault_draw_and_transfers_once() {
    let (mut s, horse, avatar) = realm();
    for sq in [0, 1] {
        s.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    s.sites[12] = Some(Site::played(card("Vaults of Zul"), 0, 12));
    let rider = selection(&s, avatar);
    s.players[0].hand.push(card("Displace"));
    s.players[0].spellbook.extend([card("Bone Spear"); 3]);
    act(&mut s, pickup(horse, rider, 0));
    act(&mut s, Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: avatar,
        target: CastTarget::Displace(sorcery_engine::engine::DisplaceTarget::Minion {
            unit_id: horse, at: surface(6),
        }),
    });
    act(&mut s, Action::ChooseDestination { dest: surface(12) });
    assert_eq!(unit(&s, avatar).sq, 12);
    assert!(s.sites[12].unwrap().vault_claimed);
    act(&mut s, Action::DeclareDrawSplit { sites: 0 });
    for _ in 0..3 {
        assert!(s.players[0].cemetery.is_empty());
        act(&mut s, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
    assert_eq!(s.players[0].hand.as_slice(), [card("Bone Spear"); 3]);
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Displace")]);
    assert!(!s.has_pending_response());
    assert!(validate_world(View::new(&s)).is_ok());
}

// FAQ: "What happens when the Megamoeba gets carried? It occupied all the locations it was carried through."
#[test]
fn a_carried_megamoeba_occupies_every_location_it_is_carried_through() {
    for silenced in [false, true] {
        let (mut state, horse, _) = realm();
        let horse_at = unit(&state, horse).sq;
        let amoeba = summon_token_at(&mut state, "Megamoeba", 0, horse_at, Region::Surface).unwrap();
        // It grows away and keeps a part under the Horse.
        let away = if horse_at % 5 == 0 { horse_at + 1 } else { horse_at - 1 };
        sorcery_engine::effects::move_unit_to(&mut state, amoeba, away, Region::Surface);
        for index in 0..state.units.len() {
            if state.units[index].carried_by == Some(horse) { state.units[index].carried_by = None; }
        }
        let slot = state.unit_index(amoeba).unwrap();
        state.units[slot].carried_by = Some(horse);
        state.units[slot].silenced = silenced;
        validate_world(View::new(&state)).unwrap();
        for to in [horse_at + 5, horse_at + 10] {
            sorcery_engine::effects::move_unit_to(&mut state, horse, to, Region::Surface);
            validate_world(View::new(&state)).unwrap();
            let rider = unit(&state, amoeba);
            assert!(sorcery_engine::ecs::geometry::occupies(&state, rider, surface(to)));
            if !silenced {
                assert_eq!((rider.sq, rider.carried_by), (to, Some(horse)));
                assert!(sorcery_engine::ecs::geometry::occupies(&state, rider, surface(horse_at)));
                assert!(sorcery_engine::ecs::geometry::occupies(&state, rider, surface(away)));
            }
        }
    }
}
