use sorcery_engine::session::Player;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Thresholds, card_by_name, CardType,
};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, Activation, CastTarget, CostChoice, SiteTarget, SwapTarget,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::movement::MovePath;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit, Aura,
};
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

// Panpipes of Pnom and Army of the Dead FAQs. A zero-power strike can deal
// damage and trigger the Army, whereas a disabled unit does not strike at all.
#[test]
fn panpipes_can_raise_a_zero_power_retaliation_but_cannot_create_a_strike() {
    for disabled in [false, true] {
        let mut state = realm();
        put_artifact(&mut state, "Panpipes of Pnom", 0, 7, None);
        let attacker_id = put(&mut state, "Army of the Dead", 0, 6, Region::Surface);
        let target_id = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
        let index = state.unit_index(target_id).unwrap();
        state.units[index].power_mod = -3;
        state.units[index].disabled = disabled;
        state.units[index].damage = -100;
        act(&mut state, 0, Action::AttackUnit { attacker_id, target_id });
        assert_eq!(unit(&state, attacker_id).damage, if disabled { 0 } else { 2 });
        assert_eq!(state.units.iter().filter(|u| u.card == card("Skeleton")).count(), usize::from(!disabled));
    }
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
        let offered: Vec<_> = s.actions(Player::try_from(player).unwrap()).into_iter().filter(|a| {
            matches!(a, Action::ActivateAbility { source_id, .. } if [ram, ballista].contains(source_id))
        }).collect();
        assert_eq!(offered, expected);
        for action in offered {
            s.clone().apply(Player::try_from(player).unwrap(), action).unwrap();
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
            assert!(s.apply(Player::try_from(player).unwrap(), illegal).is_err());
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
    let offers = s.actions(Player::P0);
    assert!(!offers.contains(&use_on(far)));
    assert!(s.apply(Player::P0, use_on(far)).is_err());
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
    assert!(s.apply(Player::P0, shot(bearer)).is_err());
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
        assert!(!state.actions(Player::P0).contains(&hit));
    }
}

/// Where each offered choice points, by square. Declining isn't a choice of a target.
fn pointed_at(state: &GameState, actions: &[Action]) -> Vec<u8> {
    let entity = |id: u16| state.unit_index(id).map(|i| state.units[i].sq)
        .or_else(|| state.artifacts.iter().find(|a| a.id == id).map(|a| a.sq));
    let mut squares: Vec<u8> = actions.iter().filter_map(|&action| match action {
        Action::ChooseGenesisTarget { id: None, at } => at.map(|at| at.sq),
        Action::ChooseGenesisTarget { id, .. } | Action::ChooseEntity { entity_id: id } | Action::ChooseTarget { target_id: id } => entity(id?),
        Action::ChooseUnit { unit_id: id } | Action::HideArtifact { artifact_id: id }
        | Action::OrderStartTargetedTrigger { target_id: id, .. } | Action::Constrict { target_id: id, .. } => entity(id),
        Action::ChooseSiteGenesisTarget { target_sq, .. } => Some(target_sq),
        Action::ChooseSquare { sq } => sq,
        Action::ChooseDestination { dest } => Some(dest.sq),
        Action::CastMagic { target_sq, target_unit, .. } => target_unit.map_or(target_sq, entity),
        Action::ActivateAbility { ability, .. } => match ability {
            Activation::Printed { target_sq, target_unit, .. } => target_unit.map_or(target_sq, entity),
            Activation::PullUnit { unit_id } => entity(unit_id),
            Activation::BanishAt { at, .. } => Some(at.sq),
            _ => None,
        },
        Action::ActivateSite { target: SiteTarget::Unit(id), .. } | Action::SpringTrap { target_unit: Some(id), .. } => entity(id),
        Action::SpringTrapAt { target, .. } => Some(target.sq),
        _ => None,
    }).collect();
    squares.sort_unstable();
    squares.dedup();
    squares
}

fn offers(state: &GameState) -> Vec<Action> {
    let registry = StaticScriptRegistry::build();
    [0, 1].into_iter().map(|player| expand_actions_with(state, player, &registry)).find(|offers| !offers.is_empty()).unwrap_or_default()
}

/// Player 0 stands at 12 between two equal groups of enemies, at 7 and at 11.
fn two_groups(oak: bool) -> GameState {
    let mut state = realm();
    for (name, squares) in [("Active Volcano", [0, 1, 2]), ("Spire", [3, 4, 9]), ("Autumn River", [14, 18, 19])] {
        for sq in squares { state.sites[usize::from(sq)] = Some(Site::played(card(name), 0, sq)); }
    }
    for sq in [7, 11] {
        state.sites[usize::from(sq)] = Some(Site::played(card("Autumn River"), 1, sq));
        for name in ["Hellhounds", "Skeleton", "Petrosian Cavalry", "Slumbering Giantess", "Merlin"] {
            put(&mut state, name, 1, sq, Region::Surface);
        }
        put(&mut state, "Sea Witch", 1, sq, Region::Underwater);
        put_artifact(&mut state, "Toolbox", 1, sq, None);
    }
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 12;
    if oak {
        put_artifact(&mut state, "Blasted Oak", 1, 7, None);
    }
    state.players[0].cemetery.push(card("Sly Fox"));
    for player in &mut state.players {
        player.atlas.extend([card("Valley"); 4]);
        player.spellbook.extend([card("Sly Fox"); 4]);
    }
    state.gain_mana(0, 40);
    state
}

// Blasted Oak: "If a spell or non-basic ability can target—in order of precedence—Blasted Oak, its site or location,
// or anything else at its site or location, it must." FAQ FWsVZ4rxgHCtjTP73mTsBS: an ability that targets "will use the
// word 'target'". FAQ ygoDG8fb7HS97qCW69hqZt: a random unit "at target location" makes the location the target.
#[test]
fn blasted_oak_binds_every_choice_that_prints_target_and_no_other() {
    enum Use { Enter, Play, Turn, End, Ability }
    use Use::*;
    let targets = [
        (Enter, &["Angry Mob", "Arjaro Exorcist", "Bitten", "Demon Hunter", "Frost Elemental", "Giant Killer", "Gravedigger",
            "Hailstriker", "Instigator Imp", "Lava Elemental", "Mage Slayer", "Mesmer Demon", "Screamer", "Shameless Squire",
            "Sinterfee", "Sir Mordred", "Town Priest", "Vile Imp", "Frisky Red Squirrel", "Clamor of Harpies"][..]),
        (Play, &["Arid Desert", "Bog", "Red Desert", "Road to Perdition", "Undertow"]),
        (Turn, &["Guile Sirens", "Tooth Faeries", "Mudflow"]),
        (End, &["Tusslin' Trolls", "Quarrelsome Kobolds"]),
        (Ability, &["Abaddon Succubus", "Coy Nixie", "Cranky Overseer", "Draconian Bonekite", "Golgor", "Ormund Harpooneers",
            "Sir Tristan", "Stiff-pitch Witch", "Icicle Dome", "Combusting Busts"]),
    ];
    let registry = StaticScriptRegistry::build();
    let choices = |how: &Use, name: &str, oak: bool| {
        let mut state = two_groups(oak);
        let site = card(name).def().card_type == CardType::Site;
        let id = match how {
            Enter => { state.players[0].hand = vec![card(name)]; None }
            _ if site && matches!(how, Play) => {
                state.players[0].hand = vec![card(name)];
                state.sites[12] = None;
                None
            }
            _ if site => { state.sites[12] = Some(Site::played(card(name), 0, 12)); None }
            _ => Some(put(&mut state, name, 0, 12, Region::Surface)),
        };
        if name == "Icicle Dome" { for unit in &mut state.units { unit.disabled = !unit.is_avatar; } }
        let play = match how {
            Enter => Action::CastMinion { hand_idx: 0, sq: 12, region: Region::Surface },
            Play => Action::AvatarPlaySite { hand_idx: 0, sq: 12 },
            Turn => { state.active_player = 1; Action::EndTurn }
            End => Action::EndTurn,
            Ability => {
                let own = |action: &Action| match *action {
                    Action::ActivateAbility { source_id, .. } | Action::Constrict { source_id, .. } => Some(source_id) == id,
                    Action::SpringTrap { .. } | Action::SpringTrapAt { .. } => site,
                    _ => false,
                };
                return (pointed_at(&state, &offers(&state).into_iter().filter(own).collect::<Vec<_>>()), id, state);
            }
        };
        let player = state.active_player;
        apply_action_with::<false, _>(&mut state, player, play, &registry, &mut Vec::new())
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        if name == "Shameless Squire" {
            let unit_id = state.units.last().unwrap().id;
            apply_action_with::<false, _>(&mut state, player, Action::OrderGenesis { unit_id }, &registry, &mut Vec::new()).unwrap();
        }
        let own = pointed_at(&state, &offers(&state));
        (own, id, state)
    };
    for (how, names) in &targets {
        for name in *names {
            let (free, ..) = choices(how, name, false);
            assert!(free.contains(&7) && free.contains(&11), "{name} can choose both groups without the Oak: {free:?}");
            let (bound, ..) = choices(how, name, true);
            // "strike themselves or another target": only the other unit is a target.
            let expected: &[u8] = if *name == "Quarrelsome Kobolds" { &[7, 12] } else { &[7] };
            assert_eq!(bound, expected, "{name} with the Oak at 7");
        }
    }

    let spells = |name: &str, oak: bool| {
        let mut state = two_groups(oak);
        // Craterize discards a site.
        state.players[0].hand = vec![card(name), card("Valley")];
        pointed_at(&state, &offers(&state).into_iter().filter(|a| matches!(a, Action::CastMagic { .. })).collect::<Vec<_>>())
    };
    for name in ["Immolation", "Lightning Bolt", "Arc Lightning", "Craterize", "Scatter", "Led Astray"] {
        assert!(spells(name, false).contains(&11), "{name}: {:?}", spells(name, false));
        assert_eq!(spells(name, true), [7], "{name}");
    }
    // These pick a unit without the word "target".
    for name in ["Begone!", "Unravel"] {
        assert!(spells(name, false).contains(&11), "{name}: {:?}", spells(name, false));
        assert_eq!(spells(name, true), spells(name, false), "{name}");
    }
}

// Blasted Oak FAQ ygoDG8fb7HS97qCW69hrcy: "You must target all the units you can that share Blasted Oak's site, spending
// as much mana as needed to do so. Once you've targeted all those units, you could additionally target other units".
#[test]
fn chain_lightning_takes_every_unit_at_the_oak_it_can_pay_for_before_it_ends_or_leaves() {
    let cast = |mana: u8| {
        let mut state = realm();
        let caster_id = state.players[0].avatar_unit_id;
        let slot = state.unit_index(caster_id).unwrap();
        state.units[slot].sq = 12;
        let near = [7, 7].map(|sq| put(&mut state, "Amazon Warriors", 1, sq, Region::Surface));
        let far = put(&mut state, "Amazon Warriors", 1, 6, Region::Surface);
        put_artifact(&mut state, "Blasted Oak", 1, 7, None);
        state.players[0].hand = vec![card("Chain Lightning")];
        for site in state.sites.iter_mut().flatten() { site.controller = 1; }
        for sq in 0..mana { state.sites[usize::from(sq)] = Some(Site::played(card("Spire"), 0, sq)); }
        act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(7), target_unit: Some(near[0]) });
        (state, near, far)
    };
    let finish = Action::ChooseCost { choice: CostChoice::Finish };
    let (mut state, near, far) = cast(6);
    assert_eq!(offers(&state), [Action::ChooseUnit { unit_id: near[1] }]);
    let registry = StaticScriptRegistry::build();
    assert!(apply_action_with::<false, _>(&mut state.clone(), 0, finish, &registry, &mut Vec::new()).is_err());
    act(&mut state, 0, Action::ChooseUnit { unit_id: near[1] });
    assert!(offers(&state).contains(&finish) && offers(&state).contains(&Action::ChooseUnit { unit_id: far }));
    // Nothing forces a target that can't be paid for.
    let (state, near, _) = cast(2);
    assert!(!state.has_pending_response());
    assert_eq!(unit(&state, near[1]).damage, 0);
}

// Blasted Oak FAQ ygoDG8fb7HS97qCW69hqzv: "When you target, you must follow Blasted Oak's restrictions, but you can still
// choose random outcomes of your choice if you have Kythera Mechanism."
#[test]
fn kythera_mechanism_chooses_any_unit_at_the_location_the_oak_requires() {
    let mut state = two_groups(true);
    let caster_id = state.players[0].avatar_unit_id;
    put_artifact(&mut state, "Kythera Mechanism", 0, 12, Some(caster_id));
    state.players[0].hand = vec![card("Lightning Bolt")];
    let bolts: Vec<_> = offers(&state).into_iter().filter(|a| matches!(a, Action::CastMagic { .. })).collect();
    let [bolt] = bolts[..] else { panic!("{bolts:?}") };
    act(&mut state, 0, bolt);
    let units = state.units.iter().filter(|u| u.sq == 7 && u.region == Region::Surface).count();
    assert!(units > 1);
    assert_eq!(offers(&state).len(), units, "{:?}", offers(&state));
}

// Joust!: "An ally targets an enemy they're adjacent to". The ally isn't a target, and neither is the place a minion is
// summoned to (Blasted Oak FAQ ygoDG8fb7HS97qCW69hrPx).
#[test]
fn blasted_oak_leaves_the_acting_ally_steps_and_summons_free() {
    for name in ["Joust!", "Shatter Strike"] {
        let mut state = two_groups(true);
        let ally = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
        let avatar = state.players[0].avatar_unit_id;
        state.players[0].hand = vec![card(name), card("Sly Fox")];
        assert!(offers(&state).iter().any(|a| matches!(a, Action::CastMinion { sq: 13, .. })));
        act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: None });
        for id in [ally, avatar] {
            assert!(offers(&state).contains(&Action::ChooseUnit { unit_id: id }), "{name}");
        }
        act(&mut state, 0, Action::ChooseUnit { unit_id: ally });
        assert_eq!(pointed_at(&state, &offers(&state)), [7], "{name}");
    }
    let mut state = two_groups(true);
    state.players[0].hand = vec![card("Instigator Imp"), card("Screamer")];
    let mut screamer = state.clone();
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 12, region: Region::Surface });
    assert_eq!(pointed_at(&state, &offers(&state)), [7]);
    act(&mut screamer, 0, Action::CastMinion { hand_idx: 1, sq: 12, region: Region::Surface });
    let victim = *offers(&screamer).iter().find(|a| matches!(a, Action::ChooseEntity { entity_id: Some(_) })).unwrap();
    act(&mut screamer, 0, victim);
    assert!(offers(&screamer).iter().filter(|a| matches!(a, Action::ChooseUnitStep { .. })).count() > 1);
}

// Swap: "Swap the location of target minion or artifact with another target minion or artifact." Both are targets, so the
// Oak is one of them and the other one comes from its site.
#[test]
fn swap_takes_the_oak_and_something_at_its_site() {
    let mut state = two_groups(true);
    let oak = state.artifacts.iter().find(|a| a.card == card("Blasted Oak")).unwrap().id;
    state.players[0].hand = vec![card("Swap")];
    let swaps: Vec<_> = offers(&state).into_iter().filter_map(|a| match a {
        Action::CastSpell { target: CastTarget::Swap { first, second }, .. } => Some([first, second]),
        _ => None,
    }).collect();
    assert!(!swaps.is_empty());
    for pair in swaps {
        assert!(pair.contains(&SwapTarget::Artifact(oak)), "{pair:?}");
        assert!(pair.iter().all(|target| match *target {
            SwapTarget::Artifact(id) => state.artifacts.iter().any(|a| a.id == id && a.sq == 7),
            SwapTarget::Minion { at, .. } | SwapTarget::RotatedMinion { at, .. } => at.sq == 7,
        }), "{pair:?}");
    }
}

// The same rule for targets that equipment, cast reactions, declarations and an ally choose.
#[test]
fn blasted_oak_binds_targets_chosen_by_equipment_reactions_and_allies() {
    let avatar = |state: &GameState| state.players[0].avatar_unit_id;
    let picks = |state: &GameState, own: &dyn Fn(&Action) -> bool| {
        pointed_at(state, &offers(state).into_iter().filter(|a| own(a)).collect::<Vec<_>>())
    };
    for oak in [false, true] {
        let expected: &[u8] = if oak { &[7] } else { &[7, 11] };
        for name in ["Bull Whip", "Ring of Morrigan"] {
            let mut state = two_groups(oak);
            let bearer = avatar(&state);
            let artifact = put_artifact(&mut state, name, 0, 12, Some(bearer));
            if name == "Ring of Morrigan" {
                state.players[0].hand = vec![card("Scatter")];
                let scatter = Action::CastMagic { hand_idx: 0, caster_id: bearer, target_sq: Some(7), target_unit: None };
                act(&mut state, 0, scatter);
            }
            let found = picks(&state, &|a| match *a {
                Action::ActivateAbility { source_id, .. } => source_id == artifact,
                _ => name == "Ring of Morrigan",
            });
            // The Ring may also target its bearer, who is a nearby unit.
            let found: Vec<u8> = found.into_iter().filter(|&sq| oak || sq != 12).collect();
            assert_eq!(found, expected, "{name}");
        }

        let mut state = two_groups(oak);
        state.players[0].hand = vec![card("Iron Shackles")];
        let shackled = offers(&state).into_iter().filter_map(|a| match a {
            Action::CastCarriedArtifact { unit_id, .. } => Some(unit(&state, unit_id).sq),
            _ => None,
        }).collect::<std::collections::BTreeSet<_>>();
        // A conjure to an ally has no target.
        assert_eq!(Vec::from_iter(shackled), if oak { vec![7, 12] } else { vec![7, 11, 12] });

        for name in ["Harpyon Urge", "Grasping Ground"] {
            let mut state = two_groups(oak);
            let giant = put(&mut state, "Ten-tonne Slug", 0, 12, Region::Surface);
            for sq in [7, 11] { put(&mut state, "Foot Soldier", 1, sq, Region::Surface); }
            if name == "Grasping Ground" {
                // One burrowed ally below the Oak and one elsewhere: each has its own target.
                state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
                let slot = state.unit_index(giant).unwrap();
                (state.units[slot].sq, state.units[slot].region) = (7, Region::Underground);
            }
            state.players[0].hand = vec![card(name)];
            let caster_id = avatar(&state);
            act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
            if name == "Harpyon Urge" {
                // The Slug is the only ally that is stronger than another minion, so it flies without a choice.
                assert_eq!(pointed_at(&state, &offers(&state)), expected, "{name}: {:?}", offers(&state));
            } else {
                assert_eq!(pointed_at(&state, &offers(&state)), [7], "{name}");
            }
        }
    }
    // Enchantress: "you may animate target aura".
    let mut state = realm_with_avatars("Enchantress", "Sorcerer");
    state.gain_mana(0, 9);
    let auras = [6, 13].map(|sq| {
        let id = state.alloc_id();
        state.auras.push(Aura {
            animation: None, copied_from: None, mesmerism: None, owner: 1, id, card: card("Entangle Terrain"), controller: 1,
            sq_mask: 1 << sq, entered_turn: 1, entered_at: 1, border: None,
        });
        id
    });
    put_artifact(&mut state, "Blasted Oak", 1, 6, None);
    let caster_id = state.players[0].avatar_unit_id;
    let victim = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let slot = state.unit_index(caster_id).unwrap();
    state.units[slot].sq = 5;
    for sq in 0..3 { state.sites[sq] = Some(Site::played(card("Active Volcano"), 0, sq as u8)); }
    state.players[0].hand = vec![card("Immolation")];
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(victim) });
    assert_eq!(offers(&state), [Action::AnimateAura { aura_id: None }, Action::AnimateAura { aura_id: Some(auras[0]) }]);
}
