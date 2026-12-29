use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, Thresholds, card_by_name};
use sorcery_engine::effects::{deal_damage_to_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Bosk Troll"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        let name = if sq < 2 {
            "Spire"
        } else if sq < 4 {
            "Pond"
        } else {
            "Valley"
        };
        let owner = if sq < 10 { 0 } else { 1 };
        state.sites[sq as usize] = Some(Site::played(card(name), owner, sq));
    }
    for (player, sq) in [(0usize, 0u8), (1, 19)] {
        let idx = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[idx].sq = sq;
    }
    check_state_based(&mut state);
    state
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    let offers = expand_actions_with(state, player, registry);
    assert!(offers.contains(&action), "{action:?} not in {offers:?}");
    apply_action_with::<true, _>(state, player, action, registry, &mut Vec::new()).unwrap();
}

fn place_aura(state: &mut GameState, registry: &StaticScriptRegistry, name: &str, owner: u8, anchor_sq: u8) -> u16 {
    let prev_active = state.active_player;
    state.active_player = owner;
    state.gain_mana(owner, 20);
    let saved_hand = std::mem::take(&mut state.players[owner as usize].hand);
    state.players[owner as usize].hand = vec![card(name)];
    // Temporarily ensure thresholds are met by granting sites if needed, or use CastAura directly.
    act(
        state,
        registry,
        owner,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq,
        },
    );
    state.players[owner as usize].hand = saved_hand;
    state.active_player = prev_active;
    state.auras.last().unwrap().id
}

fn pass_to_player_main(state: &mut GameState, registry: &StaticScriptRegistry) {
    act(state, registry, state.active_player, Action::EndTurn);
    act(
        state,
        registry,
        state.active_player,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
}

#[test]
fn crusade_jihad_eclipse_and_summoning_sphere_grant_summon_sites_and_power() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pristine Paradise"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pristine Paradise"), 0, 2));
    state.sites[3] = Some(Site::played(card("Pristine Paradise"), 0, 3));
    state.sites[10] = Some(Site::played(card("Steppe"), 1, 10));
    state.sites[11] = Some(Site::played(card("Active Volcano"), 1, 11));
    state.gain_mana(0, 20);

    // Crusade on anchor 10 (covers 10, 11, 15, 16): allows summoning Earth minion on sq 10 and gives +1 power.
    place_aura(&mut state, &registry, "Crusade", 0, 10);
    state.players[0].hand = vec![card("Bosk Troll")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 10,
            region: Region::Surface,
        },
    );
    let troll = state.units.last().unwrap();
    assert_eq!(state.unit_attack(troll), card("Bosk Troll").def().attack.unwrap() as i16 + 1);

    // Jihad on anchor 10 (covers 10, 11, 15, 16): allows summoning Fire minion on sq 11 and gives +1 power.
    place_aura(&mut state, &registry, "Jihad", 0, 10);
    state.players[0].hand = vec![card("Flametongue Newt")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 11,
            region: Region::Surface,
        },
    );
    let newt = state.units.last().unwrap();
    assert_eq!(state.unit_attack(newt), card("Flametongue Newt").def().attack.unwrap() as i16 + 1);

    // Eclipse on anchor 11 (covers 11, 12, 16, 17): allows casting Evil minion on sq 12 and gives +1 power.
    place_aura(&mut state, &registry, "Eclipse", 0, 11);
    state.players[0].hand = vec![card("Vile Imp")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 12,
            region: Region::Surface,
        },
    );
    // Vile Imp's Genesis may deal damage; this scenario declines it.
    if state.has_pending_response() {
        act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: None });
    }
    let vile = state.units.iter().find(|u| u.card == card("Vile Imp")).unwrap();
    assert_eq!(state.unit_attack(vile), card("Vile Imp").def().attack.unwrap() as i16 + 1);

    // Summoning Sphere on anchor 12 (covers 12, 13, 17, 18): allows summoning any minion on sq 13.
    place_aura(&mut state, &registry, "Summoning Sphere", 0, 12);
    state.players[0].hand = vec![card("Cloud Spirit")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 13,
            region: Region::Surface,
        },
    );
    assert!(state.units.iter().any(|u| u.card == card("Cloud Spirit") && u.sq == 13));
}

#[test]
fn acid_rain_suppresses_printed_site_grants_until_dispelled_and_spares_bedrock() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in [6, 8] {
        state.sites[sq] = Some(Site::played(card("Standing Stones"), 1, sq as u8));
    }
    state.sites[7] = Some(Site::played(card("Bedrock"), 1, 7));
    state.sites[11] = Some(Site::played(card("Fields of Phyxis"), 0, 11));
    let [inside, outside] =
        [6, 8].map(|sq| summon_token_at(&mut state, "Bosk Troll", 0, sq, Region::Surface).unwrap());
    let caster = |s: &GameState, id| {
        s.unit_keywords(&s.units[s.unit_index(id).unwrap()])
            .has(Keywords::SPELLCASTER)
    };
    assert!(caster(&state, inside));
    assert!(state.site_is_silenced(16));
    place_aura(&mut state, &registry, "Acid Rain", 0, 6);
    assert!(!caster(&state, inside));
    assert!(caster(&state, outside));
    assert!(state.site_is_silenced(6));
    assert!(!state.site_is_silenced(7));
    assert!(!state.site_is_silenced(16));

    state.players[0].hand = vec![card("Dispel")];
    let caster_id = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        0,
        Action::CastMagic {
            caster_id,
            hand_idx: 0,
            target_sq: Some(6),
            target_unit: None,
        },
    );
    assert!(caster(&state, inside));
    assert!(state.site_is_silenced(16));
    assert!(!state.site_is_silenced(6));
}

#[test]
fn man_made_ice_age_disables_surface_minions_and_artifacts() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[10] = Some(Site::played(card("Pond"), 1, 10));
    state.sites[11] = Some(Site::played(card("Pond"), 1, 11));
    state.sites[12] = Some(Site::played(card("Pond"), 1, 12));
    let surface_id = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let burrowed_id = summon_token_at(&mut state, "Sand Worm", 0, 6, Region::Underground).unwrap();
    let sword_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: sword_id,
        card: card("Sword and Shield"),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: Some(surface_id),
        tapped: false,
        facing: 0,
    });
    place_aura(&mut state, &registry, "Man-made Ice Age", 1, 6);

    let surface_unit = &state.units[state.unit_index(surface_id).unwrap()];
    let burrowed_unit = &state.units[state.unit_index(burrowed_id).unwrap()];
    assert!(surface_unit.is_disabled());
    assert!(!burrowed_unit.is_disabled());
    // Sword and Shield on surface is also disabled, so no +2 power.
    assert_eq!(
        state.unit_attack(surface_unit),
        card("Bosk Troll").def().attack.unwrap() as i16
    );
}

#[test]
fn midsummer_nights_dream_disables_mortals_buffs_faeries_and_dispels_without_faeries() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    // The avatar occupies square zero, so use an unconditional affinity source.
    state.sites[0] = Some(Site::played(card("Wedding Hall"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    let mortal_id = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let faerie_id = summon_token_at(&mut state, "Tooth Faeries", 0, 6, Region::Surface).unwrap();
    let aura_id = place_aura(&mut state, &registry, "A Midsummer Night's Dream", 0, 6);

    let mortal = &state.units[state.unit_index(mortal_id).unwrap()];
    let faerie = &state.units[state.unit_index(faerie_id).unwrap()];
    assert!(mortal.is_disabled());
    assert_eq!(
        state.unit_attack(faerie),
        card("Tooth Faeries").def().attack.unwrap() as i16 + 1
    );

    // Removing the only Faerie dispels A Midsummer Night's Dream on SBA.
    deal_damage_to_unit_id(&mut state, faerie_id, 10);
    check_state_based(&mut state);
    assert!(state.auras.iter().all(|a| a.id != aura_id));
    let mortal = &state.units[state.unit_index(mortal_id).unwrap()];
    assert!(!mortal.is_disabled());
}

#[test]
fn sphere_of_animosity_prevents_avatar_leaving_healing_and_defending() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let av0 = state.players[0].avatar_unit_id;
    let idx0 = state.unit_index(av0).unwrap();
    state.units[idx0].sq = 6;
    state.units[idx0].life = 10;
    state.units[idx0].entered_turn = 1;

    state.sites[10] = Some(Site::played(card("Spire"), 1, 10));
    state.sites[11] = Some(Site::played(card("Spire"), 1, 11));
    // Place Sphere of Animosity on anchor 6 (covers 6, 7, 11, 12).
    place_aura(&mut state, &registry, "Sphere of Animosity", 1, 6);

    // Avatar can move to sq 7 (inside Sphere), but NOT to sq 5 or sq 1 (outside Sphere).
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&Action::MoveUnit {
        unit_id: av0,
        dest: Loc {
            sq: 7,
            region: Region::Surface
        }
    }));
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: av0,
        dest: Loc {
            sq: 5,
            region: Region::Surface
        }
    }));

    // Healing is blocked while inside Sphere.
    state.players[0].hand = vec![card("Holy Ground")];
    let site_idx = 0u8;
    state.sites[5] = None;
    act(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite {
            hand_idx: site_idx,
            sq: 5,
        },
    );
    assert_eq!(state.avatar_of(0).unwrap().life, 10);

    // Avatar cannot be defended when attacked.
    let attacker = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let defender = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let att_idx = state.unit_index(attacker).unwrap();
    state.units[att_idx].entered_turn = 1;
    let def_idx = state.unit_index(defender).unwrap();
    state.units[def_idx].entered_turn = 1;
    state.active_player = 1;
    act(
        &mut state,
        &registry,
        1,
        Action::MoveUnit {
            unit_id: attacker,
            dest: Loc {
                sq: 6,
                region: Region::Surface,
            },
        },
    );
    act(
        &mut state,
        &registry,
        1,
        Action::ChooseMoveAttack {
            attacker_id: attacker,
            target: Some(sorcery_engine::engine::AttackTarget::Unit(av0)),
        },
    );
    // No defense prompt should be offered; damage applies directly to avatar.
    assert_eq!(state.avatar_of(0).unwrap().life, 10 - card("Bosk Troll").def().attack.unwrap() as i16);
}

#[test]
fn ablaze_and_great_drowning_auras_resolve_at_start_of_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    // Both the avatar and the first aura occupy affinity sources when the next aura is cast.
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Oasis"), 0, sq as u8));
    }
    state.sites[5] = Some(Site::played(card("Pristine Paradise"), 1, 5)); // Unique
    state.sites[6] = Some(Site::played(card("Steppe"), 1, 6)); // Ordinary
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7)); // Ordinary
    state.sites[8] = Some(Site::played(card("Valley"), 1, 8)); // Ordinary
    state.gain_mana(0, 20);

    // Castle's Ablaze! only legal on Elite/Unique (sq 5, not sq 6).
    state.players[0].hand = vec![card("Castle's Ablaze!")];
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&Action::CastAura {
        hand_idx: 0,
        anchor_sq: 5
    }));
    assert!(!offers.contains(&Action::CastAura {
        hand_idx: 0,
        anchor_sq: 6
    }));
    act(
        &mut state,
        &registry,
        0,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 5,
        },
    );

    // Hamlet's Ablaze! only legal on Ordinary/Exceptional (sq 6, not sq 5).
    state.players[0].hand = vec![card("Hamlet's Ablaze!")];
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&Action::CastAura {
        hand_idx: 0,
        anchor_sq: 6
    }));
    assert!(!offers.contains(&Action::CastAura {
        hand_idx: 0,
        anchor_sq: 5
    }));
    act(
        &mut state,
        &registry,
        0,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 6,
        },
    );

    let m5 = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    let m6 = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let m7 = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let m8 = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    place_aura(&mut state, &registry, "Year of the Blaze", 0, 1); // covers 1,2,6,7, clear of Drowning
    place_aura(&mut state, &registry, "The Great Drowning of Men", 0, 3); // covers 3,4,8,9

    // Pass to P1, then back to P0 start of turn.
    pass_to_player_main(&mut state, &registry);
    act(&mut state, &registry, 1, Action::EndTurn);
    // P0 has 4 start-of-turn aura triggers; order them until done.
    while state.active_player == 0 && state.phase == Phase::Start {
        let offers = expand_actions_with(&state, 0, &registry);
        if let Some(order) = offers
            .iter()
            .find(|a| matches!(a, Action::OrderStartTrigger { .. } | Action::OrderStartAuraTrigger { .. }))
        {
            act(&mut state, &registry, 0, *order);
        } else {
            break;
        }
    }

    assert!(state.sites[5].unwrap().is_rubble);
    assert!(state.sites[6].unwrap().is_rubble);
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(state.sites[8].unwrap().is_rubble);
    assert!(state.unit_index(m5).is_none());
    assert!(state.unit_index(m6).is_none());
    assert!(state.unit_index(m7).is_none());
    // m8 was submerged by The Great Drowning of Men (and drowned or submerged if it has submerge).
    assert!(state.terrain_masks().water & (1 << 8) != 0);
    let _ = m8;
    assert!(state.auras.is_empty());
}

#[test]
fn cursed_iron_blocks_dropping_and_damages_bearers_at_turn_end() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let bearer_id = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let art_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: art_id,
        card: card("Amulet of Niniane"),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: Some(bearer_id),
        tapped: false,
        facing: 0,
    });
    state.sites[10] = Some(Site::played(card("Steppe"), 1, 10));
    place_aura(&mut state, &registry, "Cursed Iron", 1, 6);

    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.iter().any(|a| matches!(a, Action::Drop { .. } | Action::DropArtifacts { .. })));

    act(&mut state, &registry, 0, Action::EndTurn);
    // Foot Soldier (1 defence) dies from 1 damage dealt by Cursed Iron at end of turn.
    assert!(state.unit_index(bearer_id).is_none());
}

#[test]
fn back_row_and_colour_out_of_space_sites_gate_printed_mana_and_affinity() {
    let mut state = realm();
    // Clear all sites first.
    state.sites = [None; 20];
    // P0 back row is row 0 (sq 0..5). Front row is sq 5..10.
    state.sites[0] = Some(Site::played(card("Caerleon-Upon-Usk"), 0, 0));
    state.sites[5] = Some(Site::played(card("Glastonbury Tor"), 0, 5));
    state.sites[6] = Some(Site::played(card("Tintagel"), 0, 6));
    assert_eq!(state.source_mana(0), 1);
    assert_eq!(
        state.thresholds_of(0),
        Thresholds {
            air: 0,
            earth: 1,
            fire: 1,
            water: 1
        }
    );

    // Move Tintagel to back row (sq 1).
    state.sites[1] = Some(Site::played(card("Tintagel"), 0, 1));
    assert_eq!(state.source_mana(0), 2);

    // The Colour Out of Space at sq 7, surrounded by sites at 2, 6, 8, 12 -> 0 mana/threshold.
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    state.sites[7] = Some(Site::played(card("The Colour Out of Space"), 0, 7));
    state.sites[8] = Some(Site::played(card("Valley"), 0, 8));
    state.sites[12] = Some(Site::played(card("Valley"), 0, 12));
    check_state_based(&mut state);
    // Only Caerleon (1), Tintagel (1), Valley*3 (3) = 5 (Colour gives 0).
    assert_eq!(state.source_mana(0), 5);
    // Flood on Colour Out of Space still grants 1 Water threshold!
    let registry = StaticScriptRegistry::build();
    state.sites[3] = Some(Site::played(card("Pond"), 0, 3));
    place_aura(&mut state, &registry, "Flood", 0, 7);
    assert_eq!(state.thresholds_of(0).water, 6);

    // Remove neighbor sq 12 -> now adjacent to void -> Colour gives 1 mana and AEFW.
    state.sites[12] = None;
    check_state_based(&mut state);
    assert_eq!(state.source_mana(0), 6); // 5 + Pond(1) - 1(Valley) + 1(Colour) = 6
    assert!(state.thresholds_of(0).air >= 2 && state.thresholds_of(0).fire >= 2);
}

#[test]
fn avalon_city_of_plenty_myrrhs_trophy_room_empyrean_scoria_and_tundra() {
    let mut state = realm();
    state.sites = [None; 20];
    // Avalon controlled by P1 gives P0 1 mana and AEFW!
    state.sites[15] = Some(Site::played(card("Avalon"), 1, 15));
    // City of Plenty controlled by P1 (with Avalon providing Water) gives P1 +1 extra mana and P0 +1 mana.
    state.sites[16] = Some(Site::played(card("City of Plenty"), 1, 16));
    // Myrrh's Trophy Room controlled by P0 with 2 Unique minions in P1's cemetery.
    state.sites[0] = Some(Site::played(card("Myrrh's Trophy Room"), 0, 0));
    state.players[1].cemetery.push(card("King of the Realm"));
    state.players[1].cemetery.push(card("Returned King"));
    // The Empyrean at sq 1 with a Ward on sq 2.
    state.sites[1] = Some(Site::played(card("The Empyrean"), 0, 1));
    state.sites[2] = Some(Site::played(card("Blessed Village"), 0, 2));

    check_state_based(&mut state);
    // P0 mana: Avalon(1) + City of Plenty(1) + Myrrh(1 + 2 = 3) + Empyrean(1) + Blessed Village(1) = 7.
    assert_eq!(state.source_mana(0), 7);
    // P1 mana: Avalon(1) + City of Plenty(2) = 3.
    assert_eq!(state.source_mana(1), 3);

    // Scoria & Tundra equalization.
    let mut state2 = realm();
    state2.sites = [None; 20];
    state2.sites[0] = Some(Site::played(card("Active Volcano"), 0, 0)); // F:2
    state2.sites[1] = Some(Site::played(card("Scoria"), 0, 1)); // E = F = 1
    state2.sites[2] = Some(Site::played(card("Pond"), 0, 2)); // W:1
    state2.sites[3] = Some(Site::played(card("Tundra"), 0, 3)); // A = W = 1
    assert_eq!(
        state2.thresholds_of(0),
        Thresholds {
            air: 1,
            earth: 2,
            fire: 2,
            water: 1
        }
    );
}

#[test]
fn standing_stones_consecrated_ground_dome_of_osiros_and_sea_of_ash() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Standing Stones"), 0, 6));
    state.sites[7] = Some(Site::played(card("Consecrated Ground"), 0, 7));
    state.sites[8] = Some(Site::played(card("Dome of Osiros"), 1, 8));

    let bear = summon_token_at(&mut state, "Brown Bears", 0, 6, Region::Surface).unwrap();
    let evil = summon_token_at(&mut state, "Vile Imp", 1, 7, Region::Surface).unwrap();
    let protected = summon_token_at(&mut state, "Foot Soldier", 1, 8, Region::Surface).unwrap();

    check_state_based(&mut state);
    assert!(state.unit_keywords(&state.units[state.unit_index(bear).unwrap()]).has(Keywords::SPELLCASTER));
    assert_eq!(state.unit_attack(&state.units[state.unit_index(evil).unwrap()]), 0);

    // Attacker at sq 8 cannot declare attack on Dome of Osiros or Foot Soldier there.
    let att = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let att_idx = state.unit_index(att).unwrap();
    state.units[att_idx].entered_turn = 1;
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&Action::AttackUnit {
        attacker_id: att,
        target_id: protected
    }));
    assert!(!offers.contains(&Action::AttackSite {
        attacker_id: att,
        sq: 8
    }));

    // Sea of Ash kills subsurface minions nearby.
    state.sites[12] = Some(Site::played(card("Sea of Ash"), 0, 12));
    let worm = summon_token_at(&mut state, "Sand Worm", 1, 13, Region::Underground).unwrap();
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(worm).is_none());
}

#[test]
fn river_of_blood_and_genesis_sites_holy_ground_pillar_of_zeiros_plague_pits() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[5] = Some(Site::played(card("River of Blood"), 1, 5));
    state.sites[6] = None;
    let idx0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[idx0].sq = 7;
    state.units[idx0].life = 10;

    // Holy Ground at sq 6 heals nearby avatar by 3 -> halved by River of Blood to 1.
    state.players[0].hand = vec![card("Holy Ground")];
    act(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite {
            hand_idx: 0,
            sq: 6,
        },
    );
    assert_eq!(state.avatar_of(0).unwrap().life, 11);

    // Pillar of Zeiros banishes all dead minions and heals once for total (3 / 2 = 1).
    let av_idx = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av_idx].tapped = false;
    state.sites[7] = None;
    state.players[0].cemetery = vec![card("Foot Soldier"), card("Bosk Troll")].into();
    state.players[1].cemetery = vec![card("Vile Imp"), card("Magic Missiles")].into();
    state.players[0].hand = vec![card("Pillar of Zeiros")];
    act(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite {
            hand_idx: 0,
            sq: 7,
        },
    );
    assert_eq!(state.avatar_of(0).unwrap().life, 12);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Magic Missiles")]);

    assert_eq!(state.players[0].banished, [card("Foot Soldier"), card("Bosk Troll")]);
    assert_eq!(state.players[1].banished, [card("Vile Imp")]);

    // Plague Pits banishes all cemeteries if 3+ dead minions exist.
    let av_idx = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av_idx].tapped = false;
    state.sites[8] = None;
    state.players[0].cemetery = vec![card("Foot Soldier"), card("Bosk Troll")].into();
    state.players[1].cemetery = vec![card("Vile Imp"), card("Magic Missiles")].into();
    state.players[0].hand = vec![card("Plague Pits")];
    act(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite {
            hand_idx: 0,
            sq: 8,
        },
    );
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(&state.players[0].banished[2..], &[card("Foot Soldier"), card("Bosk Troll")]);
    assert_eq!(&state.players[1].banished[1..], &[card("Vile Imp"), card("Magic Missiles")]);
}

#[test]
fn donnybrook_inn_tournament_grounds_court_of_equity_thin_ice_and_defiler_spire() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[10] = Some(Site::played(card("Donnybrook Inn"), 1, 10));
    state.sites[11] = Some(Site::played(card("Tournament Grounds"), 1, 11));
    state.sites[12] = Some(Site::played(card("Court of Equity"), 1, 12));
    state.sites[6] = Some(Site::played(card("Thin Ice"), 0, 6));
    state.sites[7] = Some(Site::played(card("Defiler Spire"), 0, 7));
    state.gain_mana(0, 20);

    // Donnybrook Inn lets P0 cast Bosk Troll (cost 2) to P1's sq 10 for 1 mana.
    let before_mana = state.available_mana(0);
    state.players[0].hand = vec![card("Bosk Troll")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 10,
            region: Region::Surface,
        },
    );
    assert_eq!(before_mana - state.available_mana(0), 1);

    // Tournament Grounds lets P0 cast Sir Agravaine (Elite, costs +1 from Court of Equity) with 0 threshold.
    let before_mana = state.available_mana(0);
    state.sites[0] = Some(Site::played(card("Steppe"), 0, 0));
    state.sites[1] = Some(Site::played(card("Steppe"), 0, 1));
    state.sites[2] = Some(Site::played(card("Steppe"), 0, 2));
    state.sites[3] = Some(Site::played(card("Steppe"), 0, 3));
    state.players[0].hand = vec![card("Sir Agravaine")];
    let sir_cost = card("Sir Agravaine").def().cost.unwrap() as u16 + 2;
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 11,
            region: Region::Surface,
        },
    );
    assert_eq!(before_mana - state.available_mana(0), sir_cost);

    // Thin Ice (sq 6) with >= 5 power of surface minions, and Defiler Spire with Evil at sq 7.
    let m1 = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let m2 = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let _evil = summon_token_at(&mut state, "Vile Imp", 0, 7, Region::Surface).unwrap();
    let life_before = state.avatar_of(0).unwrap().life;
    act(&mut state, &registry, 0, Action::EndTurn);
    while state.active_player == 0 {
        let offers = expand_actions_with(&state, 0, &registry);
        if let Some(order) = offers.iter().find(|a| matches!(a, Action::OrderEndTrigger { .. })) {
            act(&mut state, &registry, 0, *order);
        } else {
            break;
        }
    }
    assert_eq!(state.avatar_of(0).unwrap().life, life_before - 1);
    assert!(state.unit_index(m1).is_none() && state.unit_index(m2).is_none());
}

#[test]
fn shared_income_tracks_current_controller_and_threshold_in_both_seats() {
    for controller in [0, 1] {
        let other = 1 - controller;
        let mut state = realm();
        state.sites = [None; 20];
        state.sites[7] = Some(Site::played(card("City of Plenty"), controller, 7));
        state.sites[8] = Some(Site::played(card("Pond"), other, 8));
        // The other player's Water cannot enable the shared bonus.
        assert_eq!(state.source_mana(controller), 1);
        assert_eq!(state.source_mana(other), 1);

        state.sites[8] = Some(Site::played(card("Avalon"), other, 8));
        assert_eq!(state.thresholds_of(controller).water, 1);
        assert_eq!(state.source_mana(controller), 3);
        assert_eq!(state.source_mana(other), 2);

        state.sites[8] = Some(Site::played(card("Pond"), other, 8));
        state.sites[7].as_mut().unwrap().controller = other;
        assert_eq!(state.source_mana(controller), 1);
        assert_eq!(state.source_mana(other), 3);
        state.sites[7].as_mut().unwrap().is_rubble = true;
        assert_eq!(state.source_mana(controller), 0);
        assert_eq!(state.source_mana(other), 1);
    }
}

#[test]
fn ablaze_single_site_placement_checks_rarity_rubble_and_void() {
    let registry = StaticScriptRegistry::build();
    let cases = [
        ("Castle's Ablaze!", vec![7u8, 8], vec![5u8, 6, 9, 10, 11]),
        ("Hamlet's Ablaze!", vec![5u8, 6, 9, 10], vec![7u8, 8, 11]),
        ("Rite of Eruption", vec![5u8, 6, 7, 8, 9, 10], vec![11]),
    ];
    for (aura_name, allowed, rejected) in cases {
        let mut state = realm();
        state.sites = [None; 20];
        // Give player 0 enough Fire and Earth threshold for all three auras.
        for sq in 0..2u8 {
            state.sites[usize::from(sq)] = Some(Site::played(card("Arid Desert"), 0, sq));
        }
        for sq in 2..4u8 {
            state.sites[usize::from(sq)] = Some(Site::played(card("Valley"), 0, sq));
        }
        state.sites[5] = Some(Site::played(card("Steppe"), 1, 5)); // Ordinary
        state.sites[6] = Some(Site::played(card("Aqueduct"), 1, 6)); // Exceptional
        state.sites[7] = Some(Site::played(card("Crossroads"), 1, 7)); // Elite
        state.sites[8] = Some(Site::played(card("Pristine Paradise"), 1, 8)); // Unique
        for sq in [9, 10] {
            let mut rubble = Site::played(card("Rubble"), 1, sq);
            rubble.is_rubble = true;
            state.sites[usize::from(sq)] = Some(rubble);
        }
        state.flood_site(10, 1);
        // sq 11 is absent (void).
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card(aura_name)];

        let offers = expand_actions_with(&state, 0, &registry);
        for sq in allowed {
            let action = Action::CastAura {
                hand_idx: 0,
                anchor_sq: sq,
            };
            assert!(
                offers.contains(&action),
                "{aura_name} should offer sq {sq}"
            );
            let mut branch = state.clone();
            assert!(
                apply_action_with::<true, _>(&mut branch, 0, action, &registry, &mut Vec::new())
                    .is_ok(),
                "{aura_name} should accept sq {sq}"
            );
        }
        for sq in rejected {
            let action = Action::CastAura {
                hand_idx: 0,
                anchor_sq: sq,
            };
            assert!(
                !offers.contains(&action),
                "{aura_name} should not offer sq {sq}"
            );
            let mut branch = state.clone();
            assert!(
                apply_action_with::<true, _>(&mut branch, 0, action, &registry, &mut Vec::new())
                    .is_err(),
                "{aura_name} should reject sq {sq}"
            );
        }
    }
}

#[test]
fn cemetery_protection_follows_control_while_placements_and_banishments_follow_ownership() {
    let registry = StaticScriptRegistry::build();
    for copies in [0, 1, 2] {
        for (site, clears_spells) in [("Pillar of Zeiros", false), ("Plague Pits", true)] {
            let mut state = realm();
            state.sites[15] = Some(Site::played(card("Wormelow Tump"), 1, 15));
            for sq in 0..copies {
                state.sites[sq] = Some(Site::played(card("Mismanaged Mortuary"), 0, sq as u8));
            }
            let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
            state.units[avatar].life = 10;
            state.players[0].spellbook = vec![card("Foot Soldier")].into();
            state.players[1].spellbook = vec![card("Bosk Troll")].into();
            for p in [0, 1] {
                sorcery_engine::effects::mill_spellbook(&mut state, p, 1);
                state.players[p as usize].cemetery.push(card("Blink"));
            }
            state.players[1].cemetery.push(card("Vile Imp"));
            let original = state.players.each_ref().map(|p| p.cemetery.clone());
            assert_eq!(original[0][0], card("Foot Soldier"));
            assert_eq!(original[1][0], card("Bosk Troll"));
            let accessible = copies % 2;
            let protected = 1 - accessible;
            state.sites[5] = None;
            state.players[0].hand = vec![card(site)];
            act(&mut state, &registry, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 5 });
            let mut banished = original[accessible].to_vec();
            let mut life = 10;
            if !clears_spells {
                banished.retain(|&c| c != card("Blink"));
                life += banished.len() as i16;
            }
            assert_eq!(state.players[accessible].banished, banished);
            assert_eq!(state.players[accessible].cemetery.len(), usize::from(!clears_spells));
            assert!(state.players[protected].banished.is_empty());
            assert_eq!(state.players[protected].cemetery, original[protected]);
            assert_eq!(state.avatar_of(0).unwrap().life, life);
        }
    }
}

#[test]
fn salt_the_earth_replaces_flooded_rubble_without_moving_a_token_to_the_cemetery() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 0..2 {
        state.sites[sq] = Some(Site::played(card("Active Volcano"), 0, sq as u8));
    }
    let mut rubble = Site::played(card("Rubble"), 1, 8);
    rubble.is_rubble = true;
    state.sites[8] = Some(rubble);
    state.flood_site(8, 1);
    assert_ne!(state.terrain_masks().water & (1 << 8), 0);
    place_aura(&mut state, &registry, "Salt the Earth", 0, 8);
    assert!(state.sites[8].is_some_and(|s| s.is_rubble && s.flooded_at.is_none()));
    assert_eq!(state.terrain_masks().water & (1 << 8), 0);
    for seat in [0, 1] {
        assert_eq!(state.site_owner_mask(seat) & (1 << 8), 0);
        assert!(!state.players[seat as usize].cemetery.contains(&card("Rubble")));
    }
    state.players[0].hand = vec![card("Valley")];
    let actions = expand_actions_with(&state, 0, &registry);
    assert!(!actions.contains(&Action::AvatarPlaySite { hand_idx: 0, sq: 8 }));
}

#[test]
fn year_of_the_blaze_destroys_overlapping_auras_surface_and_void_but_spares_buried_cards() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Oasis"), 0, sq as u8));
    }
    state.sites[11] = None;
    let above = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let below = summon_token_at(&mut state, "Barrow Wight", 1, 7, Region::Underground).unwrap();
    let void = summon_token_at(&mut state, "Spectral Stalker", 1, 11, Region::Void).unwrap();
    let outside = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    for (sq, region) in [(6, Region::Surface), (7, Region::Underground)] {
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 1, sq, region, None);
    }
    let buried_whip = state.artifacts[1].id;
    state.sites[14] = Some(Site::played(card("Spire"), 1, 14));
    let surviving = place_aura(&mut state, &registry, "Summoning Sphere", 1, 8);
    place_aura(&mut state, &registry, "Summoning Sphere", 1, 7);
    place_aura(&mut state, &registry, "Year of the Blaze", 0, 6);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert_eq!(state.auras.len(), 1);
    assert_eq!(state.auras[0].id, surviving);
    assert!(state.unit_index(above).is_none());
    assert!(state.unit_index(void).is_none());
    assert!(state.unit_index(outside).is_some());
    assert_eq!(state.units[state.unit_index(below).unwrap()].region, Region::Underground);
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].id, buried_whip);
    assert_eq!(state.artifacts[0].region, Region::Underground);
    assert!(state.sites[11].is_none());
    for sq in [6, 7, 12] {
        assert!(state.sites[sq].unwrap().is_rubble);
    }
    let pile = &state.players[1].cemetery;
    for name in ["Summoning Sphere", "Bosk Troll", "Spectral Stalker", "Bull Whip"] {
        assert_eq!(pile.iter().filter(|&&c| c == card(name)).count(), 1);
    }
    assert!(!pile.contains(&card("Barrow Wight")));
}

#[test]
fn blaze_removing_drowning_before_its_start_event_cancels_the_later_event() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Oasis"), 0, sq as u8));
    }
    let blaze = place_aura(&mut state, &registry, "Year of the Blaze", 0, 6);
    place_aura(&mut state, &registry, "The Great Drowning of Men", 0, 7);
    pass_to_player_main(&mut state, &registry);
    act(&mut state, &registry, 1, Action::EndTurn);
    act(&mut state, &registry, 0, Action::OrderStartAuraTrigger { aura_id: blaze });
    assert!(state.auras.is_empty());
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(!state.sites[8].unwrap().is_rubble);
    assert!(state.players[0].cemetery.contains(&card("The Great Drowning of Men")));
    assert_eq!(state.terrain_masks().water & ((1 << 7) | (1 << 8)), 0);
}

#[test]
fn drowning_floods_only_resulting_rubble_and_leaves_protected_sites_untouched() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Oasis"), 0, sq as u8));
    }
    state.sites[6].as_mut().unwrap().ward = true;
    state.sites[7] = Some(Site::played(card("Bedrock"), 1, 7));
    let warded = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let kelpie = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 11, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 1, 7, Region::Surface, None);
    place_aura(&mut state, &registry, "The Great Drowning of Men", 0, 6);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(state.sites[6].is_some_and(|s| !s.ward && !s.is_rubble && s.flooded_at.is_none()));
    assert!(state.sites[7].is_some_and(|s| s.card == card("Bedrock") && s.flooded_at.is_none()));
    for sq in [11, 12] {
        assert!(state.sites[sq].is_some_and(|s| s.is_rubble && s.flooded_at.is_some()));
    }
    assert_eq!(state.units[state.unit_index(warded).unwrap()].region, Region::Surface);
    assert_eq!(state.artifacts[0].region, Region::Surface);
    assert_eq!(state.units[state.unit_index(kelpie).unwrap()].region, Region::Underwater);
    assert!(state.auras.is_empty());
}

#[test]
fn midsummer_counts_only_mortals_and_faeries_sharing_the_aura_location() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Wedding Hall"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    state.sites[7] = Some(Site::played(card("Stream"), 0, 7));
    let mortal = summon_token_at(&mut state, "Field Laborers", 0, 6, Region::Surface).unwrap();
    let faerie = summon_token_at(&mut state, "Shellycoat", 0, 7, Region::Surface).unwrap();
    let both = summon_token_at(&mut state, "Sir Pelleas", 1, 7, Region::Underwater).unwrap();
    place_aura(&mut state, &registry, "A Midsummer Night's Dream", 0, 6);
    assert!(state.units[state.unit_index(mortal).unwrap()].is_disabled());
    assert_eq!(state.unit_attack(&state.units[state.unit_index(faerie).unwrap()]), 3);
    let submerged = &state.units[state.unit_index(both).unwrap()];
    assert!(!submerged.is_disabled());
    assert_eq!(state.unit_attack(submerged), 4);
    deal_damage_to_unit_id(&mut state, faerie, 10);
    check_state_based(&mut state);
    assert!(state.auras.is_empty());
    assert!(!state.units[state.unit_index(mortal).unwrap()].is_disabled());
    assert_eq!(state.units[state.unit_index(both).unwrap()].region, Region::Underwater);
}

#[test]
fn homecoming_grants_income_in_the_void_and_excludes_burrowed_minions() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = None;
    let below = summon_token_at(&mut state, "Barrow Wight", 0, 6, Region::Underground).unwrap();
    let void = summon_token_at(&mut state, "Spectral Stalker", 0, 7, Region::Void).unwrap();
    place_aura(&mut state, &registry, "Homecoming", 0, 6);
    let tap = |source_id| Action::ActivateAbility {
        source_id, ability: sorcery_engine::engine::Activation::TapForMana,
    };
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&tap(below)));
    let before = state.available_mana(0);
    act(&mut state, &registry, 0, tap(void));
    assert_eq!(state.available_mana(0), before + 1);
    assert!(state.units[state.unit_index(void).unwrap()].tapped);
}

#[test]
fn cursed_iron_prevents_drops_and_hurts_bearers_only_where_it_is_present() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Active Volcano"), 0, 0));
    state.sites[7] = None;
    let mut bearer = |name, sq, region| {
        let id = summon_token_at(&mut state, name, 0, sq, region).unwrap();
        let index = state.unit_index(id).unwrap();
        state.units[index].damage = 1;
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, sq, region, Some(id));
        (id, Action::Drop { unit_id: id, artifact_id: state.artifacts.last().unwrap().id })
    };
    let (below, drop_below) = bearer("Barrow Wight", 6, Region::Underground);
    let (void, drop_void) = bearer("Spectral Stalker", 7, Region::Void);
    let before = expand_actions_with(&state, 0, &registry);
    assert!(before.contains(&drop_below) && before.contains(&drop_void));
    place_aura(&mut state, &registry, "Cursed Iron", 0, 6);
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&drop_below));
    assert!(!offers.contains(&drop_void));
    act(&mut state, &registry, 0, Action::EndTurn);
    assert!(state.unit_index(below).is_some());
    assert!(state.unit_index(void).is_none());
    assert!(state.players[0].cemetery.contains(&card("Spectral Stalker")));
}

// Sphere of Animosity: "Avatars here can't leave". Its FAQ says they can't "be moved by force" to a location outside it,
// but "a moving site can carry an Avatar out of the Sphere". The Codex adds that they can't teleport there.
#[test]
fn sphere_of_animosity_stops_forced_movement_out_of_it() {
    let registry = StaticScriptRegistry::build();
    let under_sphere = |spell: &str| {
        let mut state = realm();
        for sq in [6, 7, 11, 12] {
            state.sites[sq] = Some(Site::played(card("Spire"), 1, sq as u8));
        }
        state.sites[2] = None;
        let avatar = state.players[0].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].sq = 7;
        place_aura(&mut state, &registry, "Sphere of Animosity", 1, 6);
        for (name, sq) in [("Spire", 5), ("Pond", 8), ("Pond", 9)] {
            state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
        }
        state.gain_mana(0, 20);
        state.players[0].hand = vec![card(spell)];
        (state, avatar)
    };
    let at = |state: &GameState, id: u16| state.units[state.unit_index(id).unwrap()].sq;

    let (mut state, avatar) = under_sphere("Blink");
    let cast = Action::CastMagic { hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: None };
    act(&mut state, &registry, 0, cast);
    let mut squares: Vec<u8> = expand_actions_with(&state, 0, &registry).into_iter()
        .filter_map(|action| match action {
            Action::Teleport { unit_id, dest } if unit_id == avatar => Some(dest.sq),
            _ => None,
        })
        .collect();
    squares.sort_unstable();
    assert_eq!(squares, [6, 7, 11, 12]);

    for (target, lands) in [(9, 7), (12, 12)] {
        let (mut state, avatar) = under_sphere("Teleport");
        let cast = Action::CastMagic { hand_idx: 0, caster_id: avatar, target_sq: Some(target), target_unit: Some(avatar) };
        act(&mut state, &registry, 0, cast);
        assert_eq!(at(&state, avatar), lands);
    }

    // A horse that leaves the Sphere leaves its rider behind.
    for (dest, lands) in [(8, 7), (12, 12)] {
        let (mut state, avatar) = under_sphere("Teleport");
        let horse = summon_token_at(&mut state, "War Horse", 0, 7, Region::Surface).unwrap();
        let (horse_slot, slot) = (state.unit_index(horse).unwrap(), state.unit_index(avatar).unwrap());
        state.units[horse_slot].entered_turn = 1;
        state.units[slot].carried_by = Some(horse);
        act(&mut state, &registry, 0, Action::MoveUnit { unit_id: horse, dest: Loc { sq: dest, region: Region::Surface } });
        assert_eq!((at(&state, horse), at(&state, avatar)), (dest, lands));
    }

    let (mut state, avatar) = under_sphere("Polar Shift");
    let cast = Action::CastMagic { hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: None };
    act(&mut state, &registry, 0, cast);
    let south = Action::ChooseDirection { direction: sorcery_engine::grid::CardinalDirection::South };
    act(&mut state, &registry, 0, south);
    assert_eq!(at(&state, avatar), 2);
}
