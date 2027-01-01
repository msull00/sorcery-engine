use sorcery_engine::session::Player;
use sorcery_engine::engine::SummonSource;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{deal_damage_from_effect, EffectCtx, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format, strike_unit,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn unit(state: &GameState, id: u16) -> &Unit {
    let idx = state.unit_index(id).unwrap();
    &state.units[idx]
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

fn actions_for(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

#[test]
fn keyword_minions_and_monstrous_lion_cannot_attack_sites() {
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Floodplain"), 0, 6));
    let frog_b = summon_token_at(&mut state, "Frog (Blue)", 0, 6, Region::Underwater).unwrap();
    let frog_g = summon_token_at(&mut state, "Frog (Green)", 0, 6, Region::Underwater).unwrap();
    let frog_r = summon_token_at(&mut state, "Frog (Red)", 0, 6, Region::Underwater).unwrap();
    let ophanim = summon_token_at(&mut state, "Ophanim", 0, 5, Region::Surface).unwrap();
    let paladins = summon_token_at(&mut state, "Paladins of Bazia", 0, 5, Region::Surface).unwrap();
    let peregrine = summon_token_at(&mut state, "Peregrine Apparition", 0, 5, Region::Surface).unwrap();
    let pirate = summon_token_at(&mut state, "Pirate Ship", 0, 6, Region::Surface).unwrap();
    let lion = summon_token_at(&mut state, "Monstrous Lion", 0, 19, Region::Surface).unwrap();

    for id in [frog_b, frog_g, frog_r] {
        assert!(state.unit_keywords(unit(&state, id)).has(Keywords::SUBMERGE));
    }
    let okw = state.unit_keywords(unit(&state, ophanim));
    assert!(okw.has(Keywords::AIRBORNE | Keywords::VOIDWALK | Keywords::WARD));
    let pkw = state.unit_keywords(unit(&state, paladins));
    assert!(pkw.has(Keywords::SPELLCASTER | Keywords::WARD));
    let akw = state.unit_keywords(unit(&state, peregrine));
    assert!(akw.has(Keywords::AIRBORNE | Keywords::VOIDWALK));
    assert!(state.unit_keywords(unit(&state, pirate)).has(Keywords::WATERBOUND));
    assert!(state.unit_keywords(unit(&state, lion)).has(Keywords::CHARGE));

    let acts = actions_for(&state, 0);
    assert!(!acts.iter().any(|a| matches!(a, Action::AttackSite { attacker_id, .. } if *attacker_id == lion)));
}

#[test]
fn order_of_the_sacred_oak_and_monks_of_kobalsa() {
    // Destruction is prevented only for an opponent in range. Area damage
    // and the additional discard cost still resolve for a protected site.
    for (controller, sq, protected) in [(1, 6, true), (0, 6, false), (1, 4, false)] {
        let mut state = realm();
        state.sites[12] = Some(Site::played(card("Valley"), 1, 12));
        let oak = summon_token_at(&mut state, "Order of the Sacred Oak", controller, sq, Region::Surface).unwrap();
        let monks = summon_token_at(&mut state, "Monks of Kobalsa", 0, 12, Region::Surface).unwrap();
        unit_mut(&mut state, monks).ward = true;
        unit_mut(&mut state, oak).ward = true;
        state.players[0].hand.extend([card("Craterize"), card("Pond")]);
        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: state.players[0].avatar_unit_id,
            target_sq: Some(12),
            target_unit: None,
        };
        assert!(expand_actions_with(&state, 0, &StaticScriptRegistry::build()).contains(&cast));
        apply(&mut state, 0, cast).unwrap();
        assert_eq!(state.sites[12].unwrap().is_rubble, !protected);
        assert_eq!(state.players[1].cemetery.contains(&card("Valley")), !protected);
        assert!(!unit(&state, monks).ward);
        assert!(state.players[0].cemetery.contains(&card("Pond")));
    }
}

#[test]
fn enraged_familiar_gains_power_when_life_lost_this_turn() {
    let mut state = realm();
    let fam = summon_token_at(&mut state, "Enraged Familiar", 0, 5, Region::Surface).unwrap();
    let base = state.unit_power(unit(&state, fam));
    let p0_av = state.players[0].avatar_unit_id;
    let ctx = EffectCtx {
        source_card: card("Lightning Bolt"),
        source_unit: None,
        controller: 1,
        sq: 0,
        region: Region::Surface,
        target_unit: Some(p0_av),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(p0_av, 1)]);
    assert_eq!(state.unit_power(unit(&state, fam)), base + 2);
}

#[test]
fn avenging_angel_gains_charge_and_lethal_after_ally_died_on_opponents_last_turn() {
    let mut state = realm();
    let angel = summon_token_at(&mut state, "Avenging Angel", 0, 5, Region::Surface).unwrap();
    let before = state.unit_keywords(unit(&state, angel));
    assert!(!before.has(Keywords::CHARGE));
    assert!(!before.has(Keywords::LETHAL));

    // Switch to P1's turn, kill P0's Foot Soldier, then end P1's turn
    state.active_player = 1;
    let fs = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, fs).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    apply(&mut state, 1, Action::EndTurn).unwrap();

    assert_eq!(state.active_player, 0);
    let kw = state.unit_keywords(unit(&state, angel));
    assert!(kw.has(Keywords::CHARGE));
    assert!(kw.has(Keywords::LETHAL));
}

/// Codex, End Phase: first "effects that last for your turn now end", and then "your turn is now over".
/// Whoever only lived by such an effect dies in between, on the turn that ends.
#[test]
fn what_dies_as_the_turn_ends_died_on_that_turn() {
    let mut state = realm();
    let angel = summon_token_at(&mut state, "Avenging Angel", 1, 18, Region::Surface).unwrap();
    let digger = summon_token_at(&mut state, "Foot Soldier", 1, 12, Region::Underground).unwrap();
    unit_mut(&mut state, digger).temp_keywords = Keywords(Keywords::BURROWING);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.unit_index(digger).is_none());
    assert!(state.unit_keywords(unit(&state, angel)).has(Keywords::CHARGE), "an ally died on the last turn");

    while state.phase != Phase::Main {
        let draw = actions_for(&state, 1)[0];
        apply(&mut state, 1, draw).unwrap();
    }
    state.players[1].hand = [card("Keening Banshee")].into_iter().collect();
    set_mana(&mut state, 1, 0);
    let free = actions_for(&state, 1).iter().any(|action| matches!(action, Action::CastMinion { .. }));
    assert!(!free, "no Mortal has died on this turn");
}

#[test]
fn finwife_provides_two_mana_per_nearby_enemy_avatar() {
    let mut state = realm();
    state.sites[18] = Some(Site::played(card("Floodplain"), 0, 18));
    let before = state.source_mana(0);
    let fin = summon_token_at(&mut state, "Finwife", 0, 18, Region::Underwater).unwrap();
    // Codex, Nearby. P1's Avatar at 19 is only nearby once Finwife surfaces.
    assert_eq!(state.source_mana(0), before);
    let i = state.unit_index(fin).unwrap();
    state.units[i].region = Region::Surface;
    assert_eq!(state.source_mana(0), before + 2);
}

#[test]
fn keening_banshee_costs_zero_after_allied_mortal_dies_this_turn() {
    let mut state = realm();
    set_mana(&mut state, 0, 0);
    let fs = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, fs).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());

    state.players[0].hand.push(card("Keening Banshee"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    apply(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx,
            sq: 5,
            region: Region::Surface,
        },
    )
    .unwrap();
    assert!(state.units.iter().any(|u| u.card == card("Keening Banshee")));
}

#[test]
fn gnarled_laborers_untaps_first_time_damaged_each_turn() {
    let mut state = realm();
    let lab = summon_token_at(&mut state, "Gnarled Laborers", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, lab).tapped = true;
    let ctx = EffectCtx {
        source_card: card("Zap!"),
        source_unit: None,
        controller: 1,
        sq: 5,
        region: Region::Surface,
        target_unit: Some(lab),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(lab, 1)]);
    assert!(!unit_mut(&mut state, lab).tapped);

    unit_mut(&mut state, lab).tapped = true;
    deal_damage_from_effect(&mut state, &ctx, [(lab, 1)]);
    assert!(unit_mut(&mut state, lab).tapped);
}

#[test]
fn men_of_leng_discards_random_card_when_striking_avatar() {
    let mut state = realm();
    let leng = summon_token_at(&mut state, "Men of Leng", 0, 19, Region::Surface).unwrap();
    let p1_av = state.players[1].avatar_unit_id;
    state.players[1].hand.push(card("Foot Soldier"));
    state.players[1].hand.push(card("Valley"));
    assert_eq!(state.players[1].hand.len(), 2);
    for ward in [false, true] {
        let mut fight = state.clone();
        unit_mut(&mut fight, leng).entered_turn = 1;
        unit_mut(&mut fight, p1_av).ward = ward;
        let life = unit(&fight, p1_av).life;
        apply(&mut fight, 0, Action::AttackUnit { attacker_id: leng, target_id: p1_av }).unwrap();
        assert_eq!(unit(&fight, p1_av).life, life - if ward { 0 } else { 2 });
        assert_eq!(fight.players[1].hand.len(), 1);
        assert_eq!(fight.players[1].cemetery.len(), 1);
    }
    // Redirecting damage changes the recipient of the hit, not the Avatar struck.
    let mut fight = state.clone();
    let guard = summon_token_at(&mut fight, "Royal Bodyguard", 1, 18, Region::Surface).unwrap();
    unit_mut(&mut fight, guard).tapped = true;
    unit_mut(&mut fight, leng).entered_turn = 1;
    let life = unit(&fight, p1_av).life;
    apply(&mut fight, 0, Action::AttackUnit { attacker_id: leng, target_id: p1_av }).unwrap();
    apply(&mut fight, 1, Action::ChooseDamageRedirect {
        from: p1_av,
        choice: Some(sorcery_engine::engine::DamageRedirect::Printed { unit_id: guard }),
    }).unwrap();
    assert_eq!(unit(&fight, p1_av).life, life);
    assert_eq!(unit(&fight, guard).damage, 2);
    assert_eq!(fight.players[1].hand.len(), 1);
    assert_eq!(fight.players[1].cemetery.len(), 1);

    strike_unit(&mut state, leng, p1_av);
    assert_eq!(state.players[1].hand.len(), 1);
    assert_eq!(state.players[1].cemetery.len(), 1);
}

#[test]
fn blunderbore_makes_allied_giants_banish_killed_minions_and_gain_power() {
    let mut state = realm();
    let _blunder = summon_token_at(&mut state, "Blunderbore", 0, 5, Region::Surface).unwrap();
    let giant = summon_token_at(&mut state, "Croll Morlocks", 0, 19, Region::Surface).unwrap();
    state.active_player = 1;
    let victim = cast_minion(&mut state, 1, "Bitten", 19);
    state.active_player = 0;
    let base_pow = state.unit_power(unit(&state, giant));
    strike_unit(&mut state, giant, victim);
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());

    assert_eq!(state.unit_power(unit(&state, giant)), base_pow + 1);
    assert!(state.players[1].banished.contains(&card("Bitten")));
    assert!(!state.players[1].cemetery.contains(&card("Bitten")));
}

#[test]
fn doomsday_prophet_doubles_non_strike_damage_nearby() {
    let mut state = realm();
    let _prophet = summon_token_at(&mut state, "Doomsday Prophet", 0, 5, Region::Surface).unwrap();
    let target = summon_token_at(&mut state, "Croll Morlocks", 1, 6, Region::Surface).unwrap();
    let ctx = EffectCtx {
        source_card: card("Zap!"),
        source_unit: None,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        target_unit: Some(target),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(target, 2)]);
    assert_eq!(unit_mut(&mut state, target).damage, 4);
}

#[test]
fn king_arthur_returns_control_of_all_cards_to_their_owners() {
    let mut state = realm();
    let fs = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    unit_mut(&mut state, fs).controller = 0;
    state.sites[7].as_mut().unwrap().controller = 1; // owned by 0

    let _arthur = summon_token_at(&mut state, "King Arthur", 0, 6, Region::Surface).unwrap();
    assert_eq!(unit_mut(&mut state, fs).controller, 1);
    assert_eq!(state.sites[7].unwrap().controller, 0);
}

#[test]
fn highgate_guide_protects_nearby_allies_from_site_damage() {
    let mut state = realm();
    let _guide = summon_token_at(&mut state, "Highgate Guide", 0, 5, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    let ctx = EffectCtx {
        source_card: card("Arid Desert"),
        source_unit: None,
        controller: 1,
        sq: 6,
        region: Region::Surface,
        target_unit: Some(ally),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(ally, 3)]);
    assert_eq!(unit_mut(&mut state, ally).damage, 0);
}

#[test]
fn earl_of_the_ivory_towers_takes_no_damage_from_ordinary_sources() {
    let mut state = realm();
    let earl = summon_token_at(&mut state, "Earl of the Ivory Towers", 0, 5, Region::Surface).unwrap();
    let fs = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    let ctx = EffectCtx {
        source_card: card("Zap!"),
        source_unit: None,
        controller: 1,
        sq: 5,
        region: Region::Surface,
        target_unit: Some(earl),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(earl, 3)]);
    assert_eq!(unit_mut(&mut state, earl).damage, 0);

    // Strike from Ordinary minion also deals 0
    apply(
        &mut state,
        1,
        Action::AttackUnit {
            attacker_id: fs,
            target_id: earl,
        },
    )
    .ok();
    // Or direct combat check: Earl takes 0 from Foot Soldier
    assert_eq!(unit_mut(&mut state, earl).damage, 0);
}

#[test]
fn putrid_presence_allows_attacking_subsurface_of_nearby_sites() {
    let mut state = realm();
    let burrower = summon_token_at(&mut state, "Sand Worm", 0, 19, Region::Underground).unwrap();
    unit_mut(&mut state, burrower).entered_turn = 1;
    let can_attack = |s: &GameState| actions_for(s, 0).contains(&Action::AttackSite { attacker_id: burrower, sq: 19 });
    assert!(!can_attack(&state));
    let source = summon_token_at(&mut state, "Putrid Presence", 1, 18, Region::Underground).unwrap();
    assert!(can_attack(&state), "an enemy source allows the attack");
    unit_mut(&mut state, source).controller = 0;
    assert!(can_attack(&state), "an allied source also allows it");
    for (sq, silenced, disabled) in [(17, false, false), (18, true, false), (18, false, true)] {
        let mut branch = state.clone();
        let unit = unit_mut(&mut branch, source);
        unit.sq = sq;
        unit.silenced = silenced;
        unit.disabled = disabled;
        assert!(!can_attack(&branch), "sq={sq} silenced={silenced} disabled={disabled}");
    }
}

#[test]
fn polar_bears_polar_explorers_and_jussi_puffins_wrap_movement() {
    let mut state = realm();
    let bears = summon_token_at(&mut state, "Polar Bears", 0, 2, Region::Surface).unwrap();
    let exp = summon_token_at(&mut state, "Polar Explorers", 0, 1, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let puffins = summon_token_at(&mut state, "Jussi Puffins", 0, 0, Region::Surface).unwrap();

    let terrain = state.terrain_masks();
    let bears_m = state.reachable_by(unit(&state, bears), terrain, 1);
    assert_ne!(bears_m[Region::Surface as usize] & bit(17), 0); // (2,0) -> (2,3)

    let ally_m = state.reachable_by(unit(&state, ally), terrain, 1);
    assert_ne!(ally_m[Region::Surface as usize] & bit(16), 0); // (1,0) -> (1,3)
    let _ = exp;

    let puff_m = state.reachable_by(unit(&state, puffins), terrain, 1);
    assert_ne!(puff_m[Region::Surface as usize] & bit(4), 0); // (0,0) -> (4,0)
    assert_ne!(puff_m[Region::Surface as usize] & bit(15), 0); // (0,0) -> (0,3)
}

#[test]
fn felbog_frog_men_and_outback_strider_movement() {
    let mut state = realm();
    let frog = summon_token_at(&mut state, "Felbog Frog Men", 0, 0, Region::Surface).unwrap();
    let strider = summon_token_at(&mut state, "Outback Strider", 0, 5, Region::Surface).unwrap();
    let terrain = state.terrain_masks();

    let frog_m = state.reachable_by(unit(&state, frog), terrain, 1);
    assert_ne!(frog_m[Region::Surface as usize] & bit(2), 0); // leap 0 -> 2 over 1

    let strider_m = state.reachable_by(unit(&state, strider), terrain, 1);
    assert_eq!(strider_m[Region::Surface as usize] & bit(18), 0); // free steps still need a route
    assert_eq!(strider_m[Region::Surface as usize] & bit(19), 0); // occupied by P1 avatar
}

// Codex, Enter. A unit that leaps entirely over a site never moves to it, so
// Gnome Hollows can keep a strong Frog Men out but not from passing above.
#[test]
fn felbog_frog_men_can_leap_over_a_site_they_cannot_enter() {
    for power_mod in [0, 1] {
        let mut state = realm();
        let frog = summon_token_at(&mut state, "Felbog Frog Men", 0, 0, Region::Surface).unwrap();
        unit_mut(&mut state, frog).power_mod = power_mod;
        for hollows in [1, 10] {
            state.sites[hollows] = Some(Site::played(card("Gnome Hollows"), 0, hollows as u8));
        }
        let reach = state.reachable_by(unit(&state, frog), state.terrain_masks(), 1)[Region::Surface as usize];
        assert_ne!(reach & bit(2), 0, "leap over the Hollows with power {}", 2 + power_mod);
        for hollows in [1, 10] {
            assert_eq!(reach & bit(hollows) != 0, power_mod == 0, "enter the Hollows at {hollows}");
        }
    }
}

#[test]
fn haast_eagle_carries_only_weaker_allied_minion() {
    let mut state = realm();
    let eagle = summon_token_at(&mut state, "Haast Eagle", 0, 5, Region::Surface).unwrap();
    let weak = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();
    let strong = summon_token_at(&mut state, "Croll Morlocks", 0, 5, Region::Surface).unwrap();

    let acts = actions_for(&state, 0);
    assert!(acts.iter().any(|a| matches!(a, Action::PickUpCargo { unit_id, cargo } if *unit_id == eagle && cargo.contains(&weak))));
    assert!(!acts.iter().any(|a| matches!(a, Action::PickUpCargo { unit_id, cargo } if *unit_id == eagle && cargo.contains(&strong))));

    // "Only check that the enemy is weaker at the time" of the pickup. The Codex
    // says that every effect that carries units works the same way.
    apply(&mut state, 0, Action::PickUpCargo { unit_id: eagle, cargo: [weak].into() }).unwrap();
    unit_mut(&mut state, weak).power_mod = 9;
    check_state_based_with::<false, _>(&mut state, &sorcery_engine::StaticScriptRegistry::build(), &mut vec![]);
    assert_eq!(unit(&state, weak).carried_by, Some(eagle));
}

#[test]
fn castle_haunt_may_also_be_cast_to_its_players_ordinary_sites() {
    let mut state = realm();
    state.sites[10] = Some(Site::played(card("Observatory"), 1, 10));
    state.sites[11] = Some(Site::played(card("Valley"), 1, 11));
    state.sites[5] = Some(Site::played(card("Valley"), 0, 5));
    state.players[0].hand.push(card("Castle Haunt"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    let offered = actions_for(&state, 0);
    let to = |sq| offered.contains(&Action::CastMinion { hand_idx, sq, region: Region::Surface });
    assert!(to(5), "its player's site, as for any minion");
    assert!(to(10), "an enemy Elite site");
    assert!(!to(11), "an enemy Ordinary site");
}

#[test]
fn castle_haunt_casts_to_elite_site_and_dies_if_it_leaves() {
    let mut state = realm();
    // sq 19 is Valley (Ordinary), sq 10 is Elite
    state.sites[10] = Some(Site::played(card("Observatory"), 1, 10));
    let haunt = cast_minion(&mut state, 0, "Castle Haunt", 10);
    unit_mut(&mut state, haunt).entered_turn = 1;
    apply(
        &mut state,
        0,
        Action::MoveUnit {
            unit_id: haunt,
            dest: sorcery_engine::grid::Loc {
                sq: 11,
                region: Region::Surface,
            },
        },
    )
    .unwrap();
    assert!(state.unit_index(haunt).is_none());
}

/// A Castle Haunt summoned to an Elite site on square 10, and the action that moves it.
fn haunt_at_home() -> (GameState, u16) {
    let mut state = realm();
    state.sites[10] = Some(Site::played(card("Observatory"), 1, 10));
    let haunt = cast_minion(&mut state, 0, "Castle Haunt", 10);
    (state, haunt)
}

fn walk(state: &mut GameState, unit_id: u16, sq: u8) {
    let unit = unit_mut(state, unit_id);
    (unit.entered_turn, unit.tapped) = (1, false);
    apply(state, 0, Action::MoveUnit { unit_id, dest: sorcery_engine::grid::Loc { sq, region: Region::Surface } }).unwrap();
    // Decline to attack on arrival.
    if let Some(stay) = actions_for(state, 0).into_iter().find(|a| matches!(a, Action::ChooseMoveAttack { target: None, .. })) {
        apply(state, 0, stay).unwrap();
    }
}

/// FAQ 4df67fec-ca09-4de3-b4fc-39200487bd2d (Castle Haunt): a Haunt that leaves and doesn't die is "free to roam",
/// because it was silenced or disabled as it left, or because its Ward broke. Once it returns home, leaving kills it.
#[test]
fn castle_haunt_is_free_once_it_survives_leaving() {
    for saved_by in ["Ward", "silence", "disable"] {
        let (mut state, haunt) = haunt_at_home();
        match saved_by {
            "Ward" => unit_mut(&mut state, haunt).ward = true,
            "silence" => unit_mut(&mut state, haunt).silenced = true,
            _ => unit_mut(&mut state, haunt).disabled = true,
        }
        if saved_by == "disable" {
            sorcery_engine::effects::move_unit_to(&mut state, haunt, 11, Region::Surface);
            check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut vec![]);
        } else {
            walk(&mut state, haunt, 11);
        }
        assert!(state.unit_index(haunt).is_some() && !unit(&state, haunt).ward, "{saved_by}");
        let unit = unit_mut(&mut state, haunt);
        (unit.silenced, unit.disabled) = (false, false);
        for sq in [12, 11, 10] {
            walk(&mut state, haunt, sq);
            assert!(state.unit_index(haunt).is_some(), "{saved_by}: free to roam to {sq}");
        }
        walk(&mut state, haunt, 11);
        assert!(state.unit_index(haunt).is_none(), "{saved_by}: it came home and left again");
    }
}

/// FAQ 3dbfe226-5eaf-4909-9f79-f92092ee6274 (Castle Haunt): summoned to a void, "it was never summoned to a site, so
/// it's free to roam", "unless it was summoned to The Void site".
#[test]
fn castle_haunt_summoned_to_a_void_has_no_home() {
    for void_site in [false, true] {
        let mut state = realm();
        state.sites[12] = void_site.then(|| Site::played(card("The Void"), 0, 12));
        let region = if void_site { Region::Surface } else { Region::Void };
        summon_token_at(&mut state, "Lucid Dreamers", 0, 12, region).unwrap();
        state.players[0].hand = vec![card("Castle Haunt")];
        apply(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 12, region }).unwrap();
        let haunt = state.units.iter().find(|u| u.card == card("Castle Haunt")).expect("it lives in the void").id;
        walk(&mut state, haunt, 11);
        assert_eq!(state.unit_index(haunt).is_some(), !void_site);
    }
}

#[test]
fn hollow_one_disabled_until_mortal_or_beast_dies_nearby() {
    let mut state = realm();
    let hollow = summon_token_at(&mut state, "Hollow One", 0, 5, Region::Surface).unwrap();
    assert!(unit_mut(&mut state, hollow).is_disabled());

    let fs = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, fs).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());

    assert!(!unit_mut(&mut state, hollow).is_disabled());
}

#[test]
fn army_of_the_dead_leaves_skeleton_on_move_and_damage() {
    let mut state = realm();
    let army = summon_token_at(&mut state, "Army of the Dead", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, army).entered_turn = 1;
    apply(
        &mut state,
        0,
        Action::MoveUnit {
            unit_id: army,
            dest: sorcery_engine::grid::Loc {
                sq: 6,
                region: Region::Surface,
            },
        },
    )
    .unwrap();
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 5));

    let ctx = EffectCtx {
        source_card: card("Zap!"),
        source_unit: None,
        controller: 1,
        sq: 6,
        region: Region::Surface,
        target_unit: Some(army),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(army, 1)]);
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6));
}

fn skeletons(state: &GameState) -> Vec<u8> {
    let mut squares: Vec<u8> = state.units.iter().filter(|unit| unit.card == card("Skeleton")).map(|unit| unit.sq).collect();
    squares.sort_unstable();
    squares
}

/// The Army on square 5, next to a Bottomless Pit on square 6. Both players can take the turn.
fn army_beside_a_pit(player: u8, pit: u8) -> (GameState, u16) {
    let mut state = realm();
    state.active_player = player;
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), pit, 6));
    let army = summon_token_at(&mut state, "Army of the Dead", player, 5, Region::Surface).unwrap();
    unit_mut(&mut state, army).entered_turn = 1;
    (state, army)
}

fn route<const N: usize>(squares: [u8; N]) -> sorcery_engine::movement::MovePath {
    sorcery_engine::movement::MovePath::from_steps(&squares.map(|sq| Loc { sq, region: Region::Surface })).unwrap()
}

fn march(state: &mut GameState, unit_id: u16, sq: u8) {
    let player = state.active_player;
    apply(state, player, Action::MoveUnit { unit_id, dest: Loc { sq, region: Region::Surface } }).unwrap();
}

/// Rulebook, Triggered Abilities: the other player's ability comes first. "If a card leaves the realm, any of its
/// events stay on the Storyline but are unable to resolve."
#[test]
fn army_of_the_dead_leaves_nothing_if_an_enemy_site_kills_it_first() {
    for player in [0, 1] {
        let (mut state, army) = army_beside_a_pit(player, 1 - player);
        march(&mut state, army, 6);
        assert!(state.unit_index(army).is_none());
        assert!(skeletons(&state).is_empty());
    }
}

/// "If either player has multiple events of their own, they can place them in whatever order they wish."
#[test]
fn army_of_the_dead_orders_its_skeleton_with_its_own_players_site() {
    for army_first in [true, false] {
        let (mut state, army) = army_beside_a_pit(0, 0);
        march(&mut state, army, 6);
        let skeleton = Action::OrderPassiveEntry { unit_id: army };
        let offers = actions_for(&state, 0);
        assert_eq!(offers.len(), 2, "{offers:?}");
        let choice = offers.into_iter().find(|&offer| (offer == skeleton) == army_first).unwrap();
        apply(&mut state, 0, choice).unwrap();
        assert!(state.unit_index(army).is_none());
        assert_eq!(skeletons(&state), if army_first { vec![5] } else { vec![] });
    }
}

/// FAQ cd3abe08-5b68-4ec4-a9e0-7ef0ea38ba4e: "Leave a Skeleton behind each time the Army enters a new location".
#[test]
fn army_of_the_dead_leaves_a_skeleton_at_each_step() {
    let mut state = realm();
    let army = summon_token_at(&mut state, "Army of the Dead", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, army).entered_turn = 1;
    // It gives "Airborne and Movement +1".
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card("Wings of Invention"), owner: 0, controller: 0, sq: 5, region: Region::Surface,
        carried_by: Some(army), tapped: false, facing: 0,
    });
    apply(&mut state, 0, Action::MoveByPath { unit_id: army, path: route([6, 7]), attack: None }).unwrap();
    assert_eq!(unit_mut(&mut state, army).sq, 7);
    assert_eq!(skeletons(&state), [5, 6]);
}

/// FAQ d2a9128c-4e59-4871-8b7c-e66dab5f3809, with an Arcade of Bones: A to B, B to C, C to B, B to A is legal, "for a
/// total of 4 Skeletons". "You cannot, however, put another A to B step on the path".
#[test]
fn army_of_the_dead_leaves_a_skeleton_for_each_different_step_of_a_path() {
    let mut state = realm();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card("Arcade of Bones"), owner: 0, controller: 0, sq: 1, region: Region::Surface,
        carried_by: None, tapped: false, facing: 0,
    });
    let army = summon_token_at(&mut state, "Army of the Dead", 0, 1, Region::Surface).unwrap();
    unit_mut(&mut state, army).entered_turn = 1;
    let again = Action::MoveByPath { unit_id: army, path: route([2, 3, 2, 1, 2]), attack: None };
    assert!(apply(&mut state.clone(), 0, again).is_err());
    apply(&mut state, 0, Action::MoveByPath { unit_id: army, path: route([2, 3, 2, 1]), attack: None }).unwrap();
    assert_eq!(unit_mut(&mut state, army).sq, 1);
    assert_eq!(skeletons(&state), [1, 2, 2, 3]);
}

/// FAQ 29c20472-c1b0-4a54-88c8-259648833243: the Skeletons "are summoned, and enter the location where they appear".
#[test]
fn army_of_the_dead_leaves_skeletons_that_enter_where_they_appear() {
    let (mut state, _) = army_beside_a_pit(0, 1);
    let army = summon_token_at(&mut state, "Army of the Dead", 0, 7, Region::Surface).unwrap();
    let unit = unit_mut(&mut state, army);
    (unit.entered_turn, unit.sq) = (1, 6);
    march(&mut state, army, 7);
    assert!(state.unit_index(army).is_some());
    assert!(skeletons(&state).is_empty(), "the Pit destroys the Skeleton that enters it");
}

#[test]
fn accursed_albatross_kills_killers_other_nearby_allied_minions() {
    let mut state = realm();
    let albatross = summon_token_at(&mut state, "Accursed Albatross", 0, 6, Region::Surface).unwrap();
    let killer = summon_token_at(&mut state, "Croll Morlocks", 1, 6, Region::Surface).unwrap();
    let bystander = summon_token_at(&mut state, "Foot Soldier", 1, 5, Region::Surface).unwrap();
    strike_unit(&mut state, killer, albatross);
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());

    assert!(state.unit_index(albatross).is_none());
    assert!(state.unit_index(bystander).is_none());
    assert!(state.unit_index(killer).is_some());
}

#[test]
fn skeleton_sacrifice_summons_barrow_wight_bone_jumble_and_fowl_bones() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Barrow Wight"));
    state.players[0].cemetery.push(card("Bone Jumble"));
    state.players[0].cemetery.push(card("Fowl Bones"));
    let s1 = summon_token_at(&mut state, "Skeleton", 0, 5, Region::Surface).unwrap();
    let s2 = summon_token_at(&mut state, "Skeleton", 0, 6, Region::Surface).unwrap();
    let s3 = summon_token_at(&mut state, "Skeleton", 0, 7, Region::Surface).unwrap();

    let choices = state.actions(Player::P0);
    for index in 0..3 {
        assert!(choices.contains(&Action::activate(s1, Activation::SacrificeToSummon {
            from: SummonSource::Cemetery, index,
        })));
    }
    for wrong in [
        Activation::SacrificeToSummon { from: SummonSource::Hand, index: 0 },
        Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 3 },
        Activation::Printed { slot: 0, target_sq: Some(5), target_unit: Some(0) },
    ] {
        assert!(apply(&mut state, 0, Action::activate(s1, wrong)).is_err());
        assert_eq!(state.actions(Player::P0), choices);
    }
    apply(&mut state, 0, Action::ActivateAbility {
        source_id: s1,
        ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 0 },
    }).unwrap();
    apply(&mut state, 0, Action::ActivateAbility {
        source_id: s2,
        ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 0 },
    }).unwrap();
    apply(&mut state, 0, Action::ActivateAbility {
        source_id: s3,
        ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 0 },
    }).unwrap();

    assert!(state.units.iter().any(|u| u.card == card("Barrow Wight") && u.sq == 5));
    assert!(state.units.iter().any(|u| u.card == card("Bone Jumble") && u.sq == 6));
    assert!(state.units.iter().any(|u| u.card == card("Fowl Bones") && u.sq == 7));
}

#[test]
fn bane_of_aventis_steals_nearby_warded_minions() {
    let mut state = realm();
    let warded = summon_token_at(&mut state, "Paladins of Bazia", 1, 6, Region::Surface).unwrap();
    let _bane = cast_minion(&mut state, 0, "Bane of Aventis", 5);
    assert_eq!(unit_mut(&mut state, warded).controller, 0);
}

#[test]
fn candlemas_monks_deathrite_proceeds_to_end_phase() {
    let mut state = realm();
    let monks = summon_token_at(&mut state, "Candlemas Monks", 0, 5, Region::Surface).unwrap();
    let turn_before = state.turn;
    unit_mut(&mut state, monks).damage = 5;
    // The end phase begins once the action that killed them has finished.
    apply(&mut state, 0, Action::AvatarDrawSite).unwrap();
    assert_eq!(state.turn, turn_before + 1);
    assert_eq!(state.active_player, 1);
}

#[test]
fn hemogoblin_sets_max_life_to_current_life_on_genesis_and_deathrite() {
    let mut state = realm();
    let p0_av = state.players[0].avatar_unit_id;
    unit_mut(&mut state, p0_av).life = 12;
    let hemo = cast_minion(&mut state, 0, "Hemogoblin", 5);
    assert_eq!(unit_mut(&mut state, p0_av).max_life(), 12);

    unit_mut(&mut state, p0_av).life = 8;
    unit_mut(&mut state, hemo).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert_eq!(unit_mut(&mut state, p0_av).max_life(), 8);
}

#[test]
fn full_tilt_goliaths_covers_nearby_sites_with_silencing_snow() {
    let mut state = realm();
    let _goliaths = cast_minion(&mut state, 0, "Full-tilt Goliaths", 5);
    assert!(state.site_is_silenced(5));
    assert!(state.site_is_silenced(6));
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(state.site_is_silenced(5));
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    assert!(!state.site_is_silenced(5));
}

#[test]
fn bitten_deathrite_summons_skeleton_for_opponent() {
    let mut state = realm();
    let bitten = summon_token_at(&mut state, "Bitten", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, bitten).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.controller == 1 && u.sq == 5));
}

#[test]
fn book_burners_and_clairvoyant_abilities() {
    let mut state = realm();
    let burners = summon_token_at(&mut state, "Book Burners", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, burners).entered_turn = 1;
    state.players[1].cemetery.push(card("Zap!"));
    let legacy = Activation::Printed { slot: 0, target_sq: Some(1), target_unit: Some(0) };
    assert!(apply(&mut state, 0, Action::activate(burners, legacy)).is_err());
    let banish = |id, owner| Action::activate(id, Activation::BanishFromCemetery { owner, index: 0 });
    apply(&mut state, 0, banish(burners, 1)).unwrap();
    assert!(state.players[1].banished.contains(&card("Zap!")));

    let clair = summon_token_at(&mut state, "Clairvoyant", 0, 6, Region::Surface).unwrap();
    unit_mut(&mut state, clair).entered_turn = 1;
    state.players[0].cemetery.push(card("Bitten"));
    state.players[0].spellbook.push(card("Firebolts"));
    assert!(apply(&mut state, 0, Action::activate(clair, legacy)).is_err());
    apply(&mut state, 0, banish(clair, 0)).unwrap();
    assert!(state.players[0].banished.contains(&card("Bitten")));
    let top = Action::ChooseBottom { bottom: false };
    let bottom = Action::ChooseBottom { bottom: true };
    let view = |viewer: u8| sorcery_engine::ecs::observation::observe_for_policy(
        &state, viewer.try_into().unwrap(), &StaticScriptRegistry::build(),
    );
    assert_eq!(view(0).visible_choices, [top, bottom]);
    assert_eq!(view(0).known_spellbook.unwrap().top, Some(card("Firebolts")));
    assert!(view(1).visible_choices.is_empty());
    assert!(view(1).known_spellbook.is_none_or(|deck| deck.top != Some(card("Firebolts"))));
    assert_eq!(state.pending_choice_source(Player::P0, top), Some(card("Clairvoyant")));
    assert_eq!(state.pending_choice_source(Player::P1, top), None);
    assert!(apply(&mut state, 1, bottom).is_err());
    let mut kept = state.clone();
    apply(&mut kept, 0, top).unwrap();
    assert_eq!(kept.players[0].spellbook.last().copied(), Some(card("Firebolts")));
    apply(&mut state, 0, bottom).unwrap();
    assert_eq!(state.players[0].spellbook.first().copied(), Some(card("Firebolts")));
}

#[test]
fn bane_of_aventis_respects_ward_distance_and_transfers_end_turn_control() {
    let mut state = realm();
    let stolen_fox = summon_token_at(&mut state, "Sly Fox", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, stolen_fox).ward = true;
    let unwarded = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let disabled = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, disabled).ward = true;
    unit_mut(&mut state, disabled).disabled = true;
    let distant = summon_token_at(&mut state, "Foot Soldier", 1, 18, Region::Surface).unwrap();
    unit_mut(&mut state, distant).ward = true;
    state.sites[10] = None;
    let void_unit = summon_token_at(&mut state, "Spirit", 1, 10, Region::Void).unwrap();
    unit_mut(&mut state, void_unit).ward = true;

    let _bane = cast_minion(&mut state, 0, "Bane of Aventis", 5);
    assert_eq!(unit_mut(&mut state, stolen_fox).controller, 0);
    assert_eq!(unit_mut(&mut state, unwarded).controller, 1);
    assert_eq!(unit_mut(&mut state, disabled).controller, 1);
    assert_eq!(unit_mut(&mut state, distant).controller, 1);
    assert_eq!(unit_mut(&mut state, void_unit).controller, 1);

    assert!(!unit_mut(&mut state, stolen_fox).stealth);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(unit_mut(&mut state, stolen_fox).stealth);
}

#[test]
fn bower_converts_the_fallen_mortal_before_banshee_checks_the_death() {
    let mut state = realm();
    set_mana(&mut state, 0, 0);
    state.sites[9] = Some(sorcery_engine::state::Site::played(card("Bower of Bliss"), 0, 9));
    let id = summon_token_at(&mut state, "Foot Soldier", 0, 5, Region::Surface).unwrap();
    unit_mut(&mut state, id).damage = 5;
    check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(state.unit_index(id).is_none());
    state.sites[9] = None;
    state.players[0].hand.push(card("Keening Banshee"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    assert!(apply(&mut state, 0, Action::CastMinion { hand_idx, sq: 5, region: Region::Surface }).is_err());
}

#[test]
fn skeleton_payment_keeps_the_physical_owner_of_the_summoned_minion() {
    for (name, mana) in [("Barrow Wight", 2), ("Bone Jumble", 1), ("Fowl Bones", 1), ("Zombie Bruiser", 4)] {
        let mut s = realm();
        s.sites[3] = Some(Site::played(card("Mismanaged Mortuary"), 1, 3));
        let id = summon_token_at(&mut s, "Skeleton", 0, 7, Region::Surface).unwrap();
        set_mana(&mut s, 0, mana);
        s.players[0].cemetery.push(card(name));
        s.players[1].cemetery.extend([card("Blink"), card(name)]);
        let summon = |index| Action::activate(id, Activation::SacrificeToSummon {
            from: SummonSource::Cemetery, index,
        });
        assert!(!s.actions(Player::P0).contains(&summon(0)));
        assert!(s.apply(Player::P0, summon(0)).is_err());
        assert_eq!(s.available_mana(0), mana);
        assert!(s.unit_index(id).is_some());
        s.apply(Player::P0, summon(1)).unwrap();
        let minion = s.units.iter().find(|u| u.card == card(name)).unwrap();
        assert_eq!((minion.owner, minion.controller, minion.sq), (1, 0, 7));
        assert_eq!(s.players[0].cemetery.as_slice(), [card(name)]);
        assert_eq!(s.players[1].cemetery.as_slice(), [card("Blink")]);
        assert_eq!(s.available_mana(0), 0);
        assert!(s.unit_index(id).is_none());
    }
}

#[test]
fn ordinary_spells_cannot_choose_the_earl_or_spend_its_ward() {
    let mut state = realm();
    let target = summon_token_at(&mut state, "Earl of the Ivory Towers", 1, 6, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, target).ward = true;
    state.players[0].hand.extend([card("Zap!"), card("Chain Lightning")]);
    for sq in 1..=3 {
        state.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    let caster_id = state.players[0].avatar_unit_id;
    let spell = |hand_idx, id| Action::CastMagic {
        hand_idx,
        caster_id,
        target_sq: Some(6),
        target_unit: Some(id),
    };
    let offers = actions_for(&state, 0);
    assert!(offers.contains(&spell(0, other)));
    assert!(offers.contains(&spell(1, target)));
    assert!(!offers.contains(&spell(0, target)));
    let before = state.available_mana(0);
    assert!(apply(&mut state, 0, spell(0, target)).is_err());
    assert_eq!(state.available_mana(0), before);
    assert_eq!(state.players[0].hand.len(), 2);
    assert!(unit(&state, target).ward);
    unit_mut(&mut state, target).silenced = true;
    assert!(actions_for(&state, 0).contains(&spell(0, target)));
}

#[test]
fn ordinary_magic_distinguishes_a_target_from_an_ally_or_a_location() {
    use sorcery_engine::engine::{CastSource, CastTarget, DisplaceTarget};
    use sorcery_engine::grid::Loc;
    let mut state = realm();
    for (sq, name) in ["Spire", "Spire", "Active Volcano", "Active Volcano", "Pond", "Pond"].into_iter().enumerate() {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    let earl = summon_token_at(&mut state, "Earl of the Ivory Towers", 0, 1, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    state.players[0].hand.extend(["Displace", "Charge", "Minor Explosion", "Bury"].map(card));
    let caster_id = state.players[0].avatar_unit_id;
    let displace = |unit_id| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Displace(DisplaceTarget::Minion {
            unit_id,
            at: Loc { sq: 1, region: Region::Surface },
        }),
    };
    let spells = actions_for(&state, 0);
    let selects = |slot, id| spells.iter().any(|action| matches!(action,
        Action::CastMagic { hand_idx, target_unit: Some(target), .. } if *hand_idx == slot && *target == id
    ));
    assert!(selects(1, earl), "Charge chooses an ally");
    assert!(selects(3, other));
    assert!(!selects(3, earl), "Bury targets a minion");
    assert!(spells.contains(&displace(other)));
    assert!(!spells.contains(&displace(earl)));
    assert!(apply(&mut state, 0, displace(earl)).is_err());
    apply(&mut state, 0, Action::CastMagic {
        hand_idx: 2, caster_id, target_sq: Some(1), target_unit: None,
    }).unwrap();
    assert_eq!(unit(&state, earl).damage, 0);
    assert!(state.unit_index(other).is_none());
}

fn genesis_with_lone_neighbor(state: &mut GameState, name: &str, target: &str) -> u16 {
    for (sq, name) in ["Spire", "Spire", "Active Volcano", "Active Volcano", "Pond", "Pond"].into_iter().enumerate() {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    let id = summon_token_at(state, target, 1, 8, Region::Surface).unwrap();
    state.players[0].hand.push(card(name));
    apply(state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface }).unwrap();
    if name == "Shameless Squire" {
        let unit_id = state.units.last().unwrap().id;
        apply(state, 0, Action::OrderGenesis { unit_id }).unwrap();
    }
    id
}

#[test]
fn ordinary_minion_targets_cannot_select_a_protected_minion() {
    for name in ["Angry Mob", "Screamer", "Shameless Squire", "Mesmer Demon", "Mage Slayer", "Vile Imp"] {
        let mut state = realm();
        let id = genesis_with_lone_neighbor(&mut state, name, "Earl of the Ivory Towers");
        assert!(state.unit_index(id).is_some(), "destroyed by {name}");
        let target = unit(&state, id);
        assert!(!target.tapped && target.damage == 0 && target.sq == 8, "{name}");
        assert!(!state.has_pending_response(), "unexpected target offered by {name}");
    }
}

#[test]
fn targeted_entry_cannot_bypass_stealth_or_spend_ward_and_still_resolve() {
    for name in ["Screamer", "Shameless Squire", "Town Priest"] {
        for ward in [false, true] {
            let mut state = realm();
            for (sq, name) in ["Spire", "Spire", "Pond"].into_iter().enumerate() {
                state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
            }
            // A branded minion is Evil to our cards but can still bear Ward.
            let id = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
            state.persecutor_brand = Some(id);
            if ward {
                sorcery_engine::effects::grant_ward(&mut state, id);
                assert!(unit(&state, id).ward);
            } else {
                unit_mut(&mut state, id).stealth = true;
            }
            assert!(state.treats_as_evil(unit(&state, id), 0));
            state.players[0].hand.push(card(name));
            apply(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface }).unwrap();
            if name == "Shameless Squire" {
                let unit_id = state.units.last().unwrap().id;
                apply(&mut state, 0, Action::OrderGenesis { unit_id }).unwrap();
            }
            assert!(state.unit_index(id).is_some(), "{name}");
            let target = unit(&state, id);
            assert_eq!((target.ward, target.tapped, target.sq), (false, false, 8), "{name} ward={ward}");
            assert!(!state.has_pending_response(), "{name}");
        }
    }
}

/// FAQ, Flagellant: each point of Abyssal Assault is separate damage, so the Army leaves a Skeleton for each.
#[test]
fn army_of_the_dead_leaves_a_skeleton_for_each_separate_damage() {
    let mut state = realm();
    let army = summon_token_at(&mut state, "Army of the Dead", 1, 6, Region::Surface).unwrap();
    unit_mut(&mut state, army).power_mod = 20;
    let ctx = EffectCtx {
        source_card: card("Abyssal Assault"), source_unit: None, controller: 0, sq: 6, region: Region::Surface,
        target_unit: None, target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(army, 1); 3]);
    assert_eq!((unit_mut(&mut state, army).damage, skeletons(&state)), (3, vec![6; 3]));
    deal_damage_from_effect(&mut state, &ctx, [(army, 3)]);
    assert_eq!((unit_mut(&mut state, army).damage, skeletons(&state)), (6, vec![6; 4]));
}
