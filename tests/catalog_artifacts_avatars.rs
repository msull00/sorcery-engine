use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Thresholds, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, Activation};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::movement::MovePath;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm_with_avatars(p0_avatar: &str, p1_avatar: &str) -> GameState {
    let deck = |avatar: &str| DeckSpec {
        avatar: card(avatar),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(p0_avatar), deck(p1_avatar)], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for (owner, sq) in [(0, 0), (1, 19)] {
        let avatar = state.players[owner].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn realm() -> GameState {
    realm_with_avatars("Sorcerer", "Sorcerer")
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, owner, sq, region).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].entered_turn = 1;
    id
}

fn put_automaton(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = put(state, "Foot Soldier", owner, sq, region);
    let idx = state.unit_index(id).unwrap();
    state.units[idx].card = card(name);
    id
}

fn put_artifact(state: &mut GameState, name: &str, owner: u8, sq: u8, carried_by: Option<u16>) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    let a = Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    };
    state.artifacts.push(a);
    id
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let reg = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, player, &reg).contains(&action),
        "expected legal action {action:?}"
    );
    apply_action_with::<false, _>(state, player, action, &reg, &mut Vec::new()).unwrap();
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

#[test]
fn sword_and_shield_grants_plus_two_power() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    assert_eq!(state.unit_power(unit(&state, foot)), 1);
    put_artifact(&mut state, "Sword and Shield", 0, 2, Some(foot));
    assert_eq!(state.unit_power(unit(&state, foot)), 3);
}

#[test]
fn torshammar_trinket_grants_power_and_returns_at_turn_end() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    put_artifact(&mut state, "Torshammar Trinket", 0, 2, Some(foot));
    assert_eq!(state.unit_power(unit(&state, foot)), 2);

    act(&mut state, 0, Action::EndTurn);
    assert!(state.artifacts.is_empty());
    assert_eq!(state.players[0].hand, vec![card("Torshammar Trinket")]);
}

#[test]
fn seven_league_boots_grants_movement_plus_seven() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    assert_eq!(state.movement_range(unit(&state, foot)), 1);
    put_artifact(&mut state, "Seven-League Boots", 0, 0, Some(foot));
    assert_eq!(state.movement_range(unit(&state, foot)), 8);
}

#[test]
fn carried_movement_grants_stack_only_for_eligible_bearers() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    let avatar = state.players[0].avatar_unit_id;
    for (bearer, extra) in [(foot, 8), (avatar, 7)] {
        let base = state.movement_range(unit(&state, bearer));
        put_artifact(&mut state, "Seven-League Boots", 0, 0, Some(bearer));
        put_artifact(&mut state, "Wings of Invention", 0, 0, Some(bearer));
        assert_eq!(state.movement_range(unit(&state, bearer)), base + extra);
    }
}

#[test]
fn wicker_manikin_casts_non_fire_spells_and_refuses_fire_spells() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
    state.sites[3] = Some(Site::played(card("Windmill"), 0, 3));
    state.sites[4] = Some(Site::played(card("Windmill"), 0, 4));
    let manikin = put_automaton(&mut state, "Wicker Manikin", 0, 2, Region::Surface);
    let _enemy = put(&mut state, "Amazon Warriors", 1, 3, Region::Surface);
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Incinerate"), card("Arc Lightning")];

    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(&state, 0, &reg);
    assert!(offers.iter().any(|a| matches!(a, Action::CastMagic { hand_idx: 1, caster_id, .. } if *caster_id == manikin)));
    assert!(!offers.iter().any(|a| matches!(a, Action::CastMagic { hand_idx: 0, caster_id, .. } if *caster_id == manikin)));
}

#[test]
fn cold_iron_rod_disables_faeries_at_its_location() {
    let mut state = realm();
    let faerie = put(&mut state, "Pookas", 0, 2, Region::Surface);
    let mortal = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    assert!(!unit(&state, faerie).is_disabled());

    put_artifact(&mut state, "Cold Iron Rod", 1, 2, None);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(unit(&state, faerie).is_disabled());
    assert!(!unit(&state, mortal).is_disabled());
}

#[test]
fn iron_man_talus_cannot_be_disabled_or_moved_by_force() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Valley"), 1, 2));
    state.active_player = 1;
    let talus = put_automaton(&mut state, "Iron Man Talus", 1, 2, Region::Surface);
    state.active_player = 0;
    let idx = state.unit_index(talus).unwrap();
    state.units[idx].disabled = true;
    assert!(!unit(&state, talus).is_disabled());

    let caster = state.players[0].avatar_unit_id;
    let cidx = state.unit_index(caster).unwrap();
    state.units[cidx].sq = 2;
    state.sites[2] = Some(Site::played(card("Autumn River"), 0, 2));
    state.sites[3] = Some(Site::played(card("Autumn River"), 0, 3));
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Drown")];
    let reg = StaticScriptRegistry::build();
    let _ = apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: None,
            target_unit: Some(talus),
        },
        &reg,
        &mut Vec::new(),
    );
    assert_eq!(unit(&state, talus).region, Region::Surface);
}

#[test]
fn bailey_blocks_enemy_ground_movement_but_allows_airborne() {
    let mut state = realm();
    put_artifact(&mut state, "Bailey", 1, 3, None);
    let ground = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let flyer = put(&mut state, "Cloud Spirit", 0, 2, Region::Surface);

    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(&state, 0, &reg);
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: ground,
        dest: Loc { sq: 3, region: Region::Surface },
    }));
    assert!(offers.contains(&Action::MoveUnit {
        unit_id: flyer,
        dest: Loc { sq: 3, region: Region::Surface },
    }));
}

#[test]
fn crucifix_bounces_evil_minions_on_genesis_and_blocks_entry() {
    let mut state = realm();
    let evil = put(&mut state, "Vandal Imp", 1, 2, Region::Surface);
    let good = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Crucifix")];

    act(&mut state, 0, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface });
    assert!(state.unit_index(evil).is_none());
    assert!(state.players[1].hand.contains(&card("Vandal Imp")));
    assert!(state.unit_index(good).is_some());

    // Evil minion adjacent cannot move into square 2.
    let imp2 = put(&mut state, "Vandal Imp", 0, 3, Region::Surface);
    let reg = StaticScriptRegistry::build();
    let step = Action::MoveUnit {
        unit_id: imp2,
        dest: Loc { sq: 2, region: Region::Surface },
    };
    state.players[0].hand = vec![card("Vandal Imp")];
    state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
    state.gain_mana(0, 5);
    let cast = Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface };
    let offers = expand_actions_with(&state, 0, &reg);
    assert!(!offers.contains(&step));
    assert!(!offers.contains(&cast));

    let id = state.alloc_id();
    let entered_turn = state.turn;
    state.auras.push(sorcery_engine::state::Aura {
        id, card: card("Acid Rain"), sq_mask: 1 << 2, controller: 1, owner: 1,
        entered_turn, entered_at: 0, border: None, mesmerism: None,
        animation: None, copied_from: None,
    });
    let offers = expand_actions_with(&state, 0, &reg);
    assert!(offers.contains(&step));
    assert!(offers.contains(&cast));
}

#[test]
fn scarecrow_bounces_airborne_minions_on_genesis_and_blocks_entry() {
    let mut state = realm();
    let flyer = put(&mut state, "Cloud Spirit", 1, 2, Region::Surface);
    let ground = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Scarecrow")];

    act(&mut state, 0, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface });
    assert!(state.unit_index(flyer).is_none());
    assert!(state.players[1].hand.contains(&card("Cloud Spirit")));
    assert!(state.unit_index(ground).is_some());

    let flyer2 = put(&mut state, "Cloud Spirit", 1, 3, Region::Surface);
    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(&state, 1, &reg);
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: flyer2,
        dest: Loc { sq: 2, region: Region::Surface },
    }));
}

#[test]
fn arcade_of_bones_protects_undead_from_magic_and_grants_free_row_movement() {
    let mut state = realm();
    put_artifact(&mut state, "Arcade of Bones", 0, 1, None);
    let undead = put(&mut state, "Skeleton", 0, 0, Region::Surface);
    // Row 0 is squares 0..=4; moving 0 -> 1 -> 2 -> 3 -> 4 should be free for Skeleton!
    let path = MovePath::from_steps(&[
        Loc { sq: 1, region: Region::Surface },
        Loc { sq: 2, region: Region::Surface },
        Loc { sq: 3, region: Region::Surface },
        Loc { sq: 4, region: Region::Surface },
    ])
    .unwrap();
    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(&state, 0, &reg);
    assert!(offers.contains(&Action::MoveByPath {
        unit_id: undead,
        path,
        attack: None,
    }));

    // Two routes can revisit the same location with different used steps.
    // A used directed edge is forbidden only on the route that used it.
    let offered = |steps: &[u8]| {
        let path = MovePath::from_steps(&steps.iter().map(|&sq| Loc {
            sq, region: Region::Surface,
        }).collect::<Vec<_>>()).unwrap();
        offers.contains(&Action::MoveByPath { unit_id: undead, path, attack: None })
    };
    assert!(offered(&[1, 2, 1, 0]));
    assert!(offered(&[1, 2, 1, 6]));
    assert!(!offered(&[1, 2, 1, 2]));

    // Undead in row 0 cannot be targeted by magic.
    state.sites[10] = Some(Site::played(card("Active Volcano"), 1, 10));
    state.gain_mana(1, 5);
    state.players[1].hand = vec![card("Incinerate")];
    let p1_caster = state.players[1].avatar_unit_id;
    let idx = state.unit_index(p1_caster).unwrap();
    state.units[idx].sq = 5;
    let p1_offers = expand_actions_with(&state, 1, &reg);
    assert!(!p1_offers.iter().any(|a| matches!(a, Action::CastMagic { target_unit: Some(id), .. } if *id == undead)));
}

#[test]
fn grim_guisarme_doubles_strike_damage_dealt_and_taken() {
    let mut state = realm();
    let attacker = put(&mut state, "Amazon Warriors", 0, 2, Region::Surface); // 5/5
    put_artifact(&mut state, "Grim Guisarme", 0, 2, Some(attacker));
    let defender = put(&mut state, "Amazon Warriors", 1, 2, Region::Surface); // 5/5

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: defender,
        },
    );
    // Both deal 5 * 2 = 10 damage -> both die!
    assert!(state.unit_index(attacker).is_none());
    assert!(state.unit_index(defender).is_none());
}

#[test]
fn flaming_sword_splashes_strike_damage_to_other_enemies() {
    let mut state = realm();
    let attacker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface); // 1 power
    put_artifact(&mut state, "Flaming Sword", 0, 2, Some(attacker)); // +1 power -> 2 strike damage
    let target = put(&mut state, "Amazon Warriors", 1, 2, Region::Surface); // 5/5
    let bystander = put(&mut state, "Foot Soldier", 1, 2, Region::Surface); // 1/1
    let bidx = state.unit_index(bystander).unwrap();
    state.units[bidx].tapped = true;

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: target,
        },
    );
    // Target takes 2, bystander takes 2 splash and dies!
    assert_eq!(unit(&state, target).damage, 2);
    assert!(state.unit_index(bystander).is_none());
}

#[test]
fn panpipes_of_pnom_raises_nearby_unit_damage_to_two() {
    let mut state = realm();
    put_artifact(&mut state, "Panpipes of Pnom", 0, 2, None);
    let attacker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface); // 1 power
    let target = put(&mut state, "Amazon Warriors", 1, 2, Region::Surface); // 5/5

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: target,
        },
    );
    assert_eq!(unit(&state, target).damage, 2);
}

/// "Damage caused by nearby units is increased to 2." The text names no target, so a site counts.
#[test]
fn panpipes_of_pnom_raises_a_nearby_units_strike_on_a_site_to_two() {
    for (pipes, power, lost) in [(None, "Foot Soldier", 1), (Some(7), "Foot Soldier", 2), (Some(4), "Foot Soldier", 1), (Some(7), "Amazon Warriors", 5)] {
        let mut state = realm();
        if let Some(sq) = pipes {
            put_artifact(&mut state, "Panpipes of Pnom", 0, sq, None);
        }
        state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
        let attacker = put(&mut state, power, 0, 7, Region::Surface);
        let life = state.avatar_of(1).unwrap().life;
        act(&mut state, 0, Action::AttackSite { attacker_id: attacker, sq: 7 });
        assert_eq!(life - state.avatar_of(1).unwrap().life, lost, "{pipes:?} {power}");
    }
}

#[test]
fn screaming_skull_untaps_bearer_when_attacking_and_killing_enemy() {
    let mut state = realm();
    let attacker = put(&mut state, "Amazon Warriors", 0, 2, Region::Surface);
    put_artifact(&mut state, "Screaming Skull", 0, 2, Some(attacker));
    let victim = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: victim,
        },
    );
    assert!(state.unit_index(victim).is_none());
    assert!(!unit(&state, attacker).tapped);
}

#[test]
fn battlemage_draws_spell_when_attacking_and_killing_enemy() {
    let mut state = realm_with_avatars("Battlemage", "Sorcerer");
    let bm = state.players[0].avatar_unit_id;
    let idx = state.unit_index(bm).unwrap();
    state.units[idx].sq = 2;
    let victim = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    state.players[0].spellbook = vec![card("Firebolts")].into();

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: bm,
            target_id: victim,
        },
    );
    let choose = |victim_id, draw| Action::ChooseKillDraw { source_id: bm, victim_id, draw };
    let reg = StaticScriptRegistry::build();
    let before = format!("{state:?}");
    for (seat, id) in [(1, victim), (0, bm)] {
        assert!(apply_action_with::<false, _>(&mut state, seat, choose(id, true), &reg, &mut Vec::new()).is_err());
        assert_eq!(format!("{state:?}"), before);
    }
    let mut decline = state.clone();
    act(&mut decline, 0, choose(victim, false));
    assert_eq!(decline.players[0].spellbook.len(), 1);
    assert!(!expand_actions_with(&decline, 0, &reg).contains(&choose(victim, true)));
    act(&mut state, 0, choose(victim, true));
    assert!(state.unit_index(victim).is_none());
    assert_eq!(state.players[0].hand, vec![card("Firebolts")]);
}

#[test]
fn templar_discounts_first_knight_sir_or_dame_each_turn() {
    let mut state = realm_with_avatars("Templar", "Sorcerer");
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.sites[2] = Some(Site::played(card("Windmill"), 0, 2));
    let before = state.available_mana(0);
    state.players[0].hand = vec![card("White Knight"), card("White Knight")];
    act(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 1,
            region: Region::Surface,
        },
    );
    assert_eq!(state.available_mana(0), before - 4);
}

#[test]
fn shrine_of_the_dragonlord_teleports_dragons_and_provides_mana_and_thresholds() {
    let mut state = realm();
    for site in &mut state.sites {
        *site = None;
    }
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    state.sites[10] = Some(Site::played(card("Valley"), 0, 10));
    let dragon = put(&mut state, "Ancient Dragon", 1, 10, Region::Surface);
    state.gain_mana(0, 4);
    state.players[0].hand = vec![card("Shrine of the Dragonlord")];

    act(&mut state, 0, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface });
    assert_eq!(unit(&state, dragon).sq, 2);
    assert_eq!(state.source_mana(0), 3);
    assert_eq!(
        state.thresholds_of(0),
        Thresholds { air: 1, earth: 3, fire: 1, water: 1 }
    );
}

// FAQ, Sparkmage: the tap ability deals the damage itself, so a Poisonous Dagger makes it Lethal.
#[test]
fn sparkmage_with_a_poisonous_dagger_deals_lethal_damage() {
    let mut state = realm_with_avatars("Sparkmage", "Sorcerer");
    for sq in 0..2 {
        state.sites[sq] = Some(Site::played(card("Windmill"), 0, sq as u8));
    }
    state.gain_mana(0, 4);
    let sparkmage = state.players[0].avatar_unit_id;
    put_artifact(&mut state, "Poisonous Dagger", 0, 0, Some(sparkmage));
    let slug = put(&mut state, "Ten-tonne Slug", 1, 1, Region::Surface);
    state.players[0].hand = vec![card("Arc Lightning")];
    act(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id: sparkmage, target_sq: Some(1), target_unit: Some(slug),
    });
    assert!(state.unit_index(slug).is_some(), "the damage of a spell isn't Lethal");
    act(&mut state, 0, Action::ActivateAbility {
        source_id: sparkmage,
        ability: Activation::Printed { slot: 0, target_sq: Some(1), target_unit: None },
    });
    assert!(state.unit_index(slug).is_none());
}

#[test]
fn sparkmage_deals_air_threshold_damage_to_random_nearby_unit() {
    let mut state = realm_with_avatars("Sparkmage", "Sorcerer");
    state.sites[0] = Some(Site::played(card("Windmill"), 0, 0));
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.gain_mana(0, 4);
    let sm = state.players[0].avatar_unit_id;
    let enemy = put(&mut state, "Amazon Warriors", 1, 1, Region::Surface);

    // Cast Arc Lightning (2 Air threshold) at enemy -> deals 4 damage (4/5)
    state.players[0].hand = vec![card("Arc Lightning")];
    act(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: sm,
            target_sq: Some(1),
            target_unit: Some(enemy),
        },
    );
    assert_eq!(state.air_thresholds_cast(0), 2);

    let mut controlled = state.clone();
    put(&mut controlled, "Black Cat", 1, 4, Region::Surface);
    let other = put(&mut controlled, "Foot Soldier", 0, 1, Region::Surface);
    act(&mut controlled, 0, Action::ActivateAbility {
        source_id: sm,
        ability: Activation::Printed { slot: 0, target_sq: Some(1), target_unit: None },
    });
    let reg = StaticScriptRegistry::build();
    let choose = |outcome| Action::ChooseRandomOutcome { outcome };
    let offers = expand_actions_with(&controlled, 1, &reg);
    assert!(offers.contains(&choose(enemy)) && offers.contains(&choose(other)));
    assert!(!expand_actions_with(&controlled, 0, &reg).contains(&choose(other)));
    act(&mut controlled, 1, choose(other));
    assert!(controlled.unit_index(other).is_none());
    assert!(controlled.unit_index(enemy).is_some());
    assert!(!expand_actions_with(&controlled, 1, &reg).contains(&choose(enemy)));

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: sm,
            ability: Activation::Printed { slot: 0, target_sq: Some(1), target_unit: None },
        },
    );
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn avatar_of_air_flies_unit_from_air_site_to_nearby_site() {
    let mut state = realm_with_avatars("Avatar of Air", "Sorcerer");
    state.sites[0] = Some(Site::played(card("Windmill"), 0, 0));
    let av = state.players[0].avatar_unit_id;
    let foot = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    // Codex, Rubble: "treated the same as any other site".
    state.sites[5].as_mut().unwrap().is_rubble = true;

    for sq in [1, 5] {
        let mut state = state.clone();
        act(
            &mut state,
            0,
            Action::ActivateAbility {
                source_id: av,
                ability: Activation::Printed { slot: 0, target_sq: Some(sq), target_unit: Some(foot) },
            },
        );
        assert_eq!(unit(&state, foot).sq, sq);
    }
}

#[test]
fn bull_whip_deals_one_damage_to_adjacent_minion_once_per_turn() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let whip = put_artifact(&mut state, "Bull Whip", 0, 2, Some(bearer));
    let target = put(&mut state, "Amazon Warriors", 1, 3, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: whip,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target) },
        },
    );
    assert_eq!(unit(&state, target).damage, 1);
    let reg = StaticScriptRegistry::build();
    assert!(!expand_actions_with(&state, 0, &reg).iter().any(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == whip)));
}

#[test]
fn pnakotic_manuscript_draws_top_spell_and_damages_bearer_for_cost() {
    let mut state = realm();
    let bearer = put(&mut state, "Amazon Warriors", 0, 2, Region::Surface); // 5/5
    let ms = put_artifact(&mut state, "Pnakotic Manuscript", 0, 2, Some(bearer));
    state.players[0].spellbook = vec![card("Firebolts")].into(); // cost 2

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: ms,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert_eq!(state.players[0].hand, vec![card("Firebolts")]);
    assert_eq!(unit(&state, bearer).damage, 2);
    assert!(unit(&state, bearer).tapped);
}

#[test]
fn helper_weapons_keep_ordered_pairs_and_validate_both_participants() {
    for player in [0u8, 1] {
        let mut s = realm();
        s.active_player = player;
        let [bearer, first, tired, last] =
            [(); 4].map(|_| put(&mut s, "Foot Soldier", player, 7, Region::Surface));
        let tired_slot = s.unit_index(tired).unwrap();
        s.units[tired_slot].tapped = true;
        let rival = put(&mut s, "Foot Soldier", 1 - player, 9, Region::Surface);
        let hidden = put(&mut s, "Far East Assassin", 1 - player, 8, Region::Surface);
        let ballista = put_artifact(&mut s, "Siege Ballista", player, 7, Some(bearer));
        let ram = put_artifact(&mut s, "Battering Ram", player, 7, None);
        let monument = put_artifact(&mut s, "Arcade of Bones", 1 - player, 8, None);
        let distant = put_artifact(&mut s, "Arcade of Bones", 1 - player, 9, None);
        let wall = s.alloc_id();
        s.auras.push(sorcery_engine::state::Aura {
            id: wall,
            card: card("Wall of Fire"),
            sq_mask: 1 << 12,
            controller: 1 - player,
            owner: 1 - player,
            entered_turn: 1,
            entered_at: 0,
            border: None,
            mesmerism: None,
            animation: None,
            copied_from: None,
        });
        let pair = |id, unit_id, target_id| {
            Action::activate(id, Activation::WithUnit { unit_id, target_id })
        };
        let mut expected = Vec::new();
        for helper in [first, last] {
            for target in [bearer, first, tired, last, rival] {
                expected.push(pair(ballista, helper, target));
            }
        }
        for helper in [bearer, first, last] {
            // Walls precede monuments even when the wall has the higher id.
            for target in [wall, monument] {
                expected.push(pair(ram, helper, target));
            }
        }
        let offered: Vec<_> = s.actions(player).into_iter().filter(|a| {
            matches!(a, Action::ActivateAbility { source_id, .. } if [ram, ballista].contains(source_id))
        }).collect();
        assert_eq!(offered, expected);
        for action in offered {
            s.clone().apply(player, action).unwrap();
        }
        let before = format!("{s:?}");
        for illegal in [
            pair(ram, tired, wall),
            pair(ram, rival, monument),
            pair(ram, first, distant),
            pair(ballista, first, hidden),
            pair(ballista, bearer, rival),
            pair(ballista, first, wall),
            pair(ballista, tired, rival),
            Action::activate(ballista, Activation::StorePower { unit_id: last }),
        ] {
            assert!(s.apply(player, illegal).is_err());
            assert_eq!(format!("{s:?}"), before);
        }
    }
}

#[test]
fn siege_ballista_taps_two_allies_to_deal_three_damage() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let helper = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let ballista = put_artifact(&mut state, "Siege Ballista", 0, 2, Some(bearer));
    let target = put(&mut state, "Amazon Warriors", 1, 4, Region::Surface); // 2 steps away

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: ballista,
            ability: Activation::WithUnit { unit_id: helper, target_id: target },
        },
    );
    assert_eq!(unit(&state, target).damage, 3);
    assert!(unit(&state, bearer).tapped);
    assert!(unit(&state, helper).tapped);
}

#[test]
fn battering_ram_destroys_adjacent_wall_or_monument() {
    let mut state = realm();
    let ram = put_artifact(&mut state, "Battering Ram", 0, 2, None);
    let unit_id = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let target_id = put_artifact(&mut state, "Arcade of Bones", 1, 3, None);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: ram,
            ability: Activation::WithUnit { unit_id, target_id },
        },
    );
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Arcade of Bones")]);
}

#[test]
fn ferrymans_coin_banishes_for_one_mana() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let coin = put_artifact(&mut state, "Ferryman's Coin", 0, 2, Some(bearer));
    let before = state.available_mana(0);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: coin,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert!(state.artifacts.is_empty());
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.available_mana(0), before + 1);
}

#[test]
fn mix_artifacts_and_four_waters_waive_threshold_and_discount_next_spell() {
    let mut state = realm();
    for site in &mut state.sites {
        *site = Some(Site::played(card("Valley"), 0, 0));
    }
    let av = state.players[0].avatar_unit_id;
    let mix = put_artifact(&mut state, "Mix Ignis", 0, 0, Some(av));
    let target = put(&mut state, "Amazon Warriors", 1, 1, Region::Surface);
    state.players[0].hand = vec![card("Incinerate")]; // Mix Ignis waives Fire and reduces five mana to two.

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: mix,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    act(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: av,
            target_sq: Some(1),
            target_unit: None,
        },
    );
    assert_eq!(unit(&state, target).damage, 4);
}

#[test]
fn wiccan_tools_draws_spell_and_grants_spellcaster_and_no_threshold() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let tools = put_artifact(&mut state, "Wiccan Tools", 0, 2, Some(bearer));
    let target = put(&mut state, "Amazon Warriors", 1, 3, Region::Surface);
    state.players[0].spellbook = vec![card("Incinerate")].into();
    state.gain_mana(0, 2);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: tools,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    act(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: bearer,
            target_sq: Some(3),
            target_unit: None,
        },
    );
    assert_eq!(unit(&state, target).damage, 4);
}

#[test]
fn driftwood_marrows_prevents_forced_submerge_of_nearby_allies() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Autumn River"), 0, 2));
    state.sites[3] = Some(Site::played(card("Autumn River"), 0, 3));
    let enemy_ally = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);
    let caster = state.players[0].avatar_unit_id;
    let idx = state.unit_index(caster).unwrap();
    state.units[idx].sq = 3;
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Drown")];

    let reg = StaticScriptRegistry::build();
    let before = expand_actions_with(&state, 0, &reg);
    let drown_action = before
        .iter()
        .find(|a| {
            matches!(a, Action::CastMagic { target_unit: Some(id), .. } if *id == enemy_ally)
                || matches!(a, Action::CastSpell { .. })
        })
        .cloned();
    assert!(
        drown_action.is_some(),
        "expected Drown to be legal before Driftwood Marrows"
    );

    let _marrows = put_automaton(&mut state, "Driftwood Marrows", 1, 2, Region::Surface);
    if let Some(action) = drown_action {
        let _ = apply_action_with::<false, _>(&mut state, 0, action, &reg, &mut Vec::new());
    }
    assert_eq!(unit(&state, enemy_ally).region, Region::Surface);
}

#[test]
fn crucifix_spares_other_regions_and_bounces_allied_evil_to_owner_hand() {
    let mut state = realm();
    let allied_evil = put(&mut state, "Vandal Imp", 0, 2, Region::Surface);
    let underground_evil = put(&mut state, "Cemetery Rats", 1, 2, Region::Underground);
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Crucifix")];

    act(&mut state, 0, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface });
    assert!(state.unit_index(allied_evil).is_none());
    assert!(state.players[0].hand.contains(&card("Vandal Imp")));
    assert!(state.unit_index(underground_evil).is_some());
}

#[test]
fn direct_combat_preserves_legal_action_order_and_restrictions() {
    use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities};

    let reg = StaticScriptRegistry::build();
    let check = |state: &GameState| {
        let expected: Vec<_> = expand_actions_with(state, 0, &reg)
            .into_iter()
            .filter(|action| {
                matches!(
                    action,
                    Action::AttackUnit { .. }
                        | Action::AttackUnitAt { .. }
                        | Action::AttackSite { .. }
                        | Action::MoveUnit { .. }
                        | Action::MoveAndAttack { .. }
                )
            })
            .collect();
        assert!(!expected.is_empty());
        assert_eq!(sorcery_engine::actions::direct_combat_actions(state, 0, &reg), expected);
    };
    let mut state = realm();
    let skeleton = put(&mut state, "Skeleton", 0, 0, Region::Surface);
    put_artifact(&mut state, "Arcade of Bones", 0, 1, None);
    put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    check(&state);

    let mut borrowed = state.clone();
    grant_abilities(&mut borrowed, skeleton, card("Ignis Rex"), GrantDuration::ThisTurn);
    check(&borrowed);

    put(&mut state, "Tvinnax Berserker", 0, 6, Region::Surface);
    check(&state);
}

#[test]
fn mix_threshold_follows_the_bearer_for_magic_minions_and_auras() {
    use sorcery_engine::engine::{CastSource, CastTarget};

    let registry = StaticScriptRegistry::build();
    for spell in ["Incinerate", "Hellhounds", "Drought"] {
        for on_avatar in [true, false] {
            let mut state = realm();
            let avatar = state.players[0].avatar_unit_id;
            let wizard = put(&mut state, "Apprentice Wizard", 0, 0, Region::Surface);
            let (bearer, other) = if on_avatar { (avatar, wizard) } else { (wizard, avatar) };
            let mix = put_artifact(&mut state, "Mix Ignis", 0, 0, Some(bearer));
            state.gain_mana(0, 20);
            state.players[0].hand = vec![card(spell)];
            act(&mut state, 0, Action::ActivateAbility {
                source_id: mix,
                ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
            });
            let cast = |caster_id| match spell {
                "Incinerate" => Action::CastMagic {
                    hand_idx: 0, caster_id, target_sq: Some(1), target_unit: None,
                },
                "Hellhounds" if caster_id == avatar => Action::CastMinion {
                    hand_idx: 0, sq: 1, region: Region::Surface,
                },
                "Hellhounds" => Action::CastMinionWithCaster {
                    hand_idx: 0, caster_id, sq: 1, region: Region::Surface,
                },
                _ if caster_id == avatar => Action::CastAura { hand_idx: 0, anchor_sq: 1 },
                _ => Action::CastSpell {
                    source: CastSource::Hand(0), caster_id, target: CastTarget::Aura { anchor_sq: 1 },
                },
            };
            let offers = expand_actions_with(&state, 0, &registry);
            assert!(offers.contains(&cast(bearer)), "{spell} bearer {bearer}");
            assert!(!offers.contains(&cast(other)), "{spell} other {other}");
            let before = state.available_mana(0);
            let mut trace = Vec::new();
            assert!(apply_action_with::<true, _>(&mut state, 0, cast(other), &registry, &mut trace).is_err());
            assert!(trace.is_empty());
            assert_eq!(state.players[0].hand, [card(spell)]);
            assert_eq!(state.available_mana(0), before);
            act(&mut state, 0, cast(bearer));
            assert_eq!(before - state.available_mana(0), u16::from(card(spell).def().cost.unwrap().saturating_sub(3)));
        }
    }
}

#[test]
fn adjacent_structures_at_one_location_remain_distinct_targets() {
    let mut s = realm();
    let ram = put_artifact(&mut s, "Battering Ram", 0, 6, None);
    let user = put(&mut s, "Foot Soldier", 0, 6, Region::Surface);
    let one = put_artifact(&mut s, "Arcade of Bones", 1, 7, None);
    let two = put_artifact(&mut s, "Pile of Skulls", 1, 7, None);
    let far = put_artifact(&mut s, "Arcade of Bones", 1, 8, None);
    let use_on = |target_id| Action::activate(ram, Activation::WithUnit { unit_id: user, target_id });
    let offers = s.actions(0);
    assert!(!offers.contains(&use_on(far)));
    assert!(s.apply(0, use_on(far)).is_err());
    assert!(!unit(&s, user).tapped);
    for (victim, kept) in [(one, two), (two, one)] {
        let mut branch = s.clone();
        act(&mut branch, 0, use_on(victim));
        assert!(unit(&branch, user).tapped);
        assert!(branch.artifacts.iter().any(|a| a.id == kept));
        assert!(!branch.artifacts.iter().any(|a| a.id == victim));
        assert!(branch.artifacts.iter().any(|a| a.id == far));
    }
}

#[test]
fn assisted_shots_pay_with_the_chosen_ally_only() {
    let mut s = realm();
    let bearer = put(&mut s, "Foot Soldier", 0, 6, Region::Surface);
    let ballista = put_artifact(&mut s, "Siege Ballista", 0, 6, Some(bearer));
    let one = put(&mut s, "Foot Soldier", 0, 6, Region::Surface);
    let two = put(&mut s, "Foot Soldier", 0, 6, Region::Surface);
    let target_id = put(&mut s, "Amazon Warriors", 1, 8, Region::Surface);
    let shot = |unit_id| Action::activate(ballista, Activation::WithUnit { unit_id, target_id });
    assert!(s.apply(0, shot(bearer)).is_err());
    for (chosen, other) in [(one, two), (two, one)] {
        let mut branch = s.clone();
        act(&mut branch, 0, shot(chosen));
        assert!(unit(&branch, chosen).tapped);
        assert!(!unit(&branch, other).tapped);
        assert!(unit(&branch, bearer).tapped);
        assert_eq!(unit(&branch, target_id).damage, 3);
    }
}

#[test]
fn hostile_targeted_equipment_breaks_ward_before_prevention_and_still_pays() {
    for assisted in [false, true] {
        let mut state = realm();
        let bearer = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
        let helper = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
        let target = put(&mut state, "Tufted Turtles", 1, 7, Region::Surface);
        let i = state.unit_index(target).unwrap();
        state.units[i].ward = true;
        let name = if assisted { "Siege Ballista" } else { "Bull Whip" };
        let item = put_artifact(&mut state, name, 0, 6, Some(bearer));
        let ability = if assisted {
            Activation::WithUnit { unit_id: helper, target_id: target }
        } else {
            Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target) }
        };
        let hit = Action::activate(item, ability);
        act(&mut state, 0, hit);
        assert!(!state.has_pending_response());
        assert!(!unit(&state, target).ward);
        assert_eq!(unit(&state, target).damage, 0);
        assert_eq!(unit(&state, bearer).tapped, assisted);
        assert_eq!(unit(&state, helper).tapped, assisted);
        assert!(!state.actions(0).contains(&hit));
    }
}
