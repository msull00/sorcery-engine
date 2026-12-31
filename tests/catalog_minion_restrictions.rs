use sorcery_engine::session::Player;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{banish_minion, kill_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, AttackTarget, CardinalDirection, DeckSpec, apply_action_with, check_state_based_with,
    create_game_in_format, strike_unit,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let idx = state.unit_index(id).unwrap();
    &mut state.units[idx]
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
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
        let name = match sq {
            1 => "River of Flame",
            2 => "Floodplain",
            3 => "Updraft Ridge",
            _ => "Valley",
        };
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

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

fn finish_combat(state: &mut GameState, defender: u8) {
    for _ in 0..4 {
        let acts = expand_actions_with(state, defender, &StaticScriptRegistry::build());
        if let Some(a) = acts
            .into_iter()
            .find(|a| matches!(a, Action::Defend { units: 0 } | Action::PassDefenseResponses))
        {
            apply(state, defender, a).unwrap();
        } else {
            break;
        }
    }
}

#[test]
fn board_evaluation_matches_individual_queries_across_changes() {
    fn compare(state: &GameState) {
        let view = sorcery_engine::ecs::query::BoardEvaluation::new(state);
        assert_eq!(view.terrain(), state.terrain_masks());
        for player in [0, 1] {
            assert_eq!(view.site_owner_mask(player), state.site_owner_mask(player));
        }
        for unit in &state.units {
            assert_eq!(view.effective_stats(unit), state.effective_stats(unit));
            assert_eq!(view.unit_keywords(unit), state.unit_keywords(unit));
        }
    }
    let mut state = realm();
    compare(&state);
    state.sites[4] = Some(Site::played(card("Hellmouth"), 1, 4));
    let team = summon_token_at(&mut state, "Dwarven Digging Team", 0, 6, Region::Surface).unwrap();
    let ruler = summon_token_at(&mut state, "Ruler of Thul", 0, 7, Region::Surface).unwrap();
    summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    summon_token_at(&mut state, "Ghoul", 1, 9, Region::Surface).unwrap();
    compare(&state);
    unit_mut(&mut state, team).controller = 1;
    unit_mut(&mut state, ruler).silenced = true;
    state.sites[4].as_mut().unwrap().is_rubble = true;
    compare(&state);
    unit_mut(&mut state, team).silenced = true;
    state.sites[10] = Some(Site::played(card("Kingdom of Agartha"), 0, 10));
    compare(&state);
}

#[test]
fn zeppelin_of_zealots_airborne_while_warded() {
    let mut state = realm();
    let zep = summon_token_at(&mut state, "Zeppelin of Zealots", 0, 6, Region::Surface).unwrap();
    assert!(state.unit_keywords(&state.units[state.unit_index(zep).unwrap()]).has(Keywords::WARD));
    assert!(state.unit_keywords(&state.units[state.unit_index(zep).unwrap()]).has(Keywords::AIRBORNE));
    unit_mut(&mut state, zep).ward = false;
    assert!(!state.unit_keywords(&state.units[state.unit_index(zep).unwrap()]).has(Keywords::AIRBORNE));
}

#[test]
fn ruler_of_thul_and_polar_bears_explorers_vertical_wrap_and_bonus() {
    let mut state = realm();
    let bear = summon_token_at(&mut state, "Polar Bears", 0, 2, Region::Surface).unwrap();
    unit_mut(&mut state, bear).entered_turn = 1;
    let terrain = state.terrain_masks();
    let reach = state.reachable_by(&state.units[state.unit_index(bear).unwrap()], terrain, 1);
    assert_ne!(reach[Region::Surface as usize] & bit(17), 0, "Polar Bears should wrap bottom->top");
    assert_eq!(reach[Region::Surface as usize] & bit(0), 0);

    // Polar Explorers grants vertical wrap to allies at same location.
    let _exp = summon_token_at(&mut state, "Polar Explorers", 0, 1, Region::Surface).unwrap();
    let fs = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let reach_fs = state.reachable_by(&state.units[state.unit_index(fs).unwrap()], terrain, 1);
    assert_ne!(reach_fs[Region::Surface as usize] & bit(16), 0);

    // Ruler of Thul grants vertical wrap to all allies and +1 power on top/bottom sites.
    let ruler = summon_token_at(&mut state, "Ruler of Thul", 0, 7, Region::Surface).unwrap();
    let base_fs = state.unit_power(&state.units[state.unit_index(fs).unwrap()]);
    assert_eq!(base_fs, 2); // Foot Soldier (1) + 1 from Ruler of Thul on row 0
    assert_eq!(state.unit_power(&state.units[state.unit_index(ruler).unwrap()]), 3); // Ruler not on top/bottom
    let fs_mid = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    assert_eq!(state.unit_power(&state.units[state.unit_index(fs_mid).unwrap()]), 1);
}

#[test]
fn sissi_marksmen_shoots_across_top_and_bottom_edges() {
    let mut state = realm();
    let sissi = summon_token_at(&mut state, "Sissi Marksmen", 0, 2, Region::Surface).unwrap();
    unit_mut(&mut state, sissi).entered_turn = 1;
    let target = summon_token_at(&mut state, "Foot Soldier", 1, 17, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ShootRanged {
            unit_id: sissi,
            direction: CardinalDirection::South,
        },
    )
    .unwrap();
    assert!(!state.units.iter().any(|u| u.id == target));
}

#[test]
fn sister_stefania_silences_other_nearby_minions() {
    let mut state = realm();
    let stef = summon_token_at(&mut state, "Sister Stefánia", 0, 6, Region::Surface).unwrap();
    let nearby = summon_token_at(&mut state, "Ophanim", 1, 7, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Ophanim", 1, 9, Region::Surface).unwrap();
    settle(&mut state);
    assert!(!state.units[state.unit_index(stef).unwrap()].silenced);
    assert!(state.units[state.unit_index(nearby).unwrap()].silenced);
    assert!(!state.units[state.unit_index(far).unwrap()].silenced);
}

#[test]
fn stone_gaze_gorgons_disables_adjacent_minions_tapped_or_not() {
    let mut state = realm();
    let adj_untapped = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let adj_tapped = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    unit_mut(&mut state, adj_tapped).tapped = true;
    let _gorgon = summon_token_at(&mut state, "Stone-gaze Gorgons", 0, 6, Region::Surface).unwrap();
    settle(&mut state);
    assert!(state.units[state.unit_index(adj_untapped).unwrap()].is_disabled());
    assert!(state.units[state.unit_index(adj_tapped).unwrap()].is_disabled());
}

#[test]
fn the_doom_of_dilmun_cannot_be_banished_destroyed_or_modified() {
    let mut state = realm();
    let doom = summon_token_at(&mut state, "The Doom of Dilmun", 0, 6, Region::Surface).unwrap();
    let _stef = summon_token_at(&mut state, "Sister Stefánia", 1, 7, Region::Surface).unwrap();
    settle(&mut state);
    assert!(!state.units[state.unit_index(doom).unwrap()].silenced);

    kill_unit_id(&mut state, doom);
    settle(&mut state);
    assert!(state.unit_index(doom).is_some(), "cannot be destroyed");

    // FAQ: only a sacrifice can kill it. The Codex uses "dies", "destroyed" and "killed" alike.
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, doom, 9);
    settle(&mut state);
    assert!(state.unit_index(doom).is_some(), "damage can't kill it");
    let mut ash = state.clone();
    ash.sites[7] = Some(Site::played(card("Sea of Ash"), 0, 7));
    unit_mut(&mut ash, doom).region = Region::Underground;
    settle(&mut ash);
    assert!(ash.unit_index(doom).is_some(), "Sea of Ash can't kill it");

    banish_minion(&mut state, doom, false);
    assert!(state.unit_index(doom).is_some(), "cannot be banished");
}

#[test]
fn ominous_owl_and_undesirables_cast_and_movement_rules() {
    let mut state = realm();
    state.sites[8].as_mut().unwrap().controller = 1;
    let _owl = summon_token_at(&mut state, "Ominous Owl", 0, 8, Region::Surface).unwrap();
    let aw = cast_minion(&mut state, 0, "Apprentice Wizard", 8);
    assert_eq!(state.units[state.unit_index(aw).unwrap()].sq, 8);

    // Undesirables blocks allies from entering its site.
    let _undes = summon_token_at(&mut state, "Undesirables", 0, 7, Region::Surface).unwrap();
    let mover = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, mover).entered_turn = 1;
    let terrain = state.terrain_masks();
    let reach = state.reachable_by(&state.units[state.unit_index(mover).unwrap()], terrain, 1);
    assert_eq!(reach[Region::Surface as usize] & bit(7), 0);
}

#[test]
fn roaming_monster_and_sewer_rats_cast_overrides() {
    let mut state = realm();
    state.sites[18].as_mut().unwrap().controller = 1;
    let rm = cast_minion(&mut state, 0, "Roaming Monster", 18);
    assert_eq!(state.units[state.unit_index(rm).unwrap()].sq, 18);

    state.players[0].hand.push(card("Sewer Rats"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    apply(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx,
            sq: 18,
            region: Region::Underground,
        },
    )
    .unwrap();
    let rats = state.units.last().unwrap();
    assert_eq!(rats.sq, 18);
    assert_eq!(rats.region, Region::Underground);
}

#[test]
fn sedge_crabs_sir_pelleas_and_outback_strider_movement() {
    let mut state = realm();
    let crabs = summon_token_at(&mut state, "Sedge Crabs", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, crabs).entered_turn = 1;
    let terrain = state.terrain_masks();
    let reach = state.reachable_by(&state.units[state.unit_index(crabs).unwrap()], terrain, 1);
    assert_eq!(reach[Region::Surface as usize], bit(5) | bit(7));

    // Outback Strider's single step reaches adjacent sites. tests/moves_freely.rs covers its free steps.
    let strider = summon_token_at(&mut state, "Outback Strider", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, strider).entered_turn = 1;
    let reach_s = state.reachable_by(&state.units[state.unit_index(strider).unwrap()], terrain, 1);
    assert_eq!(reach_s[Region::Surface as usize], bit(1) | bit(5) | bit(7) | bit(11));

    // Sir Pelleas can't jump between water locations.
    *state.sites[6].as_mut().unwrap() = Site::played(card("Floodplain"), 0, 6);
    *state.sites[18].as_mut().unwrap() = Site::played(card("Floodplain"), 1, 18);
    let pelleas = summon_token_at(&mut state, "Sir Pelleas", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, pelleas).entered_turn = 1;
    let w_terrain = state.terrain_masks();
    let reach_p = state.reachable_by(&state.units[state.unit_index(pelleas).unwrap()], w_terrain, 1);
    assert_eq!(reach_p[Region::Surface as usize] & bit(18), 0);
}

#[test]
fn phantom_steed_stagecoach_and_zephyranne_airship_carrying() {
    let mut state = realm();
    let steed = summon_token_at(&mut state, "Phantom Steed", 0, 6, Region::Surface).unwrap();
    let fs1 = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let fs2 = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, steed).entered_turn = 1;

    let fs1_bit = 1u64 << state.unit_index(fs1).unwrap();
    let fs2_bit = 1u64 << state.unit_index(fs2).unwrap();
    let enemy_bit = 1u64 << state.unit_index(enemy).unwrap();

    apply(&mut state, 0, Action::PickUpCargo { unit_id: steed, artifacts: 0, units: fs1_bit }).unwrap();
    assert_eq!(state.units[state.unit_index(fs1).unwrap()].carried_by, Some(steed));
    assert!(apply(&mut state, 0, Action::PickUpCargo { unit_id: steed, artifacts: 0, units: fs2_bit }).is_err());

    let coach = summon_token_at(&mut state, "Stagecoach", 0, 6, Region::Surface).unwrap();
    apply(&mut state, 0, Action::PickUpCargo { unit_id: coach, artifacts: 0, units: fs2_bit | enemy_bit }).unwrap();
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].carried_by, Some(coach));

    let ship = summon_token_at(&mut state, "Zephyranne Airship", 0, 6, Region::Surface).unwrap();
    let fs3 = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let fs3_bit = 1u64 << state.unit_index(fs3).unwrap();
    apply(&mut state, 0, Action::PickUpCargo { unit_id: ship, artifacts: 0, units: fs3_bit }).unwrap();
    assert_eq!(state.units[state.unit_index(fs3).unwrap()].carried_by, Some(ship));
}

#[test]
fn white_hart_and_putrid_presence_attack_rules() {
    let mut state = realm();
    let _hart = summon_token_at(&mut state, "White Hart", 1, 7, Region::Surface).unwrap();
    let protected = summon_token_at(&mut state, "Foot Soldier", 1, 8, Region::Surface).unwrap();
    let attacker = summon_token_at(&mut state, "Foot Soldier", 0, 8, Region::Surface).unwrap();
    unit_mut(&mut state, attacker).entered_turn = 1;
    let actions = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(
        !actions.iter().any(|a| matches!(a, Action::AttackUnit { attacker_id, target_id } if *attacker_id == attacker && *target_id == protected)),
        "protected minion should not be attackable"
    );

    // Putrid Presence allows attacking subsurface of nearby sites.
    let pp = summon_token_at(&mut state, "Putrid Presence", 0, 0, Region::Underground).unwrap();
    unit_mut(&mut state, pp).entered_turn = 1;
    state.sites[5].as_mut().unwrap().controller = 1;
    apply(
        &mut state,
        0,
        Action::MoveAndAttack {
            attacker_id: pp,
            dest: Loc { sq: 5, region: Region::Underground },
            target: AttackTarget::Site,
        },
    )
    .unwrap();
}

#[test]
fn moss_troll_phase_assassin_slag_slug_varistus_and_wayfaring_pilgrim_movement_triggers() {
    let mut state = realm();
    let troll = summon_token_at(&mut state, "Moss Troll", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, troll).entered_turn = 1;
    assert!(state.units[state.unit_index(troll).unwrap()].stealth);
    apply(&mut state, 0, Action::MoveUnit { unit_id: troll, dest: Loc { sq: 7, region: Region::Surface } }).unwrap();
    assert!(!state.units[state.unit_index(troll).unwrap()].stealth);

    // Phase Assassin gains Stealth entering void.
    state.sites[12] = None;
    let assassin = summon_token_at(&mut state, "Phase Assassin", 0, 11, Region::Surface).unwrap();
    unit_mut(&mut state, assassin).entered_turn = 1;
    assert!(!state.units[state.unit_index(assassin).unwrap()].stealth);
    apply(&mut state, 0, Action::MoveUnit { unit_id: assassin, dest: Loc { sq: 12, region: Region::Void } }).unwrap();
    assert!(state.units[state.unit_index(assassin).unwrap()].stealth);

    // Varistus kills enemies in void when entering.
    let _void_enemy = summon_token_at(&mut state, "Foot Soldier", 1, 12, Region::Void).unwrap();
    let varistus = summon_token_at(&mut state, "Varistus the Evictor", 0, 11, Region::Surface).unwrap();
    unit_mut(&mut state, varistus).entered_turn = 1;
    apply(&mut state, 0, Action::MoveUnit { unit_id: varistus, dest: Loc { sq: 12, region: Region::Void } }).unwrap();
    assert!(!state.units.iter().any(|u| u.controller == 1 && u.sq == 12 && u.region == Region::Void));

    // Slag Slug deals 2 damage to units at site it leaves.
    let bystander = summon_token_at(&mut state, "Monks of Kobalsa", 1, 6, Region::Surface).unwrap();
    let slug = summon_token_at(&mut state, "Slag Slug", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, slug).entered_turn = 1;
    apply(&mut state, 0, Action::MoveUnit { unit_id: slug, dest: Loc { sq: 7, region: Region::Surface } }).unwrap();
    assert_eq!(state.units[state.unit_index(bystander).unwrap()].damage, 2);

    // Wayfaring Pilgrim draws on entering each corner for the first time.
    let pilgrim = summon_token_at(&mut state, "Wayfaring Pilgrim", 0, 1, Region::Surface).unwrap();
    unit_mut(&mut state, pilgrim).entered_turn = 1;
    let hand_before = state.players[0].hand.len();
    apply(&mut state, 0, Action::MoveUnit { unit_id: pilgrim, dest: Loc { sq: 0, region: Region::Surface } }).unwrap();
    assert_eq!(state.players[0].hand.len(), hand_before);
    apply(&mut state, 0, Action::ChooseDeck { deck: Some(sorcery_engine::engine::DeckChoice::Spellbook) }).unwrap();
    assert_eq!(state.players[0].hand.len(), hand_before + 1);
}

#[test]
fn squirming_mass_gains_power_when_nearby_minion_dies() {
    let mut state = realm();
    let mass = summon_token_at(&mut state, "Squirming Mass", 0, 6, Region::Surface).unwrap();
    let p_before = state.unit_power(&state.units[state.unit_index(mass).unwrap()]);
    let victim = summon_token_at(&mut state, "Monks of Kobalsa", 1, 7, Region::Surface).unwrap();
    kill_unit_id(&mut state, victim);
    settle(&mut state);
    assert_eq!(state.unit_power(&state.units[state.unit_index(mass).unwrap()]), p_before + 4);
}

#[test]
fn sir_lancelot_and_stomping_mammoth_combat_triggers() {
    let mut state = realm();
    let lance = summon_token_at(&mut state, "Sir Lancelot", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, lance).entered_turn = 1;
    let dummy = summon_token_at(&mut state, "Monks of Kobalsa", 1, 6, Region::Surface).unwrap();
    // A standalone strike neither untaps a knight nor uses his first fight.
    unit_mut(&mut state, lance).tapped = true;
    let victim = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    strike_unit(&mut state, lance, victim);
    assert!(unit_mut(&mut state, lance).tapped);
    unit_mut(&mut state, lance).tapped = false;
    apply(&mut state, 0, Action::AttackUnit { attacker_id: lance, target_id: dummy }).unwrap();
    finish_combat(&mut state, 1);
    assert!(!state.units[state.unit_index(lance).unwrap()].tapped, "Sir Lancelot untaps on first fight");

    // Stomping Mammoth deals excess damage to site.
    let mammoth = summon_token_at(&mut state, "Stomping Mammoth", 0, 7, Region::Surface).unwrap();
    unit_mut(&mut state, mammoth).entered_turn = 1;
    let small = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let p1_life_before = state.avatar_of(1).unwrap().life;
    state.sites[7].as_mut().unwrap().controller = 1;
    apply(&mut state, 0, Action::AttackUnit { attacker_id: mammoth, target_id: small }).unwrap();
    finish_combat(&mut state, 1);
    assert!(state.avatar_of(1).unwrap().life < p1_life_before);
}

#[test]
fn pirates_slumbering_giantess_and_virgin_in_prayer_genesis() {
    let mut state = realm();
    let p = cast_minion(&mut state, 0, "Pirates", 6);
    assert!(state.artifacts.iter().any(|a| a.card == card("Treasure") && a.sq == 19));

    let giant = cast_minion(&mut state, 0, "Slumbering Giantess", 6);
    assert!(state.units[state.unit_index(giant).unwrap()].is_disabled());

    let fs = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Field Laborers", 1, 6, Region::Surface).unwrap();
    let vip = cast_minion(&mut state, 0, "Virgin in Prayer", 6);
    let choose = |id| Action::ChooseGenesisTarget { id: Some(id), at: None };
    let offers = state.actions(Player::P0);
    for id in [p, fs, vip] {
        assert!(offers.contains(&choose(id)));
    }
    assert!(!offers.contains(&choose(enemy)));
    assert!(!offers.contains(&choose(state.players[0].avatar_unit_id)));
    assert!(apply(&mut state, 0, choose(enemy)).is_err());
    apply(&mut state, 0, choose(fs)).unwrap();
    assert!(state.units[state.unit_index(fs).unwrap()].ward);
    for id in [p, vip, giant] {
        assert!(!state.units[state.unit_index(id).unwrap()].ward);
    }
}

#[test]
fn martyrs_of_tomorrow_sacred_stag_and_sir_lamorak_deathrite() {
    let mut state = realm();
    let fs = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let martyrs = summon_token_at(&mut state, "Martyrs of Tomorrow", 0, 6, Region::Surface).unwrap();
    kill_unit_id(&mut state, martyrs);
    settle(&mut state);
    assert!(state.units[state.unit_index(fs).unwrap()].ward);

    let stag = summon_token_at(&mut state, "Sacred Stag", 0, 7, Region::Surface).unwrap();
    unit_mut(&mut state, stag).ward = false;
    kill_unit_id(&mut state, stag);
    settle(&mut state);
    apply(&mut state, 0, Action::ChooseWard {
        bearer: Some(sorcery_engine::engine::WardBearer::Site(7)),
    }).unwrap();
    assert!(state.sites[7].unwrap().ward);

    let enemy = summon_token_at(&mut state, "Monks of Kobalsa", 1, 8, Region::Surface).unwrap();
    let lamorak = summon_token_at(&mut state, "Sir Lamorak", 0, 8, Region::Surface).unwrap();
    kill_unit_id(&mut state, lamorak);
    settle(&mut state);
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn end_of_turn_and_unit_abilities() {
    let mut state = realm();
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, ally).tapped = true;
    let _pixies = summon_token_at(&mut state, "Sugarplum Pixies", 0, 7, Region::Surface).unwrap();

    // Yokai Kappas untaps by discarding a water site.
    let kappa = summon_token_at(&mut state, "Yokai Kappas", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, kappa).tapped = true;
    let water = state.players[0].hand.len();
    state.players[0].hand.push(card("Floodplain"));
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: kappa,
            ability: Activation::Discard { hand_idx: water },
        },
    )
    .unwrap();
    assert!(!state.units[state.unit_index(kappa).unwrap()].tapped);

    // Sir Tristan taps enemy and sets skip_untap.
    let tristan = summon_token_at(&mut state, "Sir Tristan", 0, 6, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: tristan,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
        },
    )
    .unwrap();
    assert!(state.units[state.unit_index(enemy).unwrap()].tapped);
    assert!(state.units[state.unit_index(enemy).unwrap()].skip_untap);

    // Thundering Giant teleports and taps others.
    let tg = summon_token_at(&mut state, "Thundering Giant", 0, 6, Region::Surface).unwrap();
    let victim = summon_token_at(&mut state, "Foot Soldier", 1, 11, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: tg,
            ability: Activation::Printed { slot: 0, target_sq: Some(11), target_unit: None },
        },
    )
    .unwrap();
    assert_eq!(state.units[state.unit_index(tg).unwrap()].sq, 11);
    assert!(state.units[state.unit_index(victim).unwrap()].tapped);

    // It also taps an oversized unit that is only partly there.
    let part = summon_token_at(&mut state, "Mountain Giant", 1, 6, Region::Surface).unwrap();
    let ring = summon_token_at(&mut state, "Jormungand", 1, 0, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Thundering Giant", 0, 5, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: second,
            ability: Activation::Printed { slot: 0, target_sq: Some(10), target_unit: None },
        },
    )
    .unwrap();
    assert!(state.units[state.unit_index(ring).unwrap()].tapped);
    assert!(!state.units[state.unit_index(part).unwrap()].tapped, "square 10 is outside it");

    // End turn triggers Sugarplum Pixies.
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(!state.units[state.unit_index(ally).unwrap()].tapped);
}

#[test]
fn southpaw_dyrodor_stiff_pitch_witch_nimbus_jinn_and_vesper_swarm() {
    let mut state = realm();
    let dyrodor = summon_token_at(&mut state, "Southpaw Dyrodor", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, dyrodor).entered_turn = 1;
    let left = summon_token_at(&mut state, "Monks of Kobalsa", 1, 5, Region::Surface).unwrap();
    let up_left = summon_token_at(&mut state, "Monks of Kobalsa", 1, 10, Region::Surface).unwrap();
    let up = summon_token_at(&mut state, "Monks of Kobalsa", 1, 11, Region::Surface).unwrap();
    let up_right = summon_token_at(&mut state, "Monks of Kobalsa", 1, 12, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: dyrodor,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    )
    .unwrap();
    assert!(!state.units.iter().any(|u| u.id == left)); // 4 dmg kills 4-def Monks
    assert_eq!(state.units[state.unit_index(up_left).unwrap()].damage, 3);
    assert_eq!(state.units[state.unit_index(up).unwrap()].damage, 2);
    assert_eq!(state.units[state.unit_index(up_right).unwrap()].damage, 1);

    // Vesper Swarm flies to wounded minion.
    let vesper = summon_token_at(&mut state, "Vesper Swarm", 0, 1, Region::Surface).unwrap();
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: vesper,
            ability: Activation::Printed { slot: 0, target_sq: Some(11), target_unit: Some(up) },
        },
    )
    .unwrap();
    let route = expand_actions_with(&state, 0, &StaticScriptRegistry::build())[0];
    assert!(matches!(route, Action::MoveByPath { unit_id, .. } if unit_id == vesper));
    apply(&mut state, 0, route).unwrap();
    assert_eq!(state.units[state.unit_index(vesper).unwrap()].sq, 11);

    // Stiff-pitch Witch banishes dead minion to deal 2 damage up to 3 steps away.
    state.players[1].cemetery.push(card("Foot Soldier"));
    let cem_before = state.players[1].cemetery.len();
    let witch = summon_token_at(&mut state, "Stiff-pitch Witch", 0, 0, Region::Surface).unwrap();
    unit_mut(&mut state, witch).entered_turn = 1;
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: witch,
            ability: Activation::BanishAt {
                owner: 1, index: cem_before - 1, at: Loc { sq: 11, region: Region::Surface },
            },
        },
    )
    .unwrap();
    assert_eq!(state.players[1].banished.last(), Some(&card("Foot Soldier")));
    assert!(state.unit_index(up).is_none()); // 2 + 2 >= 4
    // Both dead Monks remain. The player paid with the selected Foot Soldier.
    assert_eq!(state.players[1].cemetery.iter().filter(|c| **c == card("Monks of Kobalsa")).count(), 2);

    // Nimbus Jinn discards a spell to deal 3 damage to another unit here.
    let jinn = summon_token_at(&mut state, "Nimbus Jinn", 0, 10, Region::Surface).unwrap();
    let spell = state.players[0].hand.len();
    state.players[0].hand.push(card("Foot Soldier"));
    apply(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: jinn,
            ability: Activation::Discard { hand_idx: spell },
        },
    )
    .unwrap();
    assert!(!state.units.iter().any(|u| u.id == up_left)); // 3 + 3 >= 4
}

#[test]
fn already_implemented_core_minions_2_cards() {
    let mut state = realm();
    let _oak = summon_token_at(&mut state, "Order of the Sacred Oak", 0, 6, Region::Surface).unwrap();
    let _rhitta = summon_token_at(&mut state, "Rhitta Gawr of Snowdonia", 0, 6, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
    unit_mut(&mut state, other).tapped = true;

    // Seirawan Hydra heals non-lethal damage immediately.
    let hydra = summon_token_at(&mut state, "Seirawan Hydra", 0, 6, Region::Surface).unwrap();
    strike_unit(&mut state, other, hydra);
    assert_eq!(state.units[state.unit_index(hydra).unwrap()].damage, 0);

    // End turn and verify Rhitta Gawr prevents other from untapping on P0's next turn.
    apply(&mut state, 0, Action::EndTurn).unwrap();
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    assert!(state.units[state.unit_index(other).unwrap()].tapped);
}

#[test]
fn nimbus_jinn_can_discard_without_another_unit_here() {
    let mut state = realm();
    let jinn = summon_token_at(&mut state, "Nimbus Jinn", 0, 6, Region::Surface).unwrap();
    state.players[0].hand = vec![card("Valley"), card("Foot Soldier")];
    let discard = |hand_idx| Action::activate(jinn, Activation::Discard { hand_idx });
    let actions = state.actions(Player::P0);
    assert!(!actions.contains(&discard(0)));
    assert!(actions.contains(&discard(1)));

    state.apply(Player::P0, discard(1)).unwrap();
    assert_eq!(state.players[0].hand, [card("Valley")]);
    assert_eq!(
        state.players[0].cemetery.last(),
        Some(&card("Foot Soldier"))
    );
    assert_eq!(unit_mut(&mut state, jinn).damage, 0);
    assert!(state.units.iter().all(|unit| unit.damage == 0));
}

#[test]
fn choose_discard_by_hand_occurrence_and_reject_ineligible_payments() {
    for (name, hand, target_damage) in [
        ("Yokai Kappas", ["Pond", "Valley", "Floodplain"], 0),
        ("Nimbus Jinn", ["Zap!", "Valley", "Foot Soldier"], 3)
    ] {
        let mut state = realm();
        let source = summon_token_at(&mut state, name, 0, 6, Region::Surface).unwrap();
        let target = summon_token_at(&mut state, "Brown Bears", 1, 6, Region::Surface).unwrap();
        unit_mut(&mut state, source).tapped = target_damage == 0;
        state.players[0].hand = hand.map(card).into();
        let discard = |hand_idx| Action::activate(source, Activation::Discard { hand_idx });
        assert!(state.actions(Player::P0).contains(&discard(0)));
        for invalid in [discard(1), discard(3), Action::activate(source, Activation::Printed {
            slot: 0, target_sq: None, target_unit: None,
        })] {
            let before = format!("{state:?}");
            assert!(state.apply(Player::P0, invalid).is_err());
            assert_eq!(format!("{state:?}"), before);
        }
        state.apply(Player::P0, discard(2)).unwrap();
        assert_eq!(state.players[0].hand, [card(hand[0]), card(hand[1])]);
        assert_eq!(state.players[0].cemetery.last(), Some(&card(hand[2])));
        assert_eq!(unit_mut(&mut state, target).damage, target_damage);
        assert!(!unit_mut(&mut state, source).tapped);
    }
}

#[test]
fn cemetery_payment_selects_the_exact_minion_before_target_ward() {
    for ward in [false, true] {
        let mut state = realm();
        let source = summon_token_at(&mut state, "Stiff-pitch Witch", 0, 0, Region::Surface).unwrap();
        let target = summon_token_at(&mut state, "Brown Bears", 1, 11, Region::Surface).unwrap();
        state.sites[11] = Some(Site::played(card("Valley"), 1, 11));
        state.sites[11].as_mut().unwrap().ward = ward;
        for sq in [16, 17] {
            state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
        }
        state.sites[15] = Some(Site::played(card("Wormelow Tump"), 1, 15));
        state.players[0].cemetery.extend(["Foot Soldier", "Zap!", "Bosk Troll"].map(card));
        state.players[1].cemetery.push(card("Vile Imp"));
        let use_at = |owner, index, sq, region| Action::activate(source, Activation::BanishAt {
            owner, index, at: Loc { sq, region },
        });
        let shot = use_at(0, 2, 11, Region::Surface);
        assert!(!state.actions(Player::P0).contains(&shot));
        unit_mut(&mut state, source).entered_turn = 1;
        assert!(state.actions(Player::P0).contains(&shot));
        for invalid in [
            use_at(1, 0, 11, Region::Surface),
            use_at(0, 1, 11, Region::Surface),
            use_at(0, 2, 12, Region::Surface),
            use_at(0, 2, 11, Region::Underground),
        ] {
            let before = format!("{state:?}");
            assert!(!state.actions(Player::P0).contains(&invalid));
            assert!(state.apply(Player::P0, invalid).is_err());
            assert_eq!(format!("{state:?}"), before);
        }
        state.apply(Player::P0, shot).unwrap();
        assert_eq!(state.players[0].cemetery.as_slice(), ["Foot Soldier", "Zap!"].map(card));
        assert_eq!(state.players[0].banished, [card("Bosk Troll")]);
        assert_eq!(state.players[1].cemetery.as_slice(), [card("Vile Imp")]);
        assert!(unit_mut(&mut state, source).tapped);
        assert_eq!(unit_mut(&mut state, target).damage, if ward { 0 } else { 2 });
        assert!(!state.sites[11].unwrap().ward);
    }
}

#[test]
fn first_corner_arrival_offers_both_decks_or_decline_once_per_corner() {
    use sorcery_engine::engine::DeckChoice::{Atlas, Spellbook};
    for deck in [None, Some(Atlas), Some(Spellbook)] {
        let mut state = realm();
        let id = summon_token_at(&mut state, "Wayfaring Pilgrim", 0, 3, Region::Surface).unwrap();
        unit_mut(&mut state, id).entered_turn = 1;
        let before = state.players[0].clone();
        for (sq, first) in [(4, true), (3, false), (4, false)] {
            unit_mut(&mut state, id).tapped = false;
            apply(&mut state, 0, Action::MoveUnit { unit_id: id, dest: Loc { sq, region: Region::Surface } }).unwrap();
            if first {
                assert_eq!(state.players[0].hand, before.hand);
                let offers = state.actions(Player::P0);
                for choice in [None, Some(Atlas), Some(Spellbook)] {
                    assert!(offers.contains(&Action::ChooseDeck { deck: choice }));
                }
                apply(&mut state, 0, Action::ChooseDeck { deck }).unwrap();
            }
            assert!(!state.has_pending_response());
            let player = &state.players[0];
            assert_eq!(player.hand.len(), before.hand.len() + usize::from(deck.is_some()));
            assert_eq!(player.spellbook.len(), before.spellbook.len() - usize::from(deck == Some(Spellbook)));
            assert_eq!(player.atlas.len(), before.atlas.len() - usize::from(deck == Some(Atlas)));
        }
    }
}

#[test]
fn martyrs_offer_all_eligible_allies_and_ignore_evil_and_dying_minions() {
    use sorcery_engine::engine::WardBearer;
    let mut s = realm();
    let id = summon_token_at(&mut s, "Martyrs of Tomorrow", 0, 6, Region::Surface).unwrap();
    summon_token_at(&mut s, "Pith Imp", 0, 7, Region::Surface).unwrap();
    let a = summon_token_at(&mut s, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let b = summon_token_at(&mut s, "Foot Soldier", 0, 18, Region::Surface).unwrap();
    kill_unit_id(&mut s, id);
    settle(&mut s);
    let ward = |u| Action::ChooseWard { bearer: Some(WardBearer::Unit(u)) };
    assert_eq!(expand_actions_with(&s, 0, &StaticScriptRegistry::build()), [ward(a), ward(b)]);
    assert!(apply(&mut s, 1, ward(a)).is_err());
    assert!(apply(&mut s, 0, ward(id)).is_err());
    apply(&mut s, 0, ward(b)).unwrap();
    assert!(!unit_mut(&mut s, a).ward);
    assert!(unit_mut(&mut s, b).ward);
    assert!(s.unit_index(id).is_none());
}

#[test]
fn deathrite_may_leave_a_site_unwarded() {
    let mut s = realm();
    let id = summon_token_at(&mut s, "Sacred Stag", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut s, id).ward = false;
    kill_unit_id(&mut s, id);
    settle(&mut s);
    assert_eq!(s.action_player(), 1);
    apply(&mut s, 1, Action::ChooseWard { bearer: None }).unwrap();
    assert!(!s.sites[6].unwrap().ward);
    assert!(s.unit_index(id).is_none());
    assert_eq!(s.action_player(), 0);
}

#[test]
fn mordred_selects_a_visible_enemy_and_spends_ward_before_killing() {
    for protected in [false, true] {
        let mut s = realm();
        let id = summon_token_at(&mut s, "Sir Mordred", 0, 6, Region::Surface).unwrap();
        let hidden = summon_token_at(&mut s, "Bosk Troll", 1, 7, Region::Surface).unwrap();
        unit_mut(&mut s, hidden).stealth = true;
        let first = summon_token_at(&mut s, "Bosk Troll", 1, 7, Region::Surface).unwrap();
        let chosen = summon_token_at(&mut s, "Bosk Troll", 1, 11, Region::Surface).unwrap();
        unit_mut(&mut s, chosen).ward = protected;
        kill_unit_id(&mut s, id);
        settle(&mut s);
        let pick = |u| Action::ChooseEntity { entity_id: Some(u) };
        assert_eq!(expand_actions_with(&s, 0, &StaticScriptRegistry::build()), [pick(first), pick(chosen)]);
        apply(&mut s, 0, pick(chosen)).unwrap();
        for survivor in [first, hidden] {
            assert!(s.unit_index(survivor).is_some());
        }
        assert_eq!(s.unit_index(chosen).is_some(), protected);
        if protected {
            assert!(!unit_mut(&mut s, chosen).ward);
        }
        assert!(s.unit_index(id).is_none());
    }
}

#[test]
fn golem_chooses_an_adjacent_void_and_the_site_gets_its_genesis() {
    let mut s = realm();
    for sq in [1, 5, 7, 11] {
        s.sites[sq] = None;
    }
    for sq in [2, 6, 8, 12] {
        s.sites[sq].as_mut().unwrap().controller = 1;
    }
    s.players[0].atlas.push(card("Lone Tower"));
    let size = s.players[0].atlas.len();
    let id = summon_token_at(&mut s, "Clay Golem", 0, 6, Region::Surface).unwrap();
    kill_unit_id(&mut s, id);
    settle(&mut s);
    let play = |sq| Action::ChooseSquare { sq: Some(sq) };
    assert_eq!(expand_actions_with(&s, 0, &StaticScriptRegistry::build()), [play(1), play(5), play(7), play(11)]);
    assert_eq!(s.players[0].atlas.len(), size);
    let mana = s.available_mana(0);
    let base = s.source_mana(0);
    apply(&mut s, 0, play(7)).unwrap();
    assert_eq!(s.sites[7].unwrap().card, card("Lone Tower"));
    assert!(s.sites[1].is_none());
    assert_eq!(s.players[0].atlas.len(), size-1);
    assert_eq!(s.source_mana(0), base + 1);
    assert_eq!(s.available_mana(0), mana + 2);
    assert!(!s.avatar_of(0).unwrap().tapped);
    assert!(s.unit_index(id).is_none());
}

#[test]
fn golem_keeps_the_atlas_blind_until_placement_then_offers_copy_sources() {
    let mut options = Vec::new();
    let registry = StaticScriptRegistry::build();
    for top in ["Valley", "Mirror Realm"] {
        let mut s = realm();
        s.sites[5] = None;
        s.sites[7] = None;
        s.players[0].atlas.push(card(top));
        let id = summon_token_at(&mut s, "Clay Golem", 0, 6, Region::Surface).unwrap();
        kill_unit_id(&mut s, id);
        settle(&mut s);
        let place = |sq| Action::ChooseSquare { sq: Some(sq) };
        let first = expand_actions_with(&s, 0, &registry);
        assert_eq!(first, [place(5), place(7)]);
        options.push(first);
        apply(&mut s, 0, place(7)).unwrap();
        if top == "Mirror Realm" {
            assert!(s.sites[7].is_none());
            assert!(apply(&mut s, 0, place(19)).is_err());
            apply(&mut s, 0, place(2)).unwrap();
            let played = s.sites[7].unwrap();
            assert_eq!(played.copy_card, Some(card(top)));
            assert_eq!(played.card, card("Floodplain"));
        } else {
            assert_eq!(s.sites[7].unwrap().card, card(top));
        }
        assert!(s.unit_index(id).is_none());
    }
    assert_eq!(options[0], options[1]);
}

#[test]
fn gorgons_affect_minions_sharing_their_location_but_not_themselves() {
    let mut s = realm();
    let other = summon_token_at(&mut s, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let diagonal = summon_token_at(&mut s, "Foot Soldier", 1, 13, Region::Surface).unwrap();
    let gorgon = summon_token_at(&mut s, "Stone-gaze Gorgons", 0, 7, Region::Surface).unwrap();
    settle(&mut s);
    assert!(unit_mut(&mut s, other).is_disabled());
    assert!(!unit_mut(&mut s, gorgon).is_disabled());
    assert!(!unit_mut(&mut s, diagonal).is_disabled());
}

#[test]
fn cargo_offers_match_capacity_when_several_passengers_are_eligible() {
    for seat in [0, 1] {
        for (name, multiple) in [
            ("Haast Eagle", false),
            ("Phantom Steed", false),
            ("Stagecoach", true),
            ("Zephyranne Airship", true),
        ] {
            let mut state = realm();
            state.active_player = seat;
            let carrier = summon_token_at(&mut state, name, seat, 6, Region::Surface).unwrap();
            let [first, second] = ["Foot Soldier", "Field Laborers"].map(|passenger| {
                let id = summon_token_at(&mut state, passenger, seat, 6, Region::Surface).unwrap();
                1u64 << state.unit_index(id).unwrap()
            });
            let offers = state.actions(Player::try_from(seat).unwrap());
            for (units, allowed) in [(first, true), (second, true), (first | second, multiple)] {
                let pickup = Action::PickUpCargo {
                    unit_id: carrier,
                    artifacts: 0,
                    units,
                };
                assert_eq!(apply(&mut state.clone(), seat, pickup).is_ok(), allowed, "{name}");
                assert_eq!(offers.contains(&pickup), allowed, "{name} offered {pickup:?}");
            }
        }
    }
}

#[test]
fn mordred_chooses_an_adjacent_enemy_on_entry_and_again_on_death() {
    for site in ["Valley", "Saintweald", "The Geistwood"] {
        let mut s = realm();
        s.sites[6] = Some(Site::played(card(site), 0, 6));
        for (sq, name) in [
            (3, "Pond"),
            (4, "Pond"),
            (8, "Red Desert"),
            (9, "Red Desert"),
        ] {
            s.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
        }
        let hidden = summon_token_at(&mut s, "Bosk Troll", 1, 7, Region::Surface).unwrap();
        unit_mut(&mut s, hidden).stealth = true;
        let first = summon_token_at(&mut s, "Bosk Troll", 1, 6, Region::Surface).unwrap();
        let second = summon_token_at(&mut s, "Bosk Troll", 1, 11, Region::Surface).unwrap();
        unit_mut(&mut s, second).ward = true;
        let source = cast_minion(&mut s, 0, "Sir Mordred", 6);
        let pick = |u| Action::ChooseEntity { entity_id: Some(u) };
        let registry = StaticScriptRegistry::build();
        assert_eq!(
            expand_actions_with(&s, 0, &registry),
            [pick(first), pick(second)]
        );
        apply(&mut s, 0, pick(second)).unwrap();
        assert!(!unit_mut(&mut s, second).ward);
        assert!(
            !expand_actions_with(&s, 0, &registry).contains(&pick(first)),
            "{site} repeated entry"
        );
        kill_unit_id(&mut s, source);
        settle(&mut s);
        assert_eq!(
            expand_actions_with(&s, 0, &registry),
            [pick(first), pick(second)]
        );
        apply(&mut s, 0, pick(first)).unwrap();
        assert!(s.unit_index(first).is_none());
        assert!(s.unit_index(second).is_some());
        assert!(s.unit_index(hidden).is_some());
        assert!(
            !expand_actions_with(&s, 0, &registry).contains(&pick(second)),
            "{site} repeated death"
        );
    }
}

fn at_end(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    summon_token_at(state, name, player, sq, Region::Surface).unwrap()
}

#[test]
fn end_choice_pixies_select_another_nearby_ally_including_the_avatar() {
    let mut state = realm();
    let pixies = at_end(&mut state, "Sugarplum Pixies", 0, 6);
    let avatar = state.players[0].avatar_unit_id;
    let second = at_end(&mut state, "Foot Soldier", 0, 7);
    let far = at_end(&mut state, "Foot Soldier", 0, 9);
    let enemy = at_end(&mut state, "Foot Soldier", 1, 6);
    for id in [pixies, avatar, second, far, enemy] {
        unit_mut(&mut state, id).tapped = true;
    }
    apply(&mut state, 0, Action::EndTurn).unwrap();
    let choose = |unit_id| Action::ChooseUnit { unit_id };
    assert_eq!(state.actions(Player::P0), [choose(avatar), choose(second)]);
    assert!(apply(&mut state, 0, choose(pixies)).is_err());
    assert!(apply(&mut state, 1, choose(second)).is_err());
    apply(&mut state, 0, choose(second)).unwrap();
    assert!(unit_mut(&mut state, avatar).tapped);
    assert!(unit_mut(&mut state, pixies).tapped);
    assert!(!unit_mut(&mut state, second).tapped);
    assert_eq!(state.active_player, 1);
}

#[test]
fn end_choice_beast_may_step_without_interacting_or_decline_while_tapped() {
    for take in [true, false] {
        let mut state = realm();
        let id = at_end(&mut state, "Questing Beast", 0, 7);
        let beast = unit_mut(&mut state, id);
        beast.stealth = true;
        beast.tapped = true;
        state.sites[6] = None;
        apply(&mut state, 0, Action::EndTurn).unwrap();
        let step = |sq: Option<u8>| Action::ChooseStep {
            dest: sq.map(|sq| Loc {
                sq,
                region: Region::Surface,
            }),
        };
        let actions = state.actions(Player::P0);
        for yes in [None, Some(2), Some(8), Some(12)] {
            assert!(actions.contains(&step(yes)), "{actions:?}");
        }
        for no in [1, 6, 7, 11, 13] {
            assert!(!actions.contains(&step(Some(no))));
        }
        apply(&mut state, 0, step(take.then_some(8))).unwrap();
        let unit = unit_mut(&mut state, id);
        assert_eq!(unit.sq, if take { 8 } else { 7 });
        assert!(unit.stealth && unit.tapped);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn end_choice_draconis_submerges_everyone_here_including_itself_or_nobody() {
    for accept in [true, false] {
        let mut state = realm();
        state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
        let source = at_end(&mut state, "Vatn Draconis", 0, 7);
        let other = at_end(&mut state, "Foot Soldier", 1, 7);
        let neighbor = at_end(&mut state, "Foot Soldier", 1, 8);
        unit_mut(&mut state, other).ward = true;
        apply(&mut state, 0, Action::EndTurn).unwrap();
        let actions = state.actions(Player::P0);
        assert_eq!(actions.len(), 2, "{actions:?}");
        let action = actions
            .into_iter()
            .find(|a| matches!(a,Action::ChooseOptional { accept: b, .. } if *b == accept))
            .unwrap();
        apply(&mut state, 0, action).unwrap();
        assert_eq!(
            unit_mut(&mut state, source).region,
            if accept {
                Region::Underwater
            } else {
                Region::Surface
            }
        );
        assert_eq!(state.unit_index(other).is_none(), accept);
        assert_eq!(unit_mut(&mut state, neighbor).region, Region::Surface);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn end_choice_kobolds_offer_self_and_visible_adjacent_units_and_respect_ward() {
    for strike_self in [false, true] {
        let mut state = realm();
        let kobolds = at_end(&mut state, "Quarrelsome Kobolds", 0, 7);
        let enemy = at_end(&mut state, "Foot Soldier", 1, 8);
        let ally = at_end(&mut state, "Foot Soldier", 0, 7);
        let hidden = at_end(&mut state, "Foot Soldier", 1, 6);
        let _diagonal = at_end(&mut state, "Foot Soldier", 1, 13);
        unit_mut(&mut state, hidden).stealth = true;
        unit_mut(&mut state, enemy).ward = true;
        apply(&mut state, 0, Action::EndTurn).unwrap();
        let choose = |id| Action::ChooseEntity {
            entity_id: Some(id),
        };
        let actions = state.actions(Player::P0);
        assert_eq!(actions.len(), 3, "{actions:?}");
        for id in [kobolds, enemy, ally] {
            assert!(actions.contains(&choose(id)));
        }
        assert!(apply(&mut state, 0, choose(hidden)).is_err());
        apply(
            &mut state,
            0,
            choose(if strike_self { kobolds } else { enemy }),
        )
        .unwrap();
        assert_eq!(state.unit_index(kobolds).is_none(), strike_self);
        assert_eq!(unit_mut(&mut state, enemy).ward, strike_self);
        assert_eq!(unit_mut(&mut state, enemy).damage, 0);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn end_choice_submerging_kobolds_first_cancels_their_strike() {
    for dive_first in [true, false] {
        let mut state = realm();
        state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
        let dragon = at_end(&mut state, "Vatn Draconis", 0, 7);
        let kobolds = at_end(&mut state, "Quarrelsome Kobolds", 0, 7);
        let enemy = at_end(&mut state, "Foot Soldier", 1, 8);
        unit_mut(&mut state, enemy).ward = true;
        apply(&mut state, 0, Action::EndTurn).unwrap();
        let source_id = if dive_first { dragon } else { kobolds };
        apply(&mut state, 0, Action::OrderEndTrigger { source_id }).unwrap();
        if !dive_first {
            apply(
                &mut state,
                0,
                Action::ChooseEntity {
                    entity_id: Some(enemy),
                },
            )
            .unwrap();
        }
        apply(
            &mut state,
            0,
            Action::ChooseOptional {
                effect: sorcery_engine::engine::OptionalEffect::Trigger { source_id: dragon },
                accept: true,
            },
        )
        .unwrap();
        assert!(state.unit_index(kobolds).is_none());
        assert_eq!(unit_mut(&mut state, enemy).ward, dive_first);
        assert_eq!(unit_mut(&mut state, dragon).region, Region::Underwater);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn end_choice_submerged_source_cannot_pull_down_the_surface() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
    let dragon = summon_token_at(&mut state, "Vatn Draconis", 0, 7, Region::Underwater).unwrap();
    let surface = at_end(&mut state, "Foot Soldier", 1, 7);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert_eq!(unit_mut(&mut state, dragon).region, Region::Underwater);
    assert_eq!(unit_mut(&mut state, surface).region, Region::Surface);
    assert_eq!(state.active_player, 1);
}

#[test]
fn end_choice_strike_waits_for_prevention_then_resumes_the_next_ability_once() {
    use sorcery_engine::engine::{DamagePrevention, PreventionKind};
    for ward in [true, false] {
        let mut state = realm();
        let kobolds = at_end(&mut state, "Quarrelsome Kobolds", 0, 7);
        let turtle = at_end(&mut state, "Tufted Turtles", 0, 7);
        let beast = at_end(&mut state, "Questing Beast", 0, 13);
        unit_mut(&mut state, turtle).ward = true;
        apply(&mut state, 0, Action::EndTurn).unwrap();
        apply(
            &mut state,
            0,
            Action::OrderEndTrigger { source_id: kobolds },
        )
        .unwrap();
        apply(
            &mut state,
            0,
            Action::ChooseEntity {
                entity_id: Some(turtle),
            },
        )
        .unwrap();
        let pick = |effect| Action::ChooseDamagePrevention {
            unit_id: turtle,
            effect,
        };
        let printed = pick(DamagePrevention::Spend(PreventionKind::Printed));
        let use_ward = pick(DamagePrevention::Ward);
        assert_eq!(state.actions(Player::P0), [printed, use_ward]);
        assert!(apply(&mut state, 1, use_ward).is_err());
        apply(&mut state, 0, if ward { use_ward } else { printed }).unwrap();
        assert_eq!(unit_mut(&mut state, turtle).ward, !ward);
        assert_eq!(unit_mut(&mut state, turtle).damage, 0);
        let dest = Some(Loc {
            sq: 14,
            region: Region::Surface,
        });
        apply(&mut state, 0, Action::ChooseStep { dest }).unwrap();
        assert_eq!(unit_mut(&mut state, beast).sq, 14);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn flat_realm_society_blocks_individual_and_granted_crossings() {
    for (name, grant, start, edge, ordinary) in [
        ("Polar Bears", None, 2, 17, 7),
        ("Jussi Puffins", None, 5, 9, 6),
        ("Foot Soldier", Some(("Polar Explorers", 2)), 2, 17, 7),
        ("Foot Soldier", Some(("Ruler of Thul", 6)), 2, 17, 7),
    ] {
        let mut state = realm();
        let mover = summon_token_at(&mut state, name, 0, start, Region::Surface).unwrap();
        unit_mut(&mut state, mover).entered_turn = 1;
        if let Some((source, sq)) = grant {
            summon_token_at(&mut state, source, 0, sq, Region::Surface).unwrap();
        }
        let step = |sq| Action::MoveUnit { unit_id: mover, dest: Loc { sq, region: Region::Surface } };
        assert!(state.actions(Player::P0).contains(&step(edge)), "{name} {grant:?}");
        let society = summon_token_at(&mut state, "Flat Realm Society", 1, 12, Region::Surface).unwrap();
        assert!(state.actions(Player::P0).contains(&step(ordinary)));
        assert!(!state.actions(Player::P0).contains(&step(edge)), "{name} {grant:?}");
        assert!(apply(&mut state, 0, step(edge)).is_err());
        assert_eq!(unit_mut(&mut state, mover).sq, start);
        unit_mut(&mut state, society).silenced = true;
        assert!(state.actions(Player::P0).contains(&step(edge)), "{name} {grant:?}");
    }
}

#[test]
fn flat_realm_society_stops_a_shot_at_the_edge() {
    let mut state = realm();
    let marksmen = summon_token_at(&mut state, "Sissi Marksmen", 0, 2, Region::Surface).unwrap();
    unit_mut(&mut state, marksmen).entered_turn = 1;
    let target = summon_token_at(&mut state, "Foot Soldier", 1, 17, Region::Surface).unwrap();
    summon_token_at(&mut state, "Flat Realm Society", 1, 12, Region::Surface).unwrap();
    let shot = Action::ShootRanged { unit_id: marksmen, direction: CardinalDirection::South };
    apply(&mut state, 0, shot).unwrap();
    assert!(unit_mut(&mut state, marksmen).tapped);
    assert!(state.unit_index(target).is_some());
}

#[test]
fn flat_realm_society_prevents_ainos_optional_edge_step() {
    let mut state = realm();
    let aino = summon_token_at(&mut state, "Aino", 0, 1, Region::Surface).unwrap();
    summon_token_at(&mut state, "Flat Realm Society", 1, 12, Region::Surface).unwrap();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(state.action_player(), 1);
    let unit = unit_mut(&mut state, aino);
    assert_eq!((unit.sq, unit.stealth), (1, false));
}
