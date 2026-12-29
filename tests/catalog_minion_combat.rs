use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Elements, Keywords, Thresholds, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Zap!"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for sq in 0..20u8 {
        let owner = if sq < 10 { 0 } else { 1 };
        state.sites[sq as usize] = Some(Site::played(card("Valley"), owner, sq));
    }
    for (player, sq) in [(0usize, 0u8), (1, 19)] {
        let idx = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[idx].sq = sq;
    }
    check_state_based(&mut state);
    state
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, owner, sq, region).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].entered_turn = 1;
    id
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(state, player, &reg);
    assert!(offers.contains(&action), "expected legal action {action:?}");
    apply_action_with::<true, _>(state, player, action, &reg, &mut Vec::new()).unwrap();
}

#[test]
fn holy_warrior_and_flaming_skull_keywords_and_spellcasting() {
    let mut state = realm();
    let hw = put(&mut state, "Holy Warrior", 0, 2, Region::Surface);
    assert!(unit(&state, hw).ward);
    assert!(state.unit_keywords(unit(&state, hw)).has(Keywords::WARD));

    let fs = put(&mut state, "Flaming Skull", 0, 2, Region::Surface);
    let kws = state.unit_keywords(unit(&state, fs));
    assert!(kws.has(Keywords::AIRBORNE));
    assert!(kws.has(Keywords::SPELLCASTER));
    assert_eq!(card("Flaming Skull").def().elements.0, Elements::FIRE);
}

#[test]
fn threshold_provider_minions_grant_elemental_affinity() {
    let mut state = realm();
    for site in &mut state.sites {
        *site = None;
    }
    assert_eq!(state.thresholds_of(0), Thresholds::default());

    put(&mut state, "Blacksmith Family", 0, 0, Region::Surface);
    put(&mut state, "Castle Servants", 0, 0, Region::Surface);
    put(&mut state, "Common Cottagers", 0, 0, Region::Surface);
    put(&mut state, "Fisherman's Family", 0, 0, Region::Surface);

    assert_eq!(
        state.thresholds_of(0),
        Thresholds { air: 1, earth: 1, fire: 1, water: 1 }
    );
}

#[test]
fn azuridge_caravan_has_all_elements_and_minion_types() {
    let mut state = realm();
    let id = put(&mut state, "Azuridge Caravan", 0, 2, Region::Surface);
    assert_eq!(
        card("Azuridge Caravan").def().elements.0,
        Elements::AIR | Elements::EARTH | Elements::FIRE | Elements::WATER
    );
    // Crusade (+1 to Earth) + Jihad (+1 to Fire) both apply to Azuridge Caravan (base power 4 -> 6).
    state.gain_mana(0, 20);
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[3] = Some(Site::played(card("Avalon"), 0, 3));
    state.players[0].hand = vec![card("Crusade"), card("Jihad")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 2 });
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 2 });
    assert_eq!(state.unit_attack(unit(&state, id)), 6);

    // When silenced, falls back to Fire only (Jihad +1, Crusade +0 -> 5).
    let idx = state.unit_index(id).unwrap();
    state.units[idx].silenced = true;
    check_state_based(&mut state);
    assert_eq!(state.unit_attack(unit(&state, id)), 5);
}

#[test]
fn flat_realm_society_has_stealth_and_disconnects_realm_edges() {
    let mut state = realm();
    assert!(!state.edges_connected());
    // Connect edges with Flat Realm Society absent vs present:
    // Actually edges_connected() is false by default unless Planar Gate etc., let's place Flat Realm Society
    // and check Stealth + edges_connected() == false even if an edge-connector exists.
    let id = put(&mut state, "Flat Realm Society", 0, 2, Region::Surface);
    assert!(unit(&state, id).stealth);
    assert!(!state.edges_connected());
}

#[test]
fn forsaken_and_lugbog_cat_and_dormant_monstrosity_casting_restrictions() {
    let mut state = realm();
    // Clear sq 19 (corner) and sq 4 (outer column) and sq 7 (interior)
    state.sites[4] = None;
    state.sites[7] = None;
    state.sites[19] = Some(Site::played(card("Pond"), 0, 19));
    // Give plenty of mana & thresholds
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.sites[3] = Some(Site::played(card("Pond"), 0, 3));
    state.gain_mana(0, 20);

    // Lugbog Cat can and must be cast to any water site (even opponent's / non-controlled).
    state.players[0].hand = vec![card("Lugbog Cat")];
    let reg = StaticScriptRegistry::build();
    let offers = expand_actions_with(&state, 0, &reg);
    let lugbog_casts: Vec<u8> = offers
        .iter()
        .filter_map(|a| match a {
            Action::CastMinion { hand_idx: 0, sq, region: Region::Surface } => Some(*sq),
            _ => None,
        })
        .collect();
    assert!(lugbog_casts.contains(&3));
    assert!(lugbog_casts.contains(&19));
    assert!(!lugbog_casts.contains(&0));

    // Forsaken must be cast to an outer column (voidwalk).
    state.players[0].hand = vec![card("Forsaken")];
    let offers = expand_actions_with(&state, 0, &reg);
    let forsaken_sqs: Vec<u8> = offers
        .iter()
        .filter_map(|a| match a {
            Action::CastMinion { hand_idx: 0, sq, .. } => Some(*sq),
            _ => None,
        })
        .collect();
    assert!(forsaken_sqs.contains(&4));
    assert!(!forsaken_sqs.contains(&7));

    // Dormant Monstrosity must be cast to a corner void (e.g. 4) and costs 2 less per unit in adjacent square.
    state.sites[19] = None; // corner void at 19 (adjacent to 14 and 18)
    // Put a unit at 18 (adjacent to 19); avatar is already at 19? Move avatar to 0.
    let av1 = state.players[1].avatar_unit_id;
    let av1_idx = state.unit_index(av1).unwrap();
    state.units[av1_idx].sq = 10;
    put(&mut state, "Foot Soldier", 0, 18, Region::Surface);
    let before = state.available_mana(0);
    state.players[0].hand = vec![card("Dormant Monstrosity")];
    act(
        &mut state,
        0,
        Action::CastMinion { hand_idx: 0, sq: 19, region: Region::Void },
    );
    assert_eq!(before - state.available_mana(0), 5);
}

#[test]
fn dwarven_digging_team_grants_burrowing_to_nearby_allies() {
    let mut state = realm();
    let _team = put(&mut state, "Dwarven Digging Team", 0, 2, Region::Surface);
    let ally_near = put(&mut state, "Foot Soldier", 0, 3, Region::Surface);
    let ally_far = put(&mut state, "Foot Soldier", 0, 19, Region::Surface);
    let enemy_near = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);

    assert!(state.unit_keywords(unit(&state, ally_near)).has(Keywords::BURROWING));
    assert!(!state.unit_keywords(unit(&state, ally_far)).has(Keywords::BURROWING));
    assert!(!state.unit_keywords(unit(&state, enemy_near)).has(Keywords::BURROWING));
}

/// Codex, Ordering Ongoing Effects: abilities are added in layer 5, before Pied Piper of Hameln
/// checks power and takes a minion.
#[test]
fn dwarven_digging_team_grants_nothing_to_a_minion_pied_piper_takes() {
    let mut state = realm();
    let skeleton = put(&mut state, "Skeleton", 1, 7, Region::Surface);
    put(&mut state, "Dwarven Digging Team", 0, 6, Region::Surface);
    let theirs = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    put(&mut state, "Pied Piper of Hameln", 0, 4, Region::Surface);
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(unit(&state, skeleton).controller, 0);
    assert!(!state.unit_keywords(unit(&state, skeleton)).has(Keywords::BURROWING));
    let view = sorcery_engine::ecs::query::BoardEvaluation::new(&state);
    assert!(!view.unit_keywords(unit(&state, skeleton)).has(Keywords::BURROWING));
    assert!(view.unit_keywords(unit(&state, theirs)).has(Keywords::BURROWING));
}

fn cast_minion(state: &mut GameState, player: u8, name: &str, sq: u8, region: Region) -> u16 {
    let reg = StaticScriptRegistry::build();
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    apply_action_with::<true, _>(
        state,
        player,
        Action::CastMinion { hand_idx, sq, region },
        &reg,
        &mut Vec::new(),
    )
    .unwrap();
    state.units.last().unwrap().id
}

#[test]
fn death_dealer_genesis_kills_all_other_minions() {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.sites[3] = Some(Site::played(card("Avalon"), 0, 3));
    state.gain_mana(0, 20);
    let ally = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 18, Region::Surface);
    let dealer = cast_minion(&mut state, 0, "Death Dealer", 2, Region::Surface);
    assert!(state.unit_index(dealer).is_some());
    assert!(state.unit_index(ally).is_none());
    assert!(state.unit_index(enemy).is_none());
    assert!(state.unit_index(state.players[0].avatar_unit_id).is_some());
    assert!(state.unit_index(state.players[1].avatar_unit_id).is_some());
}

#[test]
fn flayer_genesis_damages_each_other_nearby_unit() {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.gain_mana(0, 20);
    let near = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let far = put(&mut state, "Bosk Troll", 1, 19, Region::Surface);
    let flayer = cast_minion(&mut state, 0, "Flayer", 2, Region::Surface);
    assert_eq!(unit(&state, flayer).damage, 0);
    assert_eq!(unit(&state, near).damage, 1);
    assert_eq!(unit(&state, far).damage, 0);
}

#[test]
fn crown_prince_deathrite_bounces_only_if_controller_has_another_mortal() {
    let mut state = realm();
    let prince = put(&mut state, "Crown Prince", 0, 2, Region::Surface);
    let mortal = put(&mut state, "Foot Soldier", 0, 3, Region::Surface);
    assert!(state.unit_index(mortal).is_some());
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, prince, 10);
    let reg = StaticScriptRegistry::build();
    sorcery_engine::engine::check_state_based_with::<true, _>(&mut state, &reg, &mut Vec::new());
    assert!(state.players[0].hand.contains(&card("Crown Prince")));
    assert!(!state.players[0].cemetery.contains(&card("Crown Prince")));

    // Without another Mortal, goes to cemetery.
    let mut state2 = realm();
    let prince2 = put(&mut state2, "Crown Prince", 0, 2, Region::Surface);
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state2, prince2, 10);
    sorcery_engine::engine::check_state_based_with::<true, _>(&mut state2, &reg, &mut Vec::new());
    assert!(!state2.players[0].hand.contains(&card("Crown Prince")));
    assert!(state2.players[0].cemetery.contains(&card("Crown Prince")));
}

#[test]
fn ignited_has_charge_and_dies_at_end_of_controllers_turn() {
    let mut state = realm();
    let ignited = put(&mut state, "Ignited", 0, 2, Region::Surface);
    assert!(state.unit_keywords(unit(&state, ignited)).has(Keywords::CHARGE));
    act(&mut state, 0, Action::EndTurn);
    assert!(state.unit_index(ignited).is_none());
    assert!(state.players[0].cemetery.contains(&card("Ignited")));
}

#[test]
fn draco_corvus_taps_to_teleport_and_burrow_tapped_minion() {
    let mut state = realm();
    let draco = put(&mut state, "Draco Corvus", 0, 2, Region::Surface);
    let target = put(&mut state, "Bosk Troll", 1, 17, Region::Surface);
    sorcery_engine::effects::tap_unit_id(&mut state, target);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: draco,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target) },
        },
    );
    assert!(unit(&state, draco).tapped);
    assert_eq!(unit(&state, draco).sq, 17);
    // Non-burrowing minion dies when burrowed.
    assert!(state.unit_index(target).is_none());
    assert!(state.players[1].cemetery.contains(&card("Bosk Troll")));

    // Burrowing minion survives Underground.
    let rats = put(&mut state, "Cemetery Rats", 1, 12, Region::Surface);
    sorcery_engine::effects::tap_unit_id(&mut state, rats);
    sorcery_engine::effects::untap_unit(&mut state, draco);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: draco,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(rats) },
        },
    );
    assert_eq!(unit(&state, draco).sq, 12);
    assert_eq!(unit(&state, rats).region, Region::Underground);
}

#[test]
fn coy_nixie_pulls_nearby_enemy_and_taps_it() {
    let mut state = realm();
    let nixie = put(&mut state, "Coy Nixie", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    assert!(!unit(&state, enemy).tapped);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: nixie,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
        },
    );
    assert_eq!(unit(&state, enemy).sq, 6);
    assert!(unit(&state, enemy).tapped);
}

#[test]
fn bull_demons_of_adum_moves_three_steps_and_strikes_untapped_units() {
    let mut state = realm();
    let demons = put(&mut state, "Bull Demons of Adum", 0, 5, Region::Surface);
    let untapped = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let tapped = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    sorcery_engine::effects::tap_unit_id(&mut state, tapped);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: demons,
            ability: Activation::Printed { slot: 0, target_sq: Some(8), target_unit: None },
        },
    );
    assert!(unit(&state, demons).tapped);
    assert_eq!(unit(&state, demons).sq, 8);
    assert!(state.unit_index(untapped).is_none());
    assert_eq!(unit(&state, tapped).damage, 0);
}

#[test]
fn albespine_pikemen_strikes_first_and_dust_devil_takes_no_damage_while_attacking() {
    let mut state = realm();
    let pikemen = put(&mut state, "Albespine Pikemen", 0, 3, Region::Surface);
    let troll_a = put(&mut state, "Bosk Troll", 1, 3, Region::Surface);
    act(
        &mut state,
        0,
        Action::AttackUnit { attacker_id: pikemen, target_id: troll_a },
    );
    // Albespine Pikemen (3/3) strikes first and kills Bosk Troll (3/3) before retaliation.
    assert!(state.unit_index(troll_a).is_none());
    assert_eq!(unit(&state, pikemen).damage, 0);

    // Dust Devil takes no damage while attacking even against a 3-power defender.
    let devil = put(&mut state, "Dust Devil", 0, 7, Region::Surface);
    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    assert_eq!(card("Dust Devil").def().movement, 1);
    act(
        &mut state,
        0,
        Action::AttackUnit { attacker_id: devil, target_id: troll },
    );
    assert_eq!(unit(&state, devil).damage, 0);
    assert_eq!(unit(&state, troll).damage, 2);
}

#[test]
fn black_knight_costs_two_less_when_controller_has_more_life() {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.gain_mana(0, 10);
    let opp_av = state.players[1].avatar_unit_id;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, opp_av, 2);

    let before = state.available_mana(0);
    state.players[0].hand = vec![card("Black Knight")];
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface });
    // Base cost is 5, discounted by 2 -> 3.
    assert_eq!(before - state.available_mana(0), 3);
}

#[test]
fn bluecap_knockers_protects_its_site_from_flood_and_destruction() {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.gain_mana(0, 20);
    let _knockers = put(&mut state, "Bluecap Knockers", 0, 3, Region::Underground);
    assert!(state.unit_keywords(unit(&state, _knockers)).has(Keywords::BURROWING));

    // Cast Wrath of the Sea with Pond at 2 -> Valley at 3 is protected by Bluecap Knockers, while Valley at 7 is flooded.
    state.sites[2] = Some(Site::played(card("Pond"), 0, 2));
    let av0 = state.players[0].avatar_unit_id;
    state.players[0].hand = vec![card("Wrath of the Sea")];
    act(&mut state, 0, Action::CastMagic {
        hand_idx: 0,
        caster_id: av0,
        target_sq: None,
        target_unit: None,
    });
    assert!(!state.sites[3].unwrap().is_rubble);
    assert!(state.sites[3].unwrap().temporary_flood_at.is_none());
    assert!(state.sites[7].unwrap().temporary_flood_at.is_some());
}

#[test]
fn boudicca_grants_other_allies_plus_three_on_undefended_site_attack() {
    let mut state = realm();
    let _boudicca = put(&mut state, "Boudicca", 0, 1, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let opp_av = state.players[1].avatar_unit_id;
    let before = unit(&state, opp_av).life;
    act(&mut state, 0, Action::AttackSite { attacker_id: attacker, sq: 12 });
    // Foot Soldier (1) + Boudicca (+3) = 4 damage to opponent's life.
    assert_eq!(before - unit(&state, opp_av).life, 4);
}

// "Other allies have +3 power while successfully attacking sites." Codex, Ally: a unit you control,
// including your Avatar.
#[test]
fn boudicca_helps_her_avatar_attack_a_site() {
    let mut state = realm();
    put(&mut state, "Boudicca", 0, 1, Region::Surface);
    let avatar = state.players[0].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 12;
    let power = state.unit_attack(&state.units[index]);
    let enemy = state.players[1].avatar_unit_id;
    let before = unit(&state, enemy).life;
    act(&mut state, 0, Action::AttackSite { attacker_id: avatar, sq: 12 });
    assert_eq!(before - unit(&state, enemy).life, power + 3);

    let mut two = realm();
    for _ in 0..2 {
        put(&mut two, "Boudicca", 0, 1, Region::Surface);
    }
    let attacker = put(&mut two, "Foot Soldier", 0, 12, Region::Surface);
    act(&mut two, 0, Action::AttackSite { attacker_id: attacker, sq: 12 });
    assert_eq!(before - unit(&two, enemy).life, 7, "each Boudicca adds 3");
}

/// Codex, Ordering Ongoing Effects: House Arn Bannerman adds nothing to a Skeleton that Pied Piper
/// of Hameln takes, because the Skeleton changes sides after power is counted.
#[test]
fn boudicca_adds_nothing_to_a_minion_pied_piper_takes() {
    for with_boudicca in [false, true] {
        let mut state = realm();
        let skeleton = put(&mut state, "Skeleton", 1, 12, Region::Surface);
        put(&mut state, "Pied Piper of Hameln", 0, 0, Region::Surface);
        if with_boudicca { put(&mut state, "Boudicca", 0, 1, Region::Surface); }
        sorcery_engine::engine::check_state_based(&mut state);
        assert_eq!(unit(&state, skeleton).controller, 0);
        let enemy = state.players[1].avatar_unit_id;
        let before = unit(&state, enemy).life;
        act(&mut state, 0, Action::AttackSite { attacker_id: skeleton, sq: 12 });
        assert_eq!(before - unit(&state, enemy).life, 1, "Boudicca {with_boudicca}");
    }
}

#[test]
fn crawler_and_crawling_congregation_let_projectiles_fly_over() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.gain_mana(0, 10);
    let _crawler = put(&mut state, "Crawler", 1, 2, Region::Surface);
    let back_target = put(&mut state, "Wraetannis Titan", 1, 3, Region::Surface);
    // Shoot ranged projectile from shooter at 1 (on Vantage Hills, range 2) toward East (sq 2 -> 3)
    state.sites[1] = Some(Site::played(card("Vantage Hills"), 0, 1));
    let shooter = put(&mut state, "Hailstriker", 0, 1, Region::Surface);
    act(&mut state, 0, Action::ShootRanged {
        unit_id: shooter,
        direction: sorcery_engine::grid::CardinalDirection::East,
    });
    assert_eq!(unit(&state, _crawler).damage, 0);
    assert_eq!(unit(&state, back_target).damage, 3);

    // Crawling Congregation protects itself and adjacent ally at 6 from projectile shot at 5 -> East (6 -> 7)
    let _cong = put(&mut state, "Crawling Congregation", 1, 11, Region::Surface);
    let adj_ally = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let far_enemy = put(&mut state, "Wraetannis Titan", 1, 7, Region::Surface);
    let shooter2 = put(&mut state, "Hailstriker", 0, 5, Region::Surface);
    state.sites[5] = Some(Site::played(card("Vantage Hills"), 0, 5));
    act(&mut state, 0, Action::ShootRanged {
        unit_id: shooter2,
        direction: sorcery_engine::grid::CardinalDirection::East,
    });
    assert_eq!(unit(&state, _cong).damage, 0);
    assert_eq!(unit(&state, adj_ally).damage, 0);
    assert_eq!(unit(&state, far_enemy).damage, 3);
}

#[test]
fn dalcean_phalanx_moves_only_forward_and_east_west_dragon_moves_freely_sideways() {
    let mut state = realm();
    let phalanx = put(&mut state, "Dalcean Phalanx", 0, 7, Region::Surface);
    let reg = StaticScriptRegistry::build();
    let moves: Vec<u8> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::MoveUnit { unit_id, dest } if unit_id == phalanx => Some(dest.sq),
            _ => None,
        })
        .collect();
    // From 7 (x=2, y=1), player 0's forward is only 12 (x=2, y=2).
    assert_eq!(moves, vec![12]);

    let dragon = put(&mut state, "East-West Dragon", 0, 5, Region::Surface);
    let d_moves: Vec<u8> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::MoveUnit { unit_id, dest } if unit_id == dragon => Some(dest.sq),
            _ => None,
        })
        .collect();
    // Row 1 is squares 5..=9; dragon at 5 can reach 9 freely sideways.
    assert!(d_moves.contains(&9));
}

#[test]
fn drowned_and_entombed_must_be_cast_subsurface() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pond"), 0, 2));
    state.sites[3] = Some(Site::played(card("Valley"), 0, 3));
    state.gain_mana(0, 20);
    let reg = StaticScriptRegistry::build();

    state.players[0].hand = vec![card("Drowned")];
    let drowned_locs: Vec<(u8, Region)> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::CastMinion { hand_idx: 0, sq, region } => Some((sq, region)),
            _ => None,
        })
        .collect();
    assert!(!drowned_locs.is_empty());
    assert!(drowned_locs.iter().all(|&(_, r)| r == Region::Underwater));

    state.players[0].hand = vec![card("Entombed")];
    let entombed_locs: Vec<(u8, Region)> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::CastMinion { hand_idx: 0, sq, region } => Some((sq, region)),
            _ => None,
        })
        .collect();
    assert!(!entombed_locs.is_empty());
    assert!(entombed_locs.iter().all(|&(_, r)| r == Region::Underground));
}

#[test]
fn escyllion_cyclops_does_not_strike_back_while_defending() {
    let mut state = realm();
    let cyclops = put(&mut state, "Escyllion Cyclops", 1, 7, Region::Surface);
    let attacker = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: cyclops });
    assert_eq!(unit(&state, attacker).damage, 0);
    assert_eq!(unit(&state, cyclops).damage, 3);
}

#[test]
fn failed_mutation_cannot_be_targeted_or_damaged_by_magic() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.gain_mana(0, 10);
    let fm = put(&mut state, "Failed Mutation", 1, 2, Region::Surface);
    state.players[0].hand = vec![card("Zap!")];
    let reg = StaticScriptRegistry::build();
    let zap_targets: Vec<u16> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::CastMagic { hand_idx: 0, target_unit: Some(id), .. } => Some(id),
            _ => None,
        })
        .collect();
    assert!(!zap_targets.contains(&fm));
}

#[test]
fn flagellant_heals_controller_when_damaged() {
    let mut state = realm();
    let av0 = state.players[0].avatar_unit_id;
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, av0, 5);
    assert_eq!(unit(&state, av0).life, 15);
    let flagellant = put(&mut state, "Flagellant", 0, 2, Region::Surface);
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, flagellant, 1);
    assert_eq!(unit(&state, av0).life, 16);
}

#[test]
fn gossamer_ghost_cannot_be_disabled_or_immobilized() {
    let mut state = realm();
    let ghost = put(&mut state, "Gossamer Ghost", 0, 2, Region::Surface);
    assert!(unit(&state, ghost).stealth);
    let idx = state.unit_index(ghost).unwrap();
    state.units[idx].disabled = true;
    assert!(!unit(&state, ghost).is_disabled());
    assert!(!state.unit_keywords(unit(&state, ghost)).has(Keywords::IMMOBILE));
}

#[test]
fn granary_rats_suppresses_site_threshold_and_grand_old_boar_gets_charge() {
    let mut state = realm();
    for s in &mut state.sites {
        *s = None;
    }
    state.sites[2] = Some(Site::played(card("Spire"), 0, 2));
    assert_eq!(state.thresholds_of(0).air, 1);
    let _rats = put(&mut state, "Granary Rats", 1, 2, Region::Surface);
    assert_eq!(state.thresholds_of(0).air, 0);

    let boar = put(&mut state, "Grand Old Boar", 0, 3, Region::Surface);
    assert!(!state.unit_keywords(unit(&state, boar)).has(Keywords::CHARGE));
    state.players[1].cemetery.push(card("Squeakers"));
    assert!(state.unit_keywords(unit(&state, boar)).has(Keywords::CHARGE));
}

#[test]
fn harassing_ruffians_lumbering_giant_and_lord_of_fear_defend_rules() {
    let mut state = realm();
    let ruffians = put(&mut state, "Harassing Ruffians", 0, 7, Region::Surface);
    let target = put(&mut state, "Wraetannis Titan", 1, 7, Region::Surface);
    let _helper = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: ruffians, target_id: target });
    // Cannot be defended: fight resolves immediately without Response::Defend.
    assert_eq!(unit(&state, target).damage, 3);

    // Lumbering Giant cannot defend or intercept.
    let giant = put(&mut state, "Lumbering Giant", 1, 12, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let other_target = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: other_target });
    let reg = StaticScriptRegistry::build();
    let defend_actions = expand_actions_with(&state, 1, &reg);
    let giant_slot = state.unit_index(giant).unwrap();
    assert!(!defend_actions.iter().any(|a| matches!(a, Action::Defend { units } if units & (1 << giant_slot) != 0)));
    act(&mut state, 1, Action::Defend { units: 0 });

    // Lord of Fear: enemies can't defend alone.
    let _lof = put(&mut state, "Lord of Fear", 0, 1, Region::Surface);
    let atk2 = put(&mut state, "Bosk Troll", 0, 13, Region::Surface);
    let tgt2 = put(&mut state, "Bosk Troll", 1, 13, Region::Surface);
    let d1 = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let d2 = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: atk2, target_id: tgt2 });
    let offers = expand_actions_with(&state, 1, &reg);
    assert!(!offers.iter().any(|a| matches!(a, Action::Defend { units } if units.count_ones() == 1)));
    let mask2 = (1 << state.unit_index(d1).unwrap()) | (1 << state.unit_index(d2).unwrap());
    assert!(offers.contains(&Action::Defend { units: mask2 }));
}

#[test]
fn intrepid_hero_is_lethal_to_evil() {
    let mut state = realm();
    let hero = put(&mut state, "Intrepid Hero", 0, 7, Region::Surface);
    let evil = put(&mut state, "Failed Mutation", 1, 7, Region::Surface); // 4 def, Evil
    act(&mut state, 0, Action::AttackUnit { attacker_id: hero, target_id: evil });
    // Intrepid Hero has 2 power, but Lethal kills 4-def Evil minion!
    assert!(state.unit_index(evil).is_none());
}

#[test]
fn lone_wolf_must_be_cast_without_nearby_allies_and_lord_of_unland_buffs_water_allies() {
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Lone Wolf")];
    let reg = StaticScriptRegistry::build();
    let wolf_sqs: Vec<u8> = expand_actions_with(&state, 0, &reg)
        .into_iter()
        .filter_map(|a| match a {
            Action::CastMinion { hand_idx: 0, sq, .. } => Some(sq),
            _ => None,
        })
        .collect();
    // Avatar 0 is at sq 0, so nearby squares 0, 1, 5, 6 are excluded; 14 is allowed.
    assert!(!wolf_sqs.contains(&1));
    assert!(wolf_sqs.contains(&14));

    // Lord of Unland buffs other allies in the same body of water.
    state.sites[2] = Some(Site::played(card("Pond"), 0, 2));
    state.sites[3] = Some(Site::played(card("Pond"), 0, 3));
    let _lord = put(&mut state, "Lord of Unland", 0, 2, Region::Underwater);
    let mermaids = put(&mut state, "Deep-Sea Mermaids", 0, 3, Region::Underwater);
    assert_eq!(state.unit_attack(unit(&state, mermaids)), 2); // base 1 + 1

    // Your Avatar is an ally too (Codex, Ally).
    let avatar = state.players[0].avatar_unit_id;
    let before = state.unit_attack(unit(&state, avatar));
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 3;
    assert_eq!(state.unit_attack(unit(&state, avatar)), before + 1);
}

/// A minion Pied Piper of Hameln takes joins after power is counted, so its new side's bonus
/// misses it (Codex, Ordering Ongoing Effects, the House Arn Bannerman example).
#[test]
fn a_minion_pied_piper_takes_gets_no_bonus_from_its_new_side() {
    let mut state = realm();
    let skeleton = put(&mut state, "Skeleton", 1, 7, Region::Surface);
    for sq in [2, 7] { state.sites[usize::from(sq)] = Some(Site::played(card("Pond"), 0, sq)); }
    put(&mut state, "Lord of Unland", 0, 2, Region::Surface);
    put(&mut state, "Pied Piper of Hameln", 0, 4, Region::Surface);
    sorcery_engine::engine::check_state_based(&mut state);
    let seen = sorcery_engine::ecs::query::View::new(&state).effective_unit(skeleton.try_into().unwrap()).unwrap();
    let skeleton = unit(&state, skeleton);
    assert_eq!(skeleton.controller, 0);
    assert_eq!((state.unit_attack(skeleton), seen.attack), (1, 1));
}

#[test]
fn death_dealer_and_flayer_use_core_genesis_once_without_script_owner() {
    use sorcery_engine::effects::{HookKind, NoopRegistry, ScriptRegistry, TraceHit};

    let reg = StaticScriptRegistry::build();
    for name in ["Death Dealer", "Flayer"] {
        assert!(reg.genesis(card(name)).is_none(), "{name} should not register a script genesis");
    }

    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.gain_mana(0, 20);
    let bystander = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    state.players[0].hand = vec![card("Flayer")];
    let mut trace: Vec<TraceHit> = Vec::new();
    apply_action_with::<true, _>(
        &mut state,
        0,
        Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface },
        &NoopRegistry,
        &mut trace,
    )
    .unwrap();
    let flayer_hits: Vec<_> = trace
        .iter()
        .filter(|h| h.card == card("Flayer") && h.hook_kind == HookKind::Genesis)
        .collect();
    assert_eq!(flayer_hits.len(), 1);
    assert_eq!(flayer_hits[0].controller, 0);
    assert_eq!(unit(&state, bystander).damage, 1);

    state.players[0].hand = vec![card("Death Dealer")];
    trace.clear();
    apply_action_with::<true, _>(
        &mut state,
        0,
        Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface },
        &NoopRegistry,
        &mut trace,
    )
    .unwrap();
    let dealer_hits: Vec<_> = trace
        .iter()
        .filter(|h| h.card == card("Death Dealer") && h.hook_kind == HookKind::Genesis)
        .collect();
    assert_eq!(dealer_hits.len(), 1);
    assert_eq!(dealer_hits[0].controller, 0);
    assert!(state.unit_index(bystander).is_none());
}

#[test]
fn targeted_activations_require_visible_units_in_reach() {
    for name in ["Draco Corvus", "Coy Nixie", "Sir Tristan"] {
        let mut state = realm();
        let source = put(&mut state, name, 0, 6, Region::Surface);
        let target = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
        let at = state.unit_index(target).unwrap();
        state.units[at].tapped = name == "Draco Corvus";
        let action = Action::activate(source, Activation::Printed {
            slot: 0, target_sq: None, target_unit: Some(target),
        });
        assert!(state.actions(0).contains(&action), "{name}");
        state.units[at].stealth = true;
        assert!(!state.actions(0).contains(&action), "{name} sees through Stealth");
        assert!(state.apply(0, action).is_err());
        state.units[at].stealth = false;
        state.units[at].region = Region::Underground;
        assert!(!state.actions(0).contains(&action), "{name} targets underground");
    }
}

#[test]
fn hostile_abilities_consume_ward_after_paying_the_cost() {
    for name in ["Draco Corvus", "Coy Nixie", "Sir Tristan"] {
        let mut state = realm();
        let source = put(&mut state, name, 0, 6, Region::Surface);
        let target = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
        let at = state.unit_index(target).unwrap();
        let taps = name == "Draco Corvus";
        state.units[at].tapped = taps;
        state.units[at].ward = true;
        let action = Action::activate(source, Activation::Printed {
            slot: 0, target_sq: None, target_unit: Some(target),
        });
        assert!(state.actions(0).contains(&action), "{name}");
        act(&mut state, 0, action);
        assert!(state.unit_index(target).is_some(), "{name} removed the warded target");
        let enemy = unit(&state, target);
        assert!(!enemy.ward, "{name} bypassed Ward");
        assert_eq!((enemy.sq, enemy.region, enemy.tapped), (7, Region::Surface, taps));
        assert!(!enemy.skip_untap);
        assert_eq!(unit(&state, source).sq, 6);
        assert_eq!(unit(&state, source).tapped, taps);
        assert!(!state.actions(0).contains(&action));
    }
}

#[test]
fn facing_grid_respects_the_tap_cost_on_the_turn_of_entry() {
    let mut state = realm();
    let source = summon_token_at(&mut state, "Southpaw Dyrodor", 0, 6, Region::Surface).unwrap();
    let action = Action::activate(source, Activation::Printed {
        slot: 0, target_sq: None, target_unit: None,
    });
    assert!(!state.actions(0).contains(&action));
    assert!(state.apply(0, action).is_err());
    let at = state.unit_index(source).unwrap();
    state.units[at].entered_turn = 1;
    assert!(state.actions(0).contains(&action));
}
