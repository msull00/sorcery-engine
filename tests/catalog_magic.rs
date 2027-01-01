use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Elementalist").unwrap(),
        spellbook: vec![card_by_name("Zap!").unwrap(); 10],
        atlas: vec![card_by_name("Valley").unwrap(); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name(spell).unwrap());
    state.gain_mana(0, 10);
    let pond = card_by_name("Pond").unwrap();
    let observatory = card_by_name("Observatory").unwrap();
    let volcano = card_by_name("Active Volcano").unwrap();
    let valley = card_by_name("Valley").unwrap();
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let card = match square {
            0..=3 => pond,
            4 => observatory,
            5 => volcano,
            _ => valley,
        };
        *slot = Some(Site::played(card, 0, square as u8));
    }
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].sq = 0;
    state
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(
        state,
        player,
        action,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
}

fn cast_untargeted(state: &mut GameState) {
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: None,
    };
    assert!(expand_actions_without_hooks(state, 0).contains(&action));
    apply(state, 0, action).unwrap();
}

#[test]
fn ward_protects_a_site_and_its_locations_only_against_targeting() {
    for (name, blocked) in [("Boil", true), ("Exorcism", true), ("Unravel", false)] {
        let mut state = realm(name);
        let caster_id = state.players[0].avatar_unit_id;
        let mut site = Site::played(card_by_name("Pond").unwrap(), 1, 1);
        site.ward = true;
        state.sites[1] = Some(site);
        let minion = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
        let action = Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        };
        assert!(expand_actions_without_hooks(&state, 0).contains(&action));
        apply(&mut state, 0, action).unwrap();
        assert_eq!(state.unit_index(minion).is_some(), blocked, "{name}");
        assert_eq!(state.sites[1].unwrap().ward, !blocked, "{name}");
        assert!(state.players[0].cemetery.contains(&card_by_name(name).unwrap()));
    }
}

#[test]
fn baptize_wards_allied_minions_at_target_water_site() {
    let mut state = realm("Baptize");
    let caster_id = state.players[0].avatar_unit_id;
    let ally_water = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let enemy_water = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let diving = summon_token_at(&mut state, "Tide Naiads", 0, 1, Region::Underwater).unwrap();
    let ally_land = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();

    let cast = |sq| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(sq),
        target_unit: None,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(5)));
    assert!(apply(&mut state, 0, cast(5)).is_err());
    apply(&mut state, 0, cast(1)).unwrap();

    assert!(state.units[state.unit_index(ally_water).unwrap()].ward);
    assert!(!state.units[state.unit_index(enemy_water).unwrap()].ward);
    assert!(!state.units[state.unit_index(ally_land).unwrap()].ward);
    assert!(state.units[state.unit_index(diving).unwrap()].ward);
}

#[test]
fn boil_destroys_minions_at_water_site_within_two_steps() {
    let mut state = realm("Boil");
    let caster_id = state.players[0].avatar_unit_id;
    let caster_idx = state.unit_index(caster_id).unwrap();
    state.units[caster_idx].sq = 0;
    let pond = card_by_name("Pond").unwrap();
    state.sites[1] = Some(Site::played(pond, 1, 1));
    state.sites[4] = Some(Site::played(pond, 1, 4));
    let near_victim = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let other_victim = summon_token_at(&mut state, "Foot Soldier", 1, 2, Region::Surface).unwrap();

    let cast = |sq| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(sq),
        target_unit: None,
    };
    // Square 4 is 3 steps from 0 (row 0 col 0 -> row 0 col 4? wait 4 is col 4 row 0 = 4 steps).
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(4)));
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(5)));
    apply(&mut state, 0, cast(1)).unwrap();

    assert!(state.unit_index(near_victim).is_none());
    assert!(state.unit_index(other_victim).is_some());
}

#[test]
fn mortality_kills_mortal_minions_at_target_within_two_steps() {
    let mut state = realm("Mortality");
    let caster_id = state.players[0].avatar_unit_id;
    let mortal = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let undead = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        },
    )
    .unwrap();

    assert!(state.unit_index(mortal).is_none());
    assert!(state.unit_index(undead).is_some());
}

#[test]
fn exorcism_banishes_demons_and_undead_at_target_location() {
    let mut state = realm("Exorcism");
    let caster_id = state.players[0].avatar_unit_id;
    let demon = summon_token_at(&mut state, "Lesser Blood Demon", 1, 1, Region::Surface).unwrap();
    let undead = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    let mortal = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        },
    )
    .unwrap();

    assert!(state.unit_index(demon).is_none());
    assert!(state.unit_index(undead).is_none());
    assert!(state.unit_index(mortal).is_some());
    assert!(state.players[1].cemetery.is_empty());
    assert!(state.players[1].banished.contains(&card_by_name("Lesser Blood Demon").unwrap()));
}

#[test]
fn unravel_destroys_artifacts_and_undead_at_target_location() {
    let mut state = realm("Unravel");
    let caster_id = state.players[0].avatar_unit_id;
    let undead = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    let mortal = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let whip = card_by_name("Bull Whip").unwrap();
    let art_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: art_id,
        card: whip,
        owner: 1,
        controller: 1,
        sq: 1,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        },
    )
    .unwrap();

    assert!(state.unit_index(undead).is_none());
    assert!(state.unit_index(mortal).is_some());
    assert!(state.artifacts.is_empty());
    assert_eq!(state.players[1].cemetery.as_slice(), &[whip]);
}

#[test]
fn extinguish_banishes_fire_minions_and_fire_auras_at_target_site() {
    let mut state = realm("Extinguish");
    let caster_id = state.players[0].avatar_unit_id;
    let fire_minion =
        summon_token_at(&mut state, "Lesser Blood Demon", 1, 1, Region::Surface).unwrap();
    let water_minion =
        summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 1, Region::Surface).unwrap();
    let fire_aura = card_by_name("Wildfire").unwrap();
    let aura_id = state.alloc_id();
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner: 1,
        id: aura_id,
        card: fire_aura,
        controller: 1,
        sq_mask: 1 << 1,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        },
    )
    .unwrap();

    assert!(state.unit_index(fire_minion).is_none());
    assert!(state.unit_index(water_minion).is_some());
    assert!(state.auras.is_empty());
    assert!(state.players[1].banished.contains(&fire_aura));
}

#[test]
fn apply_alkahest_destroys_minions_artifacts_and_auras_at_nearby_site() {
    let mut state = realm("Apply Alkahest");
    let caster_id = state.players[0].avatar_unit_id;
    let victim = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let whip = card_by_name("Bull Whip").unwrap();
    let art_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: art_id,
        card: whip,
        owner: 1,
        controller: 1,
        sq: 1,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    let aura = card_by_name("Acid Rain").unwrap();
    let aura_id = state.alloc_id();
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner: 1,
        id: aura_id,
        card: aura,
        controller: 1,
        sq_mask: 1 << 1,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });

    let cast = |sq| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(sq),
        target_unit: None,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(3)));
    apply(&mut state, 0, cast(1)).unwrap();

    assert!(state.unit_index(victim).is_none());
    assert!(state.artifacts.is_empty());
    assert!(state.auras.is_empty());
}

#[test]
fn upwelling_bounces_artifacts_and_minions_at_nearby_site() {
    let mut state = realm("Upwelling");
    let caster_id = state.players[0].avatar_unit_id;
    let soldier_card = card_by_name("Vanguard Knights").unwrap();
    let m_id = summon_token_at(&mut state, "Vanguard Knights", 1, 1, Region::Surface).unwrap();
    let whip = card_by_name("Bull Whip").unwrap();
    let art_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: art_id,
        card: whip,
        owner: 1,
        controller: 1,
        sq: 1,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(1),
            target_unit: None,
        },
    )
    .unwrap();

    assert!(state.unit_index(m_id).is_none());
    assert!(state.artifacts.is_empty());
    assert!(state.players[1].hand.contains(&soldier_card));
    assert!(state.players[1].hand.contains(&whip));
}

#[test]
fn all_mortals_gone_kills_all_mortals_only() {
    let mut state = realm("All Mortals Gone");
    let m1 = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let m2 = summon_token_at(&mut state, "Foot Soldier", 1, 8, Region::Surface).unwrap();
    let spirit = summon_token_at(&mut state, "Cloud Spirit", 1, 8, Region::Surface).unwrap();

    cast_untargeted(&mut state);

    assert!(state.unit_index(m1).is_none());
    assert!(state.unit_index(m2).is_none());
    assert!(state.unit_index(spirit).is_some());
}

#[test]
fn armageddon_destroys_sites_minions_artifacts_and_auras_preserving_avatars() {
    let mut state = realm("Armageddon");
    let m = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    let whip = card_by_name("Bull Whip").unwrap();
    let art_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: art_id,
        card: whip,
        owner: 1,
        controller: 1,
        sq: 5,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });

    cast_untargeted(&mut state);

    assert!(state.unit_index(m).is_none());
    assert!(state.artifacts.is_empty());
    assert!(state.sites.iter().all(|s| s.is_none_or(|site| site.is_rubble)));
    assert!(state.avatar_of(0).is_some());
    assert!(state.avatar_of(1).is_some());
}

#[test]
fn peasant_revolt_destroys_only_unique_and_elite_permanents() {
    let mut state = realm("Peasant Revolt");
    let elite = summon_token_at(&mut state, "Greater Blood Demon", 1, 5, Region::Surface).unwrap();
    let ord = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    let unique_site = card_by_name("Vaults of Zul").unwrap();
    state.sites[6] = Some(Site::played(unique_site, 1, 6));

    cast_untargeted(&mut state);

    assert!(state.unit_index(elite).is_none());
    assert!(state.unit_index(ord).is_some());
    assert!(state.sites[6].unwrap().is_rubble);
    assert!(!state.sites[5].unwrap().is_rubble);
}

#[test]
fn deliverance_banishes_nearby_evil_minions() {
    let mut state = realm("Deliverance");
    let near_evil =
        summon_token_at(&mut state, "Lesser Blood Demon", 1, 1, Region::Surface).unwrap();
    let far_evil =
        summon_token_at(&mut state, "Lesser Blood Demon", 1, 10, Region::Surface).unwrap();
    let near_good = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();

    cast_untargeted(&mut state);

    assert!(state.unit_index(near_evil).is_none());
    assert!(state.unit_index(far_evil).is_some());
    assert!(state.unit_index(near_good).is_some());
}

#[test]
fn sjaelstrom_banishes_nearby_spirits_and_auras_and_draws_spells() {
    let mut state = realm("Sjaelström");
    let before_hand = state.players[0].hand.len() - 1;
    let spirit = summon_token_at(&mut state, "Cloud Spirit", 1, 1, Region::Surface).unwrap();
    let soldier = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let aura = card_by_name("Acid Rain").unwrap();
    let aura_id = state.alloc_id();
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner: 1,
        id: aura_id,
        card: aura,
        controller: 1,
        sq_mask: 1 << 1,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });

    cast_untargeted(&mut state);

    assert!(state.unit_index(spirit).is_none());
    assert!(state.unit_index(soldier).is_some(), "only Spirits");
    assert!(state.auras.is_empty());
    assert_eq!(state.players[0].hand.len(), before_hand + 2);
}

#[test]
fn freeze_and_frost_nova_disable_until_controllers_next_turn() {
    let mut state = realm("Freeze");
    let caster_id = state.players[0].avatar_unit_id;
    let target = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: Some(target),
        },
    )
    .unwrap();
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());

    // Advance to player 1's turn: still disabled.
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());

    // Advance back to player 0's turn: disable expires!
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    assert!(!state.units[state.unit_index(target).unwrap()].is_disabled());

    // Now test Frost Nova.
    state.players[0].hand.push(card_by_name("Frost Nova").unwrap());
    state.gain_mana(0, 10);
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let far_enemy = summon_token_at(&mut state, "Foot Soldier", 1, 10, Region::Surface).unwrap();
    let nova_idx = state.players[0].hand.len() as u8 - 1;
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: nova_idx,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    )
    .unwrap();
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());
    assert!(!state.units[state.unit_index(ally).unwrap()].is_disabled());
    assert!(!state.units[state.unit_index(far_enemy).unwrap()].is_disabled());
}

#[test]
fn sleep_disables_until_unit_takes_damage() {
    let mut state = realm("Sleep");
    let caster_id = state.players[0].avatar_unit_id;
    let target = summon_token_at(&mut state, "Ancient Dragon", 1, 1, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: Some(target),
        },
    )
    .unwrap();
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());

    // Survives turn cycle still asleep.
    apply(&mut state, 0, Action::EndTurn).unwrap();
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());

    // Taking damage wakes it up.
    state.players[0].hand.push(card_by_name("Zap!").unwrap());
    state.gain_mana(0, 10);
    let zap_idx = state.players[0].hand.len() as u8 - 1;
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: zap_idx,
            caster_id,
            target_sq: None,
            target_unit: Some(target),
        },
    )
    .unwrap();
    assert!(!state.units[state.unit_index(target).unwrap()].is_disabled());
}

#[test]
fn psionic_blast_damages_and_disables_minions_here() {
    let mut state = realm("Psionic Blast");
    let here_big = summon_token_at(&mut state, "Ancient Dragon", 1, 0, Region::Surface).unwrap();
    let here_small = summon_token_at(&mut state, "Foot Soldier", 1, 0, Region::Surface).unwrap();
    let elsewhere = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();

    cast_untargeted(&mut state);

    assert!(state.unit_index(here_small).is_none());
    let big = &state.units[state.unit_index(here_big).unwrap()];
    assert_eq!(big.damage, 1);
    assert!(big.is_disabled());
    assert!(!state.units[state.unit_index(elsewhere).unwrap()].is_disabled());
}

#[test]
fn hellfire_destroys_subsurface_then_damages_surface_minions() {
    let mut state = realm("Hellfire");
    let burrowed = summon_token_at(&mut state, "Sand Worm", 1, 5, Region::Underground).unwrap();
    let surface_small = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    let surface_big =
        summon_token_at(&mut state, "Ancient Dragon", 1, 5, Region::Surface).unwrap();

    cast_untargeted(&mut state);

    assert!(state.unit_index(burrowed).is_none());
    assert!(state.unit_index(surface_small).is_none());
    assert_eq!(state.units[state.unit_index(surface_big).unwrap()].damage, 2);
}

#[test]
fn incinerate_targets_near_caster_or_allied_dragon_and_skips_caster() {
    let mut state = realm("Incinerate");
    let caster_id = state.players[0].avatar_unit_id;
    let dragon = summon_token_at(&mut state, "Ancient Dragon", 0, 10, Region::Surface).unwrap();
    let victim = summon_token_at(&mut state, "Greater Blood Demon", 1, 11, Region::Surface).unwrap();

    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(11),
            target_unit: None,
        },
    )
    .unwrap();

    assert_eq!(state.units[state.unit_index(victim).unwrap()].damage, 4);
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    assert_eq!(state.units[state.unit_index(dragon).unwrap()].damage, 0);
}

#[test]
fn divine_intervention_sets_life_even_when_already_healthy() {
    let mut state = realm("Divine Intervention");
    cast_untargeted(&mut state);
    let avatar = state.avatar_of(0).unwrap();
    assert_eq!((avatar.life, avatar.deaths_door), (1, false));
}

#[test]
fn lifewish_and_divine_intervention_update_avatar_life() {
    let mut state = realm("Lifewish");
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    let av1 = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[av0].life = 5;
    state.units[av1].life = 12;
    cast_untargeted(&mut state);
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    assert_eq!(state.avatar_of(1).unwrap().life, 20);

    // Divine Intervention removes Death's Door and sets life to 1.
    state.players[0].hand.push(card_by_name("Divine Intervention").unwrap());
    state.gain_mana(0, 10);
    {
        let av = &mut state.units[av0];
        av.life = 0;
        av.deaths_door = true;
    }
    let idx = state.players[0].hand.len() as u8 - 1;
    let caster_id = state.players[0].avatar_unit_id;
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: idx,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    )
    .unwrap();
    let av = state.avatar_of(0).unwrap();
    assert!(!av.deaths_door);
    assert_eq!(av.life, 1);
}

#[test]
fn occult_ritual_grants_mana_per_allied_spellcaster_here() {
    let mut state = realm("Occult Ritual");
    let apprentice = summon_token_at(&mut state, "Apprentice Wizard", 0, 0, Region::Surface).unwrap();
    let _far = summon_token_at(&mut state, "Apprentice Wizard", 0, 1, Region::Surface).unwrap();
    assert!(state.unit_index(apprentice).is_some());
    let before = state.available_mana(0);
    cast_untargeted(&mut state);
    // Avatar + 1 Apprentice Wizard at sq 0 = 2 allied Spellcasters -> +4 mana (minus cost 1 = +3 net).
    let cost = card_by_name("Occult Ritual").unwrap().def().cost.unwrap() as u16;
    assert_eq!(state.available_mana(0), before - cost + 4);
}

#[test]
fn kings_council_and_unlikely_alliance_draw_declared_cards() {
    let mut state = realm("King's Council");
    state.players[0].spellbook.extend([
        card_by_name("Zap!").unwrap(),
        card_by_name("Zap!").unwrap(),
        card_by_name("Zap!").unwrap(),
    ]);
    let _u = summon_token_at(&mut state, "Caelestis", 0, 1, Region::Surface).unwrap();
    let _o = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    // Caelestis is Unique (Elementalist is Exceptional) => 1 card.
    cast_untargeted(&mut state);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), 1);

    // Unlikely Alliance: Ordinary (Foot Soldier) + Unique (Caelestis) = 2 rarities.
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name("Unlikely Alliance").unwrap());
    state.players[0].spellbook.extend([
        card_by_name("Zap!").unwrap(),
        card_by_name("Zap!").unwrap(),
    ]);
    state.gain_mana(0, 10);
    cast_untargeted(&mut state);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), 2);
}

#[test]
fn guards_and_raise_militia_summon_tokens_to_matching_sites() {
    let mut state = realm("Guards!");
    // Avatar at sq 0: nearby sites are 0, 1, 5, 6 (4 sites).
    cast_untargeted(&mut state);
    let foot_soldiers = state
        .units
        .iter()
        .filter(|u| u.controller == 0 && u.card.def().name == "Foot Soldier")
        .count();
    assert_eq!(foot_soldiers, 4);

    // Raise Militia: allied sites bordering enemy sites.
    state.sites[1].as_mut().unwrap().controller = 1;
    state.players[0].hand.push(card_by_name("Raise Militia").unwrap());
    state.gain_mana(0, 10);
    cast_untargeted(&mut state);
    let skeletons = state
        .units
        .iter()
        .filter(|u| u.controller == 0 && u.card.def().name == "Skeleton")
        .count();
    // Sites 0, 2, 6 border site 1.
    assert_eq!(skeletons, 3);
}

#[test]
fn landmass_draws_site_and_allows_playing_land_site() {
    let mut state = realm("Landmass");
    state.sites[7] = None;
    let valley = card_by_name("Valley").unwrap();
    state.players[0].atlas.push(valley);
    cast_untargeted(&mut state);
    assert!(state.players[0].hand.contains(&valley));
    apply(&mut state, 0, Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx: 0, sq: 7 }) }).unwrap();
    assert_eq!(state.sites[7].unwrap().card, valley);
}

fn landmass_with_silence(void: u8) -> (GameState, u16) {
    use sorcery_engine::grid::bit;

    let mut state = realm("Landmass");
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].card = card_by_name("Enchantress").unwrap();
    state.sites[usize::from(void)] = None;
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card_by_name("Silence").unwrap(),
        controller: 0,
        owner: 0,
        sq_mask: bit(6) | bit(7) | bit(11) | bit(12),
        entered_turn: 1,
        entered_at: 1,
        border: None,
        animation: None,
        copied_from: None,
        mesmerism: None,
    });
    let mana = state.available_mana(0);
    cast_untargeted(&mut state);
    assert_eq!(state.available_mana(0), mana - 3);
    assert!(state.players[0].hand.is_empty());
    (state, id)
}

#[test]
fn animated_silence_is_banished_before_landmass_can_fill_the_void() {
    let (mut state, id) = landmass_with_silence(7);
    apply(&mut state, 0, Action::AnimateAura { aura_id: Some(id) }).unwrap();
    let silence = card_by_name("Silence").unwrap();
    let valley = card_by_name("Valley").unwrap();
    assert!(state.players[0].hand.contains(&valley));
    assert!(state.players[0].banished.contains(&silence));
    assert!(state.unit_index(id).is_none());
    assert!(!state.auras.iter().any(|a| a.id == id));

    for placement in [None, Some(Placement::Hand { hand_idx: 0, sq: 7 })] {
        let mut branch = state.clone();
        apply(&mut branch, 0, Action::ChoosePlacement { placement }).unwrap();
        assert_eq!(branch.sites[7].map(|s| s.card), placement.map(|_| valley));
        assert!(branch.players[0].banished.contains(&silence));
    }
}

#[test]
fn landmass_leaves_unanimated_silence_and_animated_silence_outside_the_void() {
    for (void, animate) in [(7, false), (8, true)] {
        let (mut state, id) = landmass_with_silence(void);
        let aura_id = animate.then_some(id);
        apply(&mut state, 0, Action::AnimateAura { aura_id }).unwrap();
        let placement = Some(Placement::Hand {
            hand_idx: 0,
            sq: void,
        });
        apply(&mut state, 0, Action::ChoosePlacement { placement }).unwrap();
        assert!(state.auras.iter().any(|a| a.id == id));
        assert_eq!(state.unit_index(id).is_some(), animate);
    }
}

#[test]
fn font_of_life_heals_allies_by_body_of_water_size() {
    let mut state = realm("Font of Life");
    // Water sites are 0, 1, 2, 3 (4 connected water sites).
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].life = 10;
    let wounded = summon_token_at(&mut state, "Ancient Dragon", 0, 2, Region::Surface).unwrap();
    let wounded_idx = state.unit_index(wounded).unwrap();
    state.units[wounded_idx].damage = 5;
    let land_ally = summon_token_at(&mut state, "Ancient Dragon", 0, 5, Region::Surface).unwrap();
    let land_idx = state.unit_index(land_ally).unwrap();
    state.units[land_idx].damage = 5;

    cast_untargeted(&mut state);

    assert_eq!(state.avatar_of(0).unwrap().life, 14);
    assert_eq!(state.units[state.unit_index(wounded).unwrap()].damage, 1);
    assert_eq!(state.units[state.unit_index(land_ally).unwrap()].damage, 5);
}

#[test]
fn font_of_life_applies_healing_modifiers_per_recipient_without_negative_damage() {
    for (rivers, gain) in [(1, 1), (2, 0), (0, 3)] {
        let mut state = realm("Font of Life");
        // A body of three sites. Each River halves the amount before damage is removed.
        state.sites[3] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 3));
        for sq in 8..8 + rivers {
            state.sites[sq as usize] =
                Some(Site::played(card_by_name("River of Blood").unwrap(), 1, sq));
        }
        let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[avatar].life = 10;
        let [wounded, protected, unhurt] = [1, 2, 1].map(|sq| {
            summon_token_at(&mut state, "Ten-tonne Slug", 0, sq, Region::Surface).unwrap()
        });
        for id in [wounded, protected] {
            let i = state.unit_index(id).unwrap();
            state.units[i].damage = 5;
        }
        sorcery_engine::effects::conjure_artifact_for(
            &mut state,
            "Key to the City",
            0,
            2,
            Region::Surface,
            Some(protected),
        );

        cast_untargeted(&mut state);
        let damage = |id| state.units[state.unit_index(id).unwrap()].damage;
        assert_eq!(state.avatar_of(0).unwrap().life, 10 + gain);
        assert_eq!(damage(wounded), 5 - gain);
        assert_eq!(damage(protected), 2);
        assert_eq!(damage(unhurt), 0);
    }
}

#[test]
fn sphere_prevents_full_and_numeric_healing_but_river_only_reduces_numeric_healing() {
    for spell in ["Font of Life", "Lifewish"] {
        for covered in [0, 1] {
            let mut state = realm(spell);
            state.sites[8] = Some(Site::played(card_by_name("River of Blood").unwrap(), 1, 8));
            for (player, sq) in [(0, 0), (1, 12)] {
                let i = state
                    .unit_index(state.players[player].avatar_unit_id)
                    .unwrap();
                state.units[i].sq = sq;
                state.units[i].life = 9;
            }
            let id = state.alloc_id();
            let anchor = if covered == 0 { 0 } else { 12 };
            state.auras.push(Aura {
                animation: None,
                copied_from: None,
                mesmerism: None,
                owner: 1,
                id,
                card: card_by_name("Sphere of Animosity").unwrap(),
                controller: 1,
                sq_mask: (0b11 | (0b11 << 5)) << anchor,
                entered_turn: 1,
                entered_at: 1,
                border: None,
            });

            cast_untargeted(&mut state);
            assert_eq!(state.avatar_of(covered).unwrap().life, 9, "{spell}");
            // Lifewish fully heals the unblocked avatar. Font heals only allies,
            // and four connected Ponds give two life while the River is active.
            let other = if spell == "Lifewish" {
                20
            } else if covered == 1 {
                11
            } else {
                9
            };
            assert_eq!(state.avatar_of(1 - covered).unwrap().life, other, "{spell}");
        }
    }
}

#[test]
fn witching_hour_buffs_evil_spellcaster_and_spirit_allies() {
    let mut state = realm("Witching Hour");
    let demon = summon_token_at(&mut state, "Lesser Blood Demon", 0, 1, Region::Surface).unwrap();
    let spirit = summon_token_at(&mut state, "Cloud Spirit", 0, 1, Region::Surface).unwrap();
    let mortal = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();

    cast_untargeted(&mut state);

    assert_eq!(state.units[state.unit_index(demon).unwrap()].temp_power, 1);
    assert!(state.unit_keywords(&state.units[state.unit_index(demon).unwrap()]).has(Keywords::AIRBORNE));
    assert_eq!(state.units[state.unit_index(spirit).unwrap()].temp_power, 1);
    assert_eq!(state.units[state.unit_index(mortal).unwrap()].temp_power, 0);
}

#[test]
fn cast_into_exile_shuffles_target_minion_on_allied_site_into_spellbook() {
    let mut state = realm("Cast into Exile");
    let caster_id = state.players[0].avatar_unit_id;
    let vanguard = card_by_name("Vanguard Knights").unwrap();
    let on_allied = summon_token_at(&mut state, "Vanguard Knights", 1, 1, Region::Surface).unwrap();
    state.sites[5].as_mut().unwrap().controller = 1;
    let on_enemy = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();

    let cast = |unit| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: Some(unit),
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(on_enemy)));
    apply(&mut state, 0, cast(on_allied)).unwrap();

    assert!(state.unit_index(on_allied).is_none());
    assert!(state.players[1].spellbook.contains(&vanguard));
}
