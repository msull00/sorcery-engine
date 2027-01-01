use sorcery_engine::session::Player;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckChoice, DeckSpec, apply_action_with, check_state_based_with,
    create_game_in_format, strike_unit,
};
use sorcery_engine::grid::{Region, bit};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let idx = state.unit_index(id).unwrap();
    &mut state.units[idx]
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        let diff = (current - amount) as u8;
        state.pay_mana(player, diff);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = if sq < 3 { "Avalon" } else { "Valley" };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[19].as_mut().unwrap().controller = 1;
    let p0_av = state.players[0].avatar_unit_id;
    let p1_av = state.players[1].avatar_unit_id;
    unit_mut(&mut state, p0_av).sq = 0;
    unit_mut(&mut state, p1_av).sq = 19;
    state.players[0].hand.clear();
    state.players[1].hand.clear();
    set_mana(&mut state, 0, 20);
    set_mana(&mut state, 1, 20);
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

fn cast_minion(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    apply(
        state,
        player,
        Action::CastMinion {
            hand_idx,
            sq,
            region: Region::Surface,
        },
    )
    .unwrap();
    state.units.last().unwrap().id
}

#[test]
fn master_necromancer_summons_skeletons_to_adjacent_sites_only() {
    let mut state = realm();
    state.sites[7] = None;
    // Codex, Rubble: "treated the same as any other site".
    state.sites[1].as_mut().unwrap().is_rubble = true;
    let _mn = cast_minion(&mut state, 0, "Master Necromancer", 6);
    let skel = card("Skeleton");
    for sq in [1u8, 5, 11] {
        assert!(
            state.units.iter().any(|u| u.card == skel && u.sq == sq),
            "expected Skeleton at sq {sq}"
        );
    }
    assert!(!state.units.iter().any(|u| u.card == skel && (u.sq == 6 || u.sq == 7)));
}

#[test]
fn novice_necromancer_summons_skeleton_here() {
    let mut state = realm();
    let _nn = cast_minion(&mut state, 0, "Novice Necromancer", 6);
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6));
}

#[test]
fn nightwatchmen_wards_its_site_on_genesis() {
    let mut state = realm();
    assert!(!state.sites[6].unwrap().ward);
    let _nw = cast_minion(&mut state, 0, "Nightwatchmen", 6);
    assert!(state.sites[6].unwrap().ward);
}

#[test]
fn sacred_scarabs_deathrite_deals_3_damage_to_units_here() {
    let mut state = realm();
    let scarabs = summon_token_at(&mut state, "Sacred Scarabs", 0, 6, Region::Surface).unwrap();
    let bystander = summon_token_at(&mut state, "Monks of Kobalsa", 1, 6, Region::Surface).unwrap();
    let adjacent = summon_token_at(&mut state, "Monks of Kobalsa", 1, 7, Region::Surface).unwrap();
    unit_mut(&mut state, scarabs).damage = 10;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.unit_index(scarabs).is_none());
    assert_eq!(state.units[state.unit_index(bystander).unwrap()].damage, 3);
    assert_eq!(state.units[state.unit_index(adjacent).unwrap()].damage, 0);
}

#[test]
fn static_servant_genesis_deals_1_damage_to_other_units_here() {
    let mut state = realm();
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let servant = cast_minion(&mut state, 0, "Static Servant", 6);
    assert_eq!(state.units[state.unit_index(other).unwrap()].damage, 1);
    assert_eq!(state.units[state.unit_index(servant).unwrap()].damage, 0);
}

#[test]
fn maiden_mother_crone_genesis_ability_and_deathrite() {
    let mut state = realm();
    let p0_av = state.players[0].avatar_unit_id;
    let p1_av = state.players[1].avatar_unit_id;
    unit_mut(&mut state, p0_av).life = 15;
    let mmc = cast_minion(&mut state, 0, "Maiden, Mother, Crone", 6);
    assert_eq!(state.units[state.unit_index(p0_av).unwrap()].life, 18);

    set_mana(&mut state, 0, 6);
    let before_hand = state.players[0].hand.len();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: mmc,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    )
    .unwrap();
    assert_eq!(state.available_mana(0), 3);
    assert_eq!(state.players[0].hand.len(), before_hand + 1);

    unit_mut(&mut state, mmc).damage = 10;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert_eq!(state.units[state.unit_index(p1_av).unwrap()].life, 17);
}

#[test]
fn vril_revenant_ability_adds_temp_power() {
    let mut state = realm();
    let vril = summon_token_at(&mut state, "Vril Revenant", 0, 6, Region::Surface).unwrap();
    let base = state.unit_attack(&state.units[state.unit_index(vril).unwrap()]);
    set_mana(&mut state, 0, 3);
    for _ in 0..2 {
        apply(
            &mut state,
            0,
            Action::ActivateAbility {
                source_id: vril,
                ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
            },
        )
        .unwrap();
    }
    assert_eq!(
        state.unit_attack(&state.units[state.unit_index(vril).unwrap()]),
        base + 2
    );
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert_eq!(
        state.unit_attack(&state.units[state.unit_index(vril).unwrap()]),
        base
    );
}

#[test]
fn queen_guinevere_untaps_allied_minion_once_per_turn() {
    let mut state = realm();
    let queen = summon_token_at(&mut state, "Queen Guinevere", 0, 6, Region::Surface).unwrap();
    let ally1 = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let ally2 = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
    unit_mut(&mut state, ally1).tapped = true;
    unit_mut(&mut state, ally2).tapped = true;
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: queen,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(ally1) },
        },
    )
    .unwrap();
    assert!(!state.units[state.unit_index(ally1).unwrap()].tapped);
    assert!(
        apply(
            &mut state,
            0,
            Action::ActivateAbility {
                source_id: queen,
                ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(ally2) },
            },
        )
        .is_err()
    );
}

#[test]
fn willing_tribute_sacrifices_self_to_untap_adjacent_evil_ally() {
    let mut state = realm();
    let tribute = summon_token_at(&mut state, "Willing Tribute", 0, 6, Region::Surface).unwrap();
    sorcery_engine::effects::grant_ward(&mut state, tribute);
    let evil_adj = summon_token_at(&mut state, "Skeleton", 0, 7, Region::Surface).unwrap();
    let non_evil_adj = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, evil_adj).tapped = true;
    unit_mut(&mut state, non_evil_adj).tapped = true;

    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(!legal.contains(&Action::ActivateAbility {
        source_id: tribute,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(non_evil_adj) },
    }));
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: tribute,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(evil_adj) },
        },
    )
    .unwrap();
    assert!(state.unit_index(tribute).is_none());
    assert!(!state.units[state.unit_index(evil_adj).unwrap()].tapped);
}

#[test]
fn spearmarshal_acquires_lance_token_once_per_turn() {
    let mut state = realm();
    let sm = summon_token_at(&mut state, "Spearmarshal", 0, 6, Region::Surface).unwrap();
    let base = state.unit_attack(&state.units[state.unit_index(sm).unwrap()]);
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: sm,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    )
    .unwrap();
    assert!(
        state
            .artifacts
            .iter()
            .any(|a| a.card == card("Lance") && a.carried_by == Some(sm))
    );
    let target = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    strike_unit(&mut state, sm, target);
    assert_eq!(state.units[state.unit_index(target).unwrap()].damage, base + 1);
    assert!(
        !state
            .artifacts
            .iter()
            .any(|a| a.card == card("Lance") && a.carried_by == Some(sm))
    );
}

#[test]
fn sir_tom_thumb_and_ninth_legion_return_to_hand_on_deathrite() {
    let mut state = realm();
    let tom = cast_minion(&mut state, 0, "Sir Tom Thumb", 1);
    unit_mut(&mut state, tom).damage = 10;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.players[0].hand.contains(&card("Sir Tom Thumb")));
    assert!(state.players[0].cemetery.is_empty());

    let legion = cast_minion(&mut state, 0, "The Ninth Legion", 4);
    unit_mut(&mut state, legion).damage = 10;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.players[0].hand.contains(&card("The Ninth Legion")));
    assert!(state.players[0].cemetery.is_empty());
}

#[test]
fn sir_morien_summons_foot_soldiers_and_blocks_enemy_projectiles() {
    let mut state = realm();
    let morien = cast_minion(&mut state, 0, "Sir Morien", 6);
    let soldiers = state
        .units
        .iter()
        .filter(|u| u.card == card("Foot Soldier") && u.sq == 6)
        .count();
    assert_eq!(soldiers, 2);

    let shooter = summon_token_at(&mut state, "Sissi Marksmen", 1, 5, Region::Surface).unwrap();
    let behind = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    state.active_player = 1;
    unit_mut(&mut state, shooter).entered_turn = 1;
    apply(
        &mut state,
        1,
        Action::ShootRanged {
            unit_id: shooter,
            direction: CardinalDirection::East,
        },
    )
    .unwrap();
    assert_eq!(state.units[state.unit_index(morien).unwrap()].damage, 0);
    assert_eq!(state.units[state.unit_index(behind).unwrap()].damage, 0);
}

#[test]
fn sir_ironside_gains_3_power_only_on_enemy_turn() {
    let mut state = realm();
    let ironside = summon_token_at(&mut state, "Sir Ironside", 0, 6, Region::Surface).unwrap();
    let base = i16::from(card("Sir Ironside").def().attack.unwrap());
    assert_eq!(state.unit_attack(&state.units[state.unit_index(ironside).unwrap()]), base);
    state.active_player = 1;
    assert_eq!(
        state.unit_attack(&state.units[state.unit_index(ironside).unwrap()]),
        base + 3
    );
}

#[test]
fn wolpertinger_gains_power_for_each_dead_beast() {
    let mut state = realm();
    let wolp = summon_token_at(&mut state, "Wolpertinger", 0, 6, Region::Surface).unwrap();
    let base = i16::from(card("Wolpertinger").def().attack.unwrap());
    state.players[0].cemetery.push(card("Brown Bears"));
    state.players[0].cemetery.push(card("Polar Bears"));
    state.players[0].cemetery.push(card("Foot Soldier"));
    assert_eq!(
        state.unit_attack(&state.units[state.unit_index(wolp).unwrap()]),
        base + 2
    );
}

#[test]
fn profane_and_revered_revenant_have_zero_power_without_condition() {
    fn stats(state: &GameState, id: u16) -> (i16, i16) {
        state.effective_stats(&state.units[state.unit_index(id).unwrap()])
    }
    for player in [0, 1] {
        let mut state = realm();
        let profane = summon_token_at(&mut state, "Profane Revenant", player, 6, Region::Surface).unwrap();
        let revered = summon_token_at(&mut state, "Revered Revenant", player, 13, Region::Surface).unwrap();
        for id in [profane, revered] {
            assert_eq!(stats(&state, id), (0, 0));
            // Power is set before it's added to.
            unit_mut(&mut state, id).power_mod = 1;
            assert_eq!(stats(&state, id), (1, 1));
            unit_mut(&mut state, id).silenced = true;
            assert_eq!(stats(&state, id), (4, 4));
            unit_mut(&mut state, id).silenced = false;
            unit_mut(&mut state, id).power_mod = 0;
        }

        // Square 7 borders only the first source, 12 only the second.
        let evil = summon_token_at(&mut state, "Skeleton", 1 - player, 7, Region::Surface).unwrap();
        let ward = summon_token_at(&mut state, "Foot Soldier", 1 - player, 12, Region::Surface).unwrap();
        unit_mut(&mut state, ward).ward = true;
        assert_eq!(stats(&state, profane), (0, 0));
        assert_eq!(stats(&state, revered), (0, 0));
        unit_mut(&mut state, evil).controller = player;
        unit_mut(&mut state, ward).controller = player;
        assert_eq!(stats(&state, profane), (3, 3));
        assert_eq!(stats(&state, revered), (3, 3));
        unit_mut(&mut state, ward).disabled = true;
        assert_eq!(stats(&state, revered), (0, 0));
        unit_mut(&mut state, ward).disabled = false;
        unit_mut(&mut state, evil).sq = 12;
        unit_mut(&mut state, ward).sq = 7;
        assert_eq!(stats(&state, profane), (0, 0));
        assert_eq!(stats(&state, revered), (0, 0));

        let site = state.sites[14].as_mut().unwrap();
        site.ward = true;
        site.controller = 1 - player;
        assert_eq!(stats(&state, revered), (0, 0));
        state.sites[14].as_mut().unwrap().controller = player;
        assert_eq!(stats(&state, revered), (3, 3));
        state.sites[14].as_mut().unwrap().is_rubble = true;
        assert_eq!(stats(&state, revered), (0, 0));
    }
}

#[test]
fn area_auras_raise_a_revenant_from_zero_to_one() {
    for (aura, revenant) in [
        ("Crusade", "Revered Revenant"),
        ("Jihad", "Profane Revenant"),
    ] {
        let mut state = realm();
        let id = summon_token_at(&mut state, revenant, 0, 6, Region::Surface).unwrap();
        let aura_id = state.alloc_id();
        state.auras.push(sorcery_engine::state::Aura {
            mesmerism: None,
            id: aura_id,
            card: card(aura),
            owner: 0,
            controller: 0,
            sq_mask: bit(6),
            entered_turn: 1,
            entered_at: 1,
            border: None,
            animation: None,
            copied_from: None,
        });
        assert_eq!(state.effective_stats(&state.units[state.unit_index(id).unwrap()]), (1, 1), "{aura}");
    }
}

#[test]
fn nanurluk_gains_charge_with_bear_or_site_in_cemetery() {
    let mut state = realm();
    let nan = summon_token_at(&mut state, "Nanurluk", 0, 6, Region::Surface).unwrap();
    assert!(!state.unit_keywords(&state.units[state.unit_index(nan).unwrap()]).has(Keywords::CHARGE));
    for name in ["Valley", "Brown Bears", "Polar Bears", "Bruin", "Bearserker", "Arctic Fox"] {
        state.players[0].cemetery.push(card(name));
        let keywords = state.unit_keywords(&state.units[state.unit_index(nan).unwrap()]);
        assert_eq!(keywords.has(Keywords::CHARGE), name != "Arctic Fox", "{name}");
        state.players[0].cemetery.pop();
    }
}

#[test]
fn the_white_death_has_lethal_only_while_stealthed() {
    let mut state = realm();
    let wd = summon_token_at(&mut state, "The White Death", 0, 6, Region::Surface).unwrap();
    assert!(state.unit_keywords(&state.units[state.unit_index(wd).unwrap()]).has(Keywords::LETHAL));
    unit_mut(&mut state, wd).stealth = false;
    assert!(!state.unit_keywords(&state.units[state.unit_index(wd).unwrap()]).has(Keywords::LETHAL));
}

#[test]
fn saracen_raiders_scout_and_weathered_trunks_cast_locations() {
    let mut state = realm();
    state.sites[10].as_mut().unwrap().controller = 1;
    state.sites[11].as_mut().unwrap().controller = 1;
    let _enemy = summon_token_at(&mut state, "Foot Soldier", 1, 11, Region::Surface).unwrap();
    let _enemy_on_own = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();

    state.players[0].hand.push(card("Saracen Scout"));
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(legal.contains(&Action::CastMinion { hand_idx: 0, sq: 10, region: Region::Surface }));
    assert!(!legal.contains(&Action::CastMinion { hand_idx: 0, sq: 11, region: Region::Surface }));

    assert!(legal.contains(&Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface }), "an own site stays legal");

    state.players[0].hand = vec![card("Saracen Raiders")];
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(legal.contains(&Action::CastMinion { hand_idx: 0, sq: 10, region: Region::Surface }));
    assert!(!legal.contains(&Action::CastMinion { hand_idx: 0, sq: 11, region: Region::Surface }));

    state.players[0].hand = vec![card("Weathered Trunks")];
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(legal.contains(&Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface }));
    assert!(!legal.contains(&Action::CastMinion { hand_idx: 0, sq: 5, region: Region::Surface }));
}

fn special_site_cast(sq: u8, region: Region) -> Action {
    Action::CastMinion {
        hand_idx: 0,
        sq,
        region,
    }
}

fn special_site_realm(name: &str) -> GameState {
    let mut state = realm();
    state.sites.fill(None);
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[6] = Some(Site::played(card("Valley"), 0, 6));
    state.sites[19] = Some(Site::played(card("Valley"), 1, 19));
    state.players[0].hand = vec![card(name)];
    state
}

#[test]
fn special_sites_trunks_needs_an_enemy_on_allied_land_to_burrow() {
    let mut state = special_site_realm("Weathered Trunks");
    state.sites[6] = Some(Site::played(card("Kingdom of Agartha"), 0, 6));
    let enemy = state.players[1].avatar_unit_id;
    unit_mut(&mut state, enemy).sq = 6;
    set_mana(&mut state, 0, 4);
    let surface = special_site_cast(6, Region::Surface);
    let below = special_site_cast(6, Region::Underground);
    let actions = state.actions(Player::P0);
    assert!(actions.contains(&surface));
    assert!(!actions.contains(&below));

    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    unit_mut(&mut state, enemy).sq = 19;
    let actions = state.actions(Player::P0);
    for sq in [6, 19] {
        for region in [Region::Surface, Region::Underground] {
            assert!(!actions.contains(&special_site_cast(sq, region)));
        }
    }

    unit_mut(&mut state, enemy).sq = 6;
    let actions = state.actions(Player::P0);
    assert!(actions.contains(&surface));
    assert!(actions.contains(&below));
    apply(&mut state, 0, below).unwrap();
    assert!(
        state
            .units
            .iter()
            .any(|u| u.card == card("Weathered Trunks")
                && u.sq == 6
                && u.region == Region::Underground)
    );
}

fn check_any_site(name: &str) {
    let mut state = special_site_realm(name);
    set_mana(&mut state, 0, 5);
    let below = special_site_cast(19, Region::Underground);
    let actions = state.actions(Player::P0);
    assert!(actions.contains(&special_site_cast(19, Region::Surface)));
    assert!(!actions.contains(&below));
    state.sites[7] = Some(Site::played(card("Kingdom of Agartha"), 0, 7));
    let actions = state.actions(Player::P0);
    assert!(!actions.contains(&special_site_cast(0, Region::Underground)));
    assert!(!actions.contains(&special_site_cast(0, Region::Underwater)));
    assert!(actions.contains(&below));
    apply(&mut state, 0, below).unwrap();
    assert!(
        state
            .units
            .iter()
            .any(|u| u.card == card(name) && u.sq == 19 && u.region == Region::Underground)
    );
}

#[test]
fn special_sites_fey_changeling_can_burrow_under_enemy_land() {
    check_any_site("Fey Changeling");
}

#[test]
fn special_sites_roaming_monster_can_burrow_under_enemy_land() {
    check_any_site("Roaming Monster");
}

#[test]
fn special_sites_keep_hellmouth_burrowing_local_to_nearby_evil_minions() {
    let mut state = special_site_realm("Fey Changeling");
    state.sites[18] = Some(Site::played(card("Hellmouth"), 0, 18));
    set_mana(&mut state, 0, 5);
    let below = special_site_cast(19, Region::Underground);
    assert!(!state.actions(Player::P0).contains(&below));
    state.players[0].hand = vec![card("Roaming Monster")];
    let actions = state.actions(Player::P0);
    assert!(!actions.contains(&special_site_cast(6, Region::Underground)));
    let mut flooded = state.clone();
    flooded.sites[18].as_mut().unwrap().flooded_at = Some(1);
    assert!(!flooded.actions(Player::P0).contains(&below));
    assert!(actions.contains(&below));
    apply(&mut state, 0, below).unwrap();
}

#[test]
fn special_sites_harbinger_marks_do_not_make_enemy_land_allied_underground() {
    use sorcery_engine::engine::{CastSource, CastTarget, MinionCost};
    use sorcery_engine::grid::Loc;

    let mut state = special_site_realm("Weathered Trunks");
    state.sites[7] = Some(Site::played(card("Kingdom of Agartha"), 0, 7));
    let caster_id = state.players[0].avatar_unit_id;
    unit_mut(&mut state, caster_id).card = card("Harbinger");
    state.harbinger_squares[0] = bit(6) | bit(7) | bit(19);
    set_mana(&mut state, 0, 3);
    let marked = |sq| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Minion {
            dest: Loc {
                sq,
                region: Region::Underground,
            },
            cost: MinionCost::MARKED,
        },
    };
    assert!(!state.actions(Player::P0).contains(&marked(19)));
    let enemy = state.players[1].avatar_unit_id;
    unit_mut(&mut state, enemy).sq = 6;
    assert!(state.actions(Player::P0).contains(&marked(6)));
    apply(&mut state, 0, marked(6)).unwrap();
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn white_knight_costs_2_less_when_behind_in_life() {
    let cast = Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface };
    for (name, costs) in [("White Knight", [3, 5, 5]), ("Black Knight", [5, 5, 3])] {
        for (life, cost) in [18, 19, 20].into_iter().zip(costs) {
            let mut state = realm();
            let own = state.players[0].avatar_unit_id;
            let other = state.players[1].avatar_unit_id;
            unit_mut(&mut state, own).life = life;
            unit_mut(&mut state, other).life = 19;
            state.players[0].hand = vec![card(name)];
            set_mana(&mut state, 0, cost - 1);
            assert!(!state.actions(Player::P0).contains(&cast), "{name} at {life} offered too cheaply");
            assert!(apply(&mut state, 0, cast).is_err());
            assert_eq!(state.available_mana(0), cost - 1);
            state.gain_mana(0, 1);
            assert!(state.actions(Player::P0).contains(&cast));
            apply(&mut state, 0, cast).unwrap();
            assert_eq!(state.available_mana(0), 0, "{name} at {life}");
        }
    }
}

#[test]
fn sawbones_heals_nearby_allied_minion_that_survives_damage() {
    let mut state = realm();
    let _sb = summon_token_at(&mut state, "Sawbones", 0, 6, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let attacker = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    strike_unit(&mut state, attacker, ally);
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 0);
}

#[test]
fn tide_naiads_floods_its_site() {
    let mut state = realm();
    assert_eq!(state.terrain_masks().water & bit(6), 0);
    let naiads = summon_token_at(&mut state, "Tide Naiads", 0, 6, Region::Surface).unwrap();
    assert_ne!(state.terrain_masks().water & bit(6), 0);
    unit_mut(&mut state, naiads).silenced = true;
    assert_eq!(state.terrain_masks().water & bit(6), 0);
}

#[test]
fn sir_bedivere_draws_at_start_of_turn_when_carrying_artifact() {
    let mut state = realm();
    let bed = summon_token_at(&mut state, "Sir Bedivere", 0, 6, Region::Surface).unwrap();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Lance"),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: Some(bed),
        tapped: false,
        facing: 0,
    });
    let before = state.players[0].hand.len();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    if expand_actions_with(&state, 1, &StaticScriptRegistry::build())
        .contains(&Action::DrawChoice { deck: DeckChoice::Spellbook })
    {
        apply(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    }
    apply(&mut state, 1, Action::EndTurn).unwrap();
    let p0_actions = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    if p0_actions.contains(&Action::DeclareDrawSplit { sites: 0 }) {
        apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    }
    let p0_actions = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    if p0_actions.contains(&Action::DrawChoice { deck: DeckChoice::Spellbook }) {
        apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    }
    assert_eq!(state.players[0].hand.len(), before + 1);
    // Drawing for a bearer must not schedule a skipped turn.
    for player in [0,1] {
        if expand_actions_with(&state, player, &StaticScriptRegistry::build())
            .contains(&Action::DrawChoice {deck:DeckChoice::Spellbook}) {
            apply(&mut state,player,Action::DrawChoice{deck:DeckChoice::Spellbook}).unwrap();
        }
        apply(&mut state,player,Action::EndTurn).unwrap();
    }
    assert_eq!(state.active_player,0);
}

#[test]
fn redcap_powries_dies_at_end_of_turn_unless_it_attacked() {
    let mut state = realm();
    let rp = summon_token_at(&mut state, "Redcap Powries", 0, 6, Region::Surface).unwrap();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.unit_index(rp).is_none());

    state.active_player = 0;
    state.turn = 5;
    let rp2 = summon_token_at(&mut state, "Redcap Powries", 0, 19, Region::Surface).unwrap();
    state.phase = sorcery_engine::state::Phase::Main;
    apply(&mut state, 0, Action::AttackSite { attacker_id: rp2, sq: 19 }).unwrap();
    if state.is_combat_pending() {
        let acts = expand_actions_with(&state, 1, &StaticScriptRegistry::build());
        if let Some(a) = acts.into_iter().find(|a| matches!(a, Action::Defend { units: 0 } | Action::PassDefenseResponses)) {
            apply(&mut state, 1, a).unwrap();
        }
    }
    if state.is_combat_pending() {
        let acts = expand_actions_with(&state, 1, &StaticScriptRegistry::build());
        if let Some(a) = acts.into_iter().find(|a| matches!(a, Action::Defend { units: 0 } | Action::PassDefenseResponses)) {
            apply(&mut state, 1, a).unwrap();
        }
    }
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.unit_index(rp2).is_some());
}

#[test]
fn phantasmal_shade_destroyed_when_struck_and_rowdy_boys_untaps_against_undead() {
    let mut state = realm();
    let shade = summon_token_at(&mut state, "Phantasmal Shade", 1, 6, Region::Surface).unwrap();
    let striker = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    strike_unit(&mut state, striker, shade);
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.unit_index(shade).is_none());

    let rowdy = summon_token_at(&mut state, "Rowdy Boys", 0, 7, Region::Surface).unwrap();
    let skel = summon_token_at(&mut state, "Skeleton", 1, 7, Region::Surface).unwrap();
    unit_mut(&mut state, rowdy).tapped = true;
    strike_unit(&mut state, rowdy, skel);
    assert!(!state.units[state.unit_index(rowdy).unwrap()].tapped);

    // A fight uses simultaneous contributions and can consume Ward. Even a
    // fully prevented strike must run the post-strike effects exactly once.
    for ward in [false, true] {
        let mut state = realm();
        let striker = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
        let shade = summon_token_at(&mut state, "Phantasmal Shade", 1, 6, Region::Surface).unwrap();
        unit_mut(&mut state, striker).entered_turn = 1;
        unit_mut(&mut state, shade).ward = ward;
        apply(&mut state, 0, Action::AttackUnit { attacker_id: striker, target_id: shade }).unwrap();
        assert!(state.unit_index(shade).is_none());

        let mut state = realm();
        let rowdy = summon_token_at(&mut state, "Rowdy Boys", 0, 7, Region::Surface).unwrap();
        let undead = summon_token_at(&mut state, "Skeleton", 1, 7, Region::Surface).unwrap();
        unit_mut(&mut state, rowdy).entered_turn = 1;
        // Keep the Undead type for the trigger, but allow the Skeleton to bear Ward.
        summon_token_at(&mut state, "Saint of Redemption", 0, 1, Region::Surface).unwrap();
        unit_mut(&mut state, undead).ward = ward;
        apply(&mut state, 0, Action::AttackUnit { attacker_id: rowdy, target_id: undead }).unwrap();
        assert!(!state.units[state.unit_index(rowdy).unwrap()].tapped);
        assert_eq!(state.unit_index(undead).is_some(), ward);
    }
}

#[test]
fn migrated_genesis_cards_have_no_script_owner_and_fire_once() {
    use sorcery_engine::effects::{HookKind, NoopRegistry, ScriptRegistry, TraceHit};

    let reg = StaticScriptRegistry::build();
    for name in [
        "Master Necromancer",
        "Novice Necromancer",
        "Nightwatchmen",
        "Static Servant",
        "Sir Morien",
        "Bane of Aventis",
        "Hemogoblin",
        "Full-tilt Goliaths",
        "Slumbering Giantess",
        "Virgin in Prayer",
        "Crucifix",
        "Scarecrow",
        "Shrine of the Dragonlord",
    ] {
        assert!(reg.genesis(card(name)).is_none(), "{name} should not register a script genesis");
    }

    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[6] = Some(Site::played(card("Avalon"), 0, 6));
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card("Novice Necromancer")];
    let mut trace: Vec<TraceHit> = Vec::new();
    apply_action_with::<true, _>(
        &mut state,
        0,
        Action::CastMinion { hand_idx: 0, sq: 6, region: Region::Surface },
        &NoopRegistry,
        &mut trace,
    )
    .unwrap();
    let hits: Vec<_> = trace
        .iter()
        .filter(|h| h.card == card("Novice Necromancer") && h.hook_kind == HookKind::Genesis)
        .collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].controller, 0);
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6));
}

#[test]
fn cemetery_bonuses_follow_zero_one_and_two_swaps_without_moving_cards() {
    for copies in 0..=2 {
        let mut state = realm();
        for sq in 0..copies {
            state.sites[sq] = Some(Site::played(card("Mismanaged Mortuary"), 0, sq as u8));
        }
        let pack = summon_token_at(&mut state, "Search Party", 0, 6, Region::Surface).unwrap();
        let beast = summon_token_at(&mut state, "Wolpertinger", 0, 7, Region::Surface).unwrap();
        let bear = summon_token_at(&mut state, "Nanurluk", 0, 8, Region::Surface).unwrap();
        state.sites[5] = Some(Site::played(card("Myrrh's Trophy Room"), 0, 5));
        let power = |state: &GameState, id| state.unit_attack(&state.units[state.unit_index(id).unwrap()]);
        let base = (power(&state, pack), power(&state, beast), state.source_mana(0));
        state.players[1].cemetery.extend(["Search Party", "Search Party", "Brown Bears", "Polar Bears"].map(card));
        state.players[0].cemetery.extend(["Ignis Rex", "Blink"].map(card));
        let swapped = copies == 1;
        assert_eq!(power(&state, pack), base.0 + if swapped { 2 } else { 0 });
        assert_eq!(power(&state, beast), base.1 + if swapped { 2 } else { 0 });
        assert_eq!(state.unit_keywords(&state.units[state.unit_index(bear).unwrap()]).has(Keywords::CHARGE), swapped);
        assert_eq!(state.source_mana(0), base.2 + u16::from(swapped));
        assert_eq!(state.players[0].cemetery.len(), 2);
        assert_eq!(state.players[1].cemetery.len(), 4);
    }
}
