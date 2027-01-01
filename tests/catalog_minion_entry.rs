use sorcery_engine::session::Player;
use sorcery_engine::engine::SummonSource;
use sorcery_engine::engine::HandChoice;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{deal_damage_to_unit_id, kill_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, AttackTarget, CardinalDirection, DeckSpec, Picks, apply_action_with, check_state_based_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn unit(state: &GameState, id: u16) -> Unit {
    state.units[state.unit_index(id).unwrap()]
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let idx = state.unit_index(id).unwrap();
    &mut state.units[idx]
}

fn alive(state: &GameState, id: u16) -> bool {
    sorcery_engine::effects::unit_is_alive(state, id)
}

/// Answer pending prompts with their first offer until `player`'s main phase.
fn advance_to(state: &mut GameState, player: u8) {
    while state.active_player != player || state.phase != Phase::Main {
        let chooser = state.action_player();
        let next = actions(state, chooser)[0];
        act(state, chooser, next);
    }
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

/// Sites cycle Valley, Spire, Arid Desert, Stream, so each element has five sources.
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
        let name = ["Valley", "Spire", "Arid Desert", "Stream"][sq % 4];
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

fn registry() -> StaticScriptRegistry {
    StaticScriptRegistry::build()
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &registry(), &mut Vec::new())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    apply(state, player, action).unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &registry())
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn cast_minion(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    act(state, player, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state
        .units
        .iter()
        .find(|u| u.card == card(name) && u.sq == sq && u.controller == player)
        .map(|u| u.id)
        .unwrap()
}

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
}

fn choose(id: Option<u16>) -> Action {
    Action::ChooseEntity { entity_id: id }
}

fn keywords(state: &GameState, id: u16) -> Keywords {
    state.unit_keywords(&unit(state, id))
}

fn reach(state: &GameState, id: u16, steps: u8) -> [u32; 4] {
    state.reachable_by(&unit(state, id), state.terrain_masks(), steps)
}

fn defend_offered(state: &GameState, defender: u16) -> bool {
    actions(state, unit(state, defender).controller)
        .iter()
        .any(|a| matches!(a, Action::Defend { units } if units.contains(&defender)))
}

// --- Deck cards ---

#[test]
fn screamer_taps_an_adjacent_enemy_and_its_controller_steps_it_away() {
    let mut state = realm();
    let east = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let north = put(&mut state, "Foot Soldier", 1, 11, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    let screamer = cast_minion(&mut state, 0, "Screamer", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(east))) && offers.contains(&choose(Some(north))));
    assert!(!offers.contains(&choose(Some(far))) && !offers.contains(&choose(Some(ally))));
    assert!(!offers.contains(&choose(None)), "the target is mandatory");
    act(&mut state, 0, choose(Some(east)));
    assert!(unit(&state, east).tapped);
    // Screamer's controller picks among steps that end farther from Screamer.
    let steps: Vec<u8> = actions(&state, 0)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseUnitStep { unit_id, dest } if unit_id == east => Some(dest.sq),
            _ => None,
        })
        .collect();
    assert!(steps.contains(&8) && steps.contains(&2) && steps.contains(&12));
    assert!(!steps.contains(&6), "stepping back toward Screamer is not away");
    act(&mut state, 0, Action::ChooseUnitStep { unit_id: east, dest: Loc { sq: 8, region: Region::Surface } });
    assert_eq!(unit(&state, east).sq, 8);
    assert!(alive(&state, screamer));
    assert!(!state.has_pending_response());
}

#[test]
fn screamer_without_an_adjacent_enemy_resolves_without_a_choice() {
    let mut state = realm();
    let far = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    cast_minion(&mut state, 0, "Screamer", 6);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })));
    assert!(!unit(&state, far).tapped);
}

#[test]
fn sinterfee_silences_a_chosen_adjacent_site_and_removes_its_threshold_while_present() {
    let mut state = realm();
    let before = state.thresholds_of(0);
    let sinterfee = cast_minion(&mut state, 0, "Sinterfee", 6);
    let sites: Vec<u8> = actions(&state, 0)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseSquare { sq: Some(sq) } => Some(sq),
            _ => None,
        })
        .collect();
    let mut sorted = sites.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, vec![1, 5, 6, 7, 11], "adjacent sites, including its own");
    act(&mut state, 0, Action::ChooseSquare { sq: Some(5) });
    assert!(state.site_is_silenced(5));
    assert!(!state.site_is_silenced(6));
    // Site 5 is a Spire, one air.
    assert_eq!(state.thresholds_of(0).air + 1, before.air);
    kill_unit_id(&mut state, sinterfee);
    settle(&mut state);
    assert!(!alive(&state, sinterfee));
    assert!(!state.site_is_silenced(5));
    assert_eq!(state.thresholds_of(0).air, before.air);
}

#[test]
fn slimy_mutants_transforms_an_ally_with_submerge_from_hand_for_three() {
    let mut state = realm();
    let rats = put(&mut state, "Sewer Rats", 0, 6, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.players[0].hand.push(card("Slimy Mutants"));
    set_mana(&mut state, 0, 3);
    let offers = actions(&state, 0);
    let activation = Action::ActivateAbility {
        source_id: rats,
        ability: Activation::TransformFromHand { hand_idx: 0 },
    };
    assert!(offers.contains(&activation));
    assert!(!offers.iter().any(|a| matches!(a, Action::ActivateAbility {
        source_id,
        ability: Activation::TransformFromHand { .. },
    } if *source_id == soldier)));
    act(&mut state, 0, activation);
    assert_eq!(unit(&state, rats).card, card("Slimy Mutants"));
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.available_mana(0), 0);
    assert!(state.players[0].banished.contains(&card("Sewer Rats")));

    // Without three mana the ability is not offered.
    let mut state = realm();
    put(&mut state, "Sewer Rats", 0, 6, Region::Surface);
    state.players[0].hand.push(card("Slimy Mutants"));
    set_mana(&mut state, 0, 2);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::TransformFromHand { .. }, .. })));
}

#[test]
fn sunspear_tribe_throws_one_projectile_once_per_game() {
    let mut state = realm();
    let tribe = put(&mut state, "Sunspear Tribe", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let throw = Action::ActivateAbility { source_id: tribe, ability: Activation::Aim(CardinalDirection::East) };
    assert!(actions(&state, 0).contains(&throw));
    act(&mut state, 0, throw);
    assert!(!alive(&state, enemy), "the first unit east takes 1 damage");
    assert!(!unit(&state, tribe).tapped, "the ability does not tap");
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::Aim(_), .. })));
    assert!(!state.players[0].cemetery.contains(&card("Sunspear Tribe")));
}

#[test]
fn tusslin_trolls_strike_a_chosen_adjacent_minion_for_a_d6_at_end_of_turn() {
    let mut state = realm();
    let trolls = put(&mut state, "Tusslin' Trolls", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 11, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(enemy))) && offers.contains(&choose(Some(ally))));
    assert!(offers.contains(&choose(Some(trolls))), "the Trolls are adjacent to themselves");
    let mut itself = state.clone();
    unit_mut(&mut itself, trolls).damage = 3;
    act(&mut itself, 0, choose(Some(trolls)));
    assert!(!alive(&itself, trolls) && alive(&itself, enemy) && alive(&itself, ally));
    act(&mut state, 0, choose(Some(enemy)));
    assert!(!alive(&state, enemy), "any d6 roll kills a one-power target");
    assert!(alive(&state, ally));
    assert!(alive(&state, trolls));
    assert_eq!(state.active_player, 1);
}

#[test]
fn tusslin_trolls_d6_is_a_strike_that_items_change() {
    // Damage heals as the turn ends, so find the most defence the strike still kills.
    let dies = |item: Option<&str>, defence: i8| {
        let mut state = realm();
        let trolls = put(&mut state, "Tusslin' Trolls", 0, 6, Region::Surface);
        let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
        unit_mut(&mut state, enemy).power_mod = defence - 1;
        if let Some(name) = item {
            state.artifacts.push(sorcery_engine::state::Artifact {
                id: 900, card: card(name), owner: 0, controller: 0, sq: 6, region: Region::Surface,
                carried_by: (name == "Lance").then_some(trolls), facing: 0, tapped: false,
            });
        }
        // The Mask can make a minion attack first, so take only the end of turn.
        for id in state.units.iter().map(|u| u.id).collect::<Vec<_>>() {
            unit_mut(&mut state, id).tapped = true;
        }
        act(&mut state, 0, Action::EndTurn);
        act(&mut state, 0, choose(Some(enemy)));
        !alive(&state, enemy)
    };
    let struck = |item| (1..=13).take_while(|&defence| dies(item, defence)).count();
    let roll = struck(None);
    assert!((1..=6).contains(&roll));
    assert_eq!(struck(Some("Mask of Mayhem")), roll * 2);
    assert_eq!(struck(Some("Golden Harp")), roll.min(2));
    // A Lance adds 1 to the next strike against a unit.
    assert_eq!(struck(Some("Lance")), roll + 1);
}

#[test]
fn tusslin_trolls_strike_themselves_without_another_adjacent_minion() {
    let mut state = realm();
    let trolls = put(&mut state, "Tusslin' Trolls", 0, 6, Region::Surface);
    unit_mut(&mut state, trolls).damage = 3;
    act(&mut state, 0, Action::EndTurn);
    assert!(!alive(&state, trolls), "a d6 strike on itself finishes the wounded Trolls");
    assert_eq!(state.active_player, 1);
}

#[test]
fn young_master_damion_summons_two_ghouls_that_cannot_die_while_nearby() {
    let mut state = realm();
    state.players[0].collection = vec![card("Ghoul"), card("Ghoul"), card("Ghoul")];
    let damion = cast_minion(&mut state, 0, "Young Master Damion", 6);
    let ghouls: Vec<u16> = state.units.iter().filter(|u| u.card == card("Ghoul")).map(|u| u.id).collect();
    assert_eq!(ghouls.len(), 2);
    assert_eq!(state.players[0].collection.len(), 1);
    assert!(ghouls.iter().all(|&g| unit(&state, g).sq == 6 && unit(&state, g).controller == 0));
    kill_unit_id(&mut state, ghouls[0]);
    deal_damage_to_unit_id(&mut state, ghouls[1], 5);
    settle(&mut state);
    assert!(alive(&state, ghouls[0]) && alive(&state, ghouls[1]));
    // Leaving Damion's nearby area lets the lethal damage take effect.
    unit_mut(&mut state, ghouls[1]).sq = 18;
    settle(&mut state);
    assert!(!alive(&state, ghouls[1]));
    assert!(alive(&state, damion));
}

#[test]
fn zombie_bruiser_returns_from_the_cemetery_by_sacrificing_a_skeleton() {
    let mut state = realm();
    let skeleton = put(&mut state, "Skeleton", 0, 12, Region::Surface);
    state.players[0].cemetery.push(card("Zombie Bruiser"));
    set_mana(&mut state, 0, 4);
    let raise = Action::ActivateAbility {
        source_id: skeleton,
        ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 0 },
    };
    assert!(actions(&state, 0).contains(&raise));
    act(&mut state, 0, raise);
    assert!(!alive(&state, skeleton));
    assert!(state.units.iter().any(|u| u.card == card("Zombie Bruiser") && u.sq == 12));
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn zombie_bruiser_needs_four_mana() {
    let mut state = realm();
    put(&mut state, "Skeleton", 0, 12, Region::Surface);
    state.players[0].cemetery.push(card("Zombie Bruiser"));
    set_mana(&mut state, 0, 3);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ActivateAbility {
        ability: Activation::SacrificeToSummon { from: SummonSource::Cemetery, index: 0 },
        ..
    })));
}

// --- Other Genesis abilities ---

#[test]
fn town_priest_returns_a_target_adjacent_evil_minion_to_its_owners_hand() {
    let mut state = realm();
    let imp = put(&mut state, "Vile Imp", 1, 7, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 1, 11, Region::Surface);
    cast_minion(&mut state, 0, "Town Priest", 6);
    // The only legal target resolves without a prompt.
    assert!(!alive(&state, imp));
    assert!(state.players[1].hand.contains(&card("Vile Imp")));
    assert!(alive(&state, soldier));
}

#[test]
fn squire_declares_its_target_before_lance_resolves() {
    let mut state = realm();
    let first = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 11, Region::Surface);
    state.next_id = u16::MAX - 1; // Room for the entrant and exactly 1 Lance.
    let unit_id = cast_minion(&mut state, 0, "Shameless Squire", 6);
    act(&mut state, 0, Action::OrderEntryKeyword { unit_id });
    assert!(state.artifacts.is_empty());
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(first))) && offers.contains(&choose(Some(second))));
    act(&mut state, 0, choose(Some(second)));
    assert!(!unit(&state, first).tapped);
    assert!(unit(&state, second).tapped);
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].carried_by, Some(unit_id));
}

#[test]
fn shameless_squire_taps_a_nearby_enemy_and_makes_it_drop_its_cargo() {
    let mut state = realm();
    let knight = put(&mut state, "Sir Lancelot", 1, 12, Region::Surface);
    let lance = state.artifacts.iter().find(|a| a.carried_by == Some(knight)).unwrap().id;
    let squire = cast_minion(&mut state, 0, "Shameless Squire", 6);
    act(&mut state, 0, Action::OrderGenesis { unit_id: squire });
    assert!(state.artifacts.iter().any(|a| a.carried_by == Some(squire)), "Squire has Lance");
    assert!(unit(&state, knight).tapped);
    let dropped = state.artifacts.iter().find(|a| a.id == lance).unwrap();
    assert_eq!(dropped.carried_by, None);
    assert_eq!(dropped.sq, 12);
}

#[test]
fn slobbermaw_sacrifices_a_minion_or_deals_four_damage_to_its_controller() {
    let mut state = realm();
    let fodder = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let maw = cast_minion(&mut state, 0, "Slobbermaw", 6);
    let offers = actions(&state, 0);
    assert!(offers.contains(&choose(Some(fodder))) && offers.contains(&choose(Some(maw))));
    act(&mut state, 0, choose(Some(fodder)));
    assert!(!alive(&state, fodder));
    assert!(alive(&state, maw));

    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let life = unit(&state, avatar).life;
    cast_minion(&mut state, 0, "Slobbermaw", 6);
    act(&mut state, 0, choose(None));
    assert_eq!(unit(&state, avatar).life, life - 4);
}

#[test]
fn sisters_of_avalon_discard_a_chosen_spell_then_draw_a_spell() {
    let mut state = realm();
    state.players[0].hand = vec![card("Valley"), card("Foot Soldier"), card("Screamer")];
    let spellbook = state.players[0].spellbook.len();
    cast_minion(&mut state, 0, "Sisters of Avalon", 6);
    let discards: Vec<usize> = actions(&state, 0)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseHandCard { choice: HandChoice::Discard { hand_idx } } => Some(hand_idx),
            _ => None,
        })
        .collect();
    assert_eq!(discards, vec![1, 2], "sites are not spells");
    let sisters = state.units.iter().find(|u| u.card == card("Sisters of Avalon")).unwrap().id;
    assert!(keywords(&state, sisters).has(Keywords::SPELLCASTER));
    act(&mut state, 0, Action::discard(2));
    assert!(state.players[0].cemetery.contains(&card("Screamer")));
    assert_eq!(state.players[0].hand.len(), 3);
    assert_eq!(state.players[0].spellbook.len(), spellbook - 1);
}

#[test]
fn tax_collector_raises_the_opponents_spell_costs_on_their_next_turn_only() {
    let mut state = realm();
    cast_minion(&mut state, 0, "Tax Collector", 6);
    state.players[1].hand = vec![card("Sewer Rats")];
    act(&mut state, 0, Action::EndTurn);
    advance_to(&mut state, 1);
    set_mana(&mut state, 1, 1);
    let casts = |state: &GameState| actions(state, 1).iter().any(|a| matches!(a, Action::CastMinion { .. }));
    assert!(!casts(&state), "Sewer Rats cost two this turn");
    set_mana(&mut state, 1, 2);
    assert!(casts(&state));
    act(&mut state, 1, Action::EndTurn);
    advance_to(&mut state, 0);
    act(&mut state, 0, Action::EndTurn);
    advance_to(&mut state, 1);
    set_mana(&mut state, 1, 1);
    assert!(casts(&state), "the tax lasts one turn");
}

#[test]
fn winter_nymph_taps_minions_summoned_nearby() {
    let mut state = realm();
    let nymph = put(&mut state, "Winter Nymph", 1, 6, Region::Surface);
    assert!(unit(&state, nymph).stealth, "Winter Nymph enters Stealthed");
    let near = summon_token_at(&mut state, "Foot Soldier", 0, 12, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Foot Soldier", 0, 14, Region::Surface).unwrap();
    assert!(unit(&state, near).tapped);
    assert!(!unit(&state, far).tapped);
    let cast = cast_minion(&mut state, 0, "Wild Boars", 5);
    assert!(unit(&state, cast).tapped);
}

// --- Printed keywords ---

#[test]
fn sewer_rats_and_undesirables_burrow_and_rats_submerge() {
    let mut state = realm();
    let rats = put(&mut state, "Sewer Rats", 0, 6, Region::Surface);
    assert!(keywords(&state, rats).has(Keywords::BURROWING | Keywords::SUBMERGE));
    assert_ne!(reach(&state, rats, 1)[Region::Underground as usize] & bit(6), 0);
    unit_mut(&mut state, rats).sq = 7;
    assert_ne!(reach(&state, rats, 1)[Region::Underwater as usize] & bit(7), 0);
    let undesirables = put(&mut state, "Undesirables", 0, 10, Region::Surface);
    assert_ne!(reach(&state, undesirables, 1)[Region::Underground as usize] & bit(10), 0);
    let soldier = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    assert_eq!(reach(&state, soldier, 1)[Region::Underground as usize], 0);
}

#[test]
fn submerge_minions_can_go_underwater_at_water_sites() {
    let mut state = realm();
    for name in ["Sir Pelleas", "Tide Naiads", "Vatn Draconis", "Sea Serpent", "The Doom of Dilmun"] {
        let id = put(&mut state, name, 0, 11, Region::Surface);
        assert!(keywords(&state, id).has(Keywords::SUBMERGE), "{name}");
        assert_ne!(reach(&state, id, 1)[Region::Underwater as usize] & bit(11), 0, "{name}");
        kill_unit_id(&mut state, id);
        unit_mut(&mut state, id).sq = 11;
        settle(&mut state);
    }
}

#[test]
fn sea_serpent_is_waterbound() {
    let mut state = realm();
    let serpent = put(&mut state, "Sea Serpent", 0, 11, Region::Surface);
    settle(&mut state);
    assert!(!unit(&state, serpent).is_disabled(), "active at a water site");
    unit_mut(&mut state, serpent).sq = 10;
    settle(&mut state);
    assert!(unit(&state, serpent).is_disabled(), "disabled away from water");
}

#[test]
fn voidwalk_minions_enter_adjacent_voids() {
    let mut state = realm();
    state.sites[12] = None;
    for name in ["The Ninth Legion", "Varistus the Evictor", "The Doom of Dilmun"] {
        let mut state = state.clone();
        let id = put(&mut state, name, 0, 7, Region::Surface);
        assert!(keywords(&state, id).has(Keywords::VOIDWALK), "{name}");
        assert_ne!(reach(&state, id, 1)[Region::Void as usize] & bit(12), 0, "{name}");
    }
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    assert_eq!(reach(&state, soldier, 1)[Region::Void as usize] & bit(12), 0);
}

#[test]
fn the_doom_of_dilmun_burrows_too() {
    let mut state = realm();
    let doom = put(&mut state, "The Doom of Dilmun", 0, 6, Region::Surface);
    assert_ne!(reach(&state, doom, 1)[Region::Underground as usize] & bit(6), 0);
}

#[test]
fn airborne_minions_move_diagonally() {
    for name in ["Vesper Swarm", "Sugarplum Pixies", "Tawny", "Zephyranne Airship", "Thieving Magpie"] {
        let mut state = realm();
        let id = put(&mut state, name, 0, 6, Region::Surface);
        assert!(keywords(&state, id).has(Keywords::AIRBORNE), "{name}");
        assert_ne!(reach(&state, id, 1)[Region::Surface as usize] & bit(12), 0, "{name}");
    }
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    assert_eq!(reach(&state, soldier, 1)[Region::Surface as usize] & bit(12), 0);
}

#[test]
fn zephyranne_airship_moves_three_steps() {
    let mut state = realm();
    let ship = put(&mut state, "Zephyranne Airship", 0, 5, Region::Surface);
    assert_eq!(state.movement_range(&unit(&state, ship)), 3);
    let soldier = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    assert_eq!(state.movement_range(&unit(&state, soldier)), 1);
}

#[test]
fn thieving_magpie_picks_up_a_cheap_carried_artifact() {
    let mut state = realm();
    let knight = put(&mut state, "Sir Lancelot", 1, 6, Region::Surface);
    let lance = state.artifacts.iter().find(|a| a.carried_by == Some(knight)).unwrap().id;
    let magpie = put(&mut state, "Thieving Magpie", 0, 6, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let offers = actions(&state, 0);
    let takes = |who: u16| offers.iter().any(|a| match a {
        Action::PickUp { unit_id, artifact_id } => (*unit_id, *artifact_id) == (who, lance),
        Action::PickUpCargo { unit_id, cargo } => *unit_id == who && cargo.contains(&lance),
        _ => false,
    });
    assert!(takes(magpie));
    assert!(!takes(soldier));
}

#[test]
fn ranged_minions_shoot_the_first_unit_in_a_line() {
    let mut state = realm();
    let sissi = put(&mut state, "Sissi Marksmen", 0, 5, Region::Surface);
    let blocker = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    act(&mut state, 0, Action::ShootRanged { unit_id: sissi, direction: CardinalDirection::East });
    assert!(!alive(&state, blocker), "the first unit in the line is hit");
    assert!(alive(&state, target));
    assert!(unit(&state, sissi).tapped);

    // The White Death reaches three locations away and is Stealthed on entry.
    let mut state = realm();
    let death = cast_minion(&mut state, 0, "The White Death", 5);
    assert!(unit(&state, death).stealth);
    assert!(keywords(&state, death).has(Keywords::STEALTH));
    unit_mut(&mut state, death).entered_turn = 1;
    let target = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    act(&mut state, 0, Action::ShootRanged { unit_id: death, direction: CardinalDirection::East });
    assert!(!alive(&state, target));
}

#[test]
fn stygian_archers_raise_a_skeleton_where_their_shot_kills_an_enemy() {
    let mut state = realm();
    let archers = put(&mut state, "Stygian Archers", 0, 5, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    act(&mut state, 0, Action::ShootRanged { unit_id: archers, direction: CardinalDirection::East });
    assert!(!alive(&state, target));
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && u.sq == 6 && u.controller == 0));
}

#[test]
fn charge_minions_attack_on_the_turn_they_enter() {
    for name in ["Stagecoach", "Thundering Giant"] {
        let mut state = realm();
        let id = cast_minion(&mut state, 0, name, 6);
        let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
        assert!(keywords(&state, id).has(Keywords::CHARGE), "{name}");
        assert!(apply(&mut state, 0, Action::MoveAndAttack {
            attacker_id: id,
            dest: Loc { sq: 7, region: Region::Surface },
            target: AttackTarget::Unit(enemy),
        }).is_ok(), "{name}");
    }
    let mut state = realm();
    let soldier = cast_minion(&mut state, 0, "Wild Boars", 6);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    assert!(apply(&mut state, 0, Action::MoveAndAttack {
        attacker_id: soldier,
        dest: Loc { sq: 7, region: Region::Surface },
        target: AttackTarget::Unit(enemy),
    }).is_err());
}

#[test]
fn sir_lancelot_enters_with_a_lance() {
    let mut state = realm();
    let lancelot = put(&mut state, "Sir Lancelot", 0, 6, Region::Surface);
    assert!(keywords(&state, lancelot).has(Keywords::LANCE));
    assert!(state.artifacts.iter().any(|a| a.carried_by == Some(lancelot) && a.card == card("Lance")));
}

#[test]
fn sister_stefania_wards_off_the_first_damage() {
    let mut state = realm();
    let sister = put(&mut state, "Sister Stefánia", 0, 6, Region::Surface);
    assert!(unit(&state, sister).ward);
    deal_damage_to_unit_id(&mut state, sister, 5);
    settle(&mut state);
    assert!(alive(&state, sister));
    assert!(!unit(&state, sister).ward);
}

#[test]
fn the_older_of_2_silencers_silences_the_newer_one() {
    for older_name in ["Sister Stefánia", "Sisters of Silence"] {
        for newer_name in ["Sister Stefánia", "Sisters of Silence"] {
            let mut state = realm();
            let older = put(&mut state, older_name, 0, 6, Region::Surface);
            let ward = unit(&state, older).ward;
            assert_eq!(ward, older_name == "Sister Stefánia");
            let newer = cast_minion(&mut state, 0, newer_name, 7);
            settle(&mut state);
            assert!(!unit(&state, older).silenced, "{older_name} then {newer_name}");
            assert!(unit(&state, newer).silenced, "{older_name} then {newer_name}");
            // A minion summoned silenced doesn't get its Ward.
            assert!(unit(&state, older).ward == ward && !unit(&state, newer).ward);
            // Without the older one, the newer one silences again.
            let slot = state.unit_index(older).unwrap();
            state.remove_unit(slot);
            let soldier = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
            settle(&mut state);
            assert!(!unit(&state, newer).silenced && unit(&state, soldier).silenced);
        }
    }
}

#[test]
fn a_silencer_atop_silent_hills_silences_nothing() {
    for name in ["Sister Stefánia", "Sisters of Silence"] {
        let mut state = realm();
        let silencer = put(&mut state, name, 0, 6, Region::Surface);
        let bear = put(&mut state, "Wild Boars", 1, 12, Region::Surface);
        assert!(unit(&state, bear).silenced);
        // Silent Hills at 1 reaches 6 and not 12.
        state.sites[1] = None;
        state.players[0].hand = vec![card("Silent Hills")];
        act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
        settle(&mut state);
        assert!(unit(&state, silencer).silenced, "{name}");
        assert!(!unit(&state, bear).silenced, "{name}");
    }
}

#[test]
fn a_disabled_silencer_silences_nothing() {
    for name in ["Sister Stefánia", "Sisters of Silence"] {
        for cause in ["Babbling Brook", "Man-made Ice Age"] {
            for silencer_first in [true, false] {
                let label = format!("{name}, {cause}, silencer first: {silencer_first}");
                let mut state = realm();
                let bear = put(&mut state, "Wild Boars", 1, 12, Region::Surface);
                let early = silencer_first.then(|| put(&mut state, name, 0, 6, Region::Surface));
                assert_eq!(unit(&state, bear).silenced, silencer_first, "{label}");
                state.players[0].hand = vec![card(cause)];
                // Both reach 6 and not 12.
                if cause == "Babbling Brook" {
                    state.sites[1] = None;
                    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
                } else {
                    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 0 });
                }
                let silencer = early.unwrap_or_else(|| put(&mut state, name, 0, 6, Region::Surface));
                settle(&mut state);
                assert!(unit(&state, silencer).is_disabled(), "{label}");
                assert!(!unit(&state, bear).silenced, "{label}");
            }
        }
    }
}

#[test]
fn a_silencer_under_a_silence_aura_silences_nothing_whichever_came_first() {
    for name in ["Sister Stefánia", "Sisters of Silence"] {
        for silencer_first in [true, false] {
            let label = format!("{name}, silencer first: {silencer_first}");
            let mut state = realm();
            let bear = put(&mut state, "Wild Boars", 1, 12, Region::Surface);
            let early = silencer_first.then(|| put(&mut state, name, 0, 6, Region::Surface));
            assert_eq!(unit(&state, bear).silenced, silencer_first, "{label}");
            state.players[0].hand = vec![card("Silence")];
            // The Aura covers 6 and not 12, and neither minion can silence it.
            act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 0 });
            let silencer = early.unwrap_or_else(|| put(&mut state, name, 0, 6, Region::Surface));
            settle(&mut state);
            assert!(unit(&state, silencer).silenced, "{label}");
            assert!(!unit(&state, bear).silenced, "{label}");
        }
    }
}

#[test]
fn a_silencer_and_a_minion_that_disables_at_rest_apply_oldest_first() {
    for name in ["Sister Stefánia", "Sisters of Silence"] {
        for rival in ["Hillock Basilisk", "Stone-gaze Gorgons"] {
            for silencer_first in [true, false] {
                let label = format!("{name}, {rival}, silencer first: {silencer_first}");
                let mut state = realm();
                let bear = put(&mut state, "Wild Boars", 1, 12, Region::Surface);
                let early = silencer_first.then(|| put(&mut state, name, 0, 6, Region::Surface));
                let disabler = put(&mut state, rival, 1, 6, Region::Surface);
                let silencer = early.unwrap_or_else(|| put(&mut state, name, 0, 6, Region::Surface));
                // Any finished action puts both at rest.
                act(&mut state, 0, Action::AvatarDrawSite);
                assert_eq!(unit(&state, disabler).silenced, silencer_first, "{label}");
                assert_eq!(unit(&state, silencer).is_disabled(), !silencer_first, "{label}");
                assert_eq!(unit(&state, bear).silenced, silencer_first, "{label}");
            }
        }
    }
}

#[test]
fn tawny_is_a_spellcaster_that_cannot_defend() {
    let mut state = realm();
    let tawny = put(&mut state, "Tawny", 0, 7, Region::Surface);
    assert!(keywords(&state, tawny).has(Keywords::SPELLCASTER));
    state.players[0].hand = vec![card("Arc Lightning")];
    assert!(actions(&state, 0).iter().any(|a| matches!(a, Action::CastMagic { caster_id, .. } if *caster_id == tawny)));
    state.players[0].hand.clear();
    let partner = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.active_player = 1;
    act(&mut state, 1, Action::AttackUnit { attacker_id: attacker, target_id: target });
    assert!(defend_offered(&state, partner));
    assert!(!defend_offered(&state, tawny));
}

#[test]
fn skeletons_and_zombie_horde_cannot_move_to_defend() {
    for name in ["Skeleton", "Zombie Horde"] {
        let mut state = realm();
        let walker = put(&mut state, name, 0, 6, Region::Surface);
        let local = put(&mut state, name, 0, 7, Region::Surface);
        let soldier = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
        let target = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
        let attacker = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
        state.active_player = 1;
        act(&mut state, 1, Action::AttackUnit { attacker_id: attacker, target_id: target });
        assert!(defend_offered(&state, soldier), "{name}");
        assert!(defend_offered(&state, local), "{name} defends where it stands");
        assert!(!defend_offered(&state, walker), "{name}");
    }
}

#[test]
fn tvinnax_berserker_untaps_after_attacking_and_killing_an_enemy_minion() {
    let mut state = realm();
    let berserker = put(&mut state, "Tvinnax Berserker", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    act(&mut state, 0, Action::MoveAndAttack {
        attacker_id: berserker,
        dest: Loc { sq: 7, region: Region::Surface },
        target: AttackTarget::Unit(enemy),
    });
    for _ in 0..4 {
        let pending = actions(&state, 1);
        if let Some(a) = pending.into_iter().find(|a| matches!(a, Action::Defend { units: Picks::NONE } | Action::PassDefenseResponses)) {
            act(&mut state, 1, a);
        } else {
            break;
        }
    }
    assert!(!alive(&state, enemy));
    assert!(!unit(&state, berserker).tapped);
}

#[test]
fn site_silence_follows_an_exchanged_site_but_not_an_identical_replay() {
    let mut state = realm();
    state.sites[5].as_mut().unwrap().entered_at = 101;
    cast_minion(&mut state, 0, "Sinterfee", 6);
    act(&mut state, 0, Action::ChooseSquare { sq: Some(5) });
    let mut moved = state.sites[5].unwrap();
    moved.sq = 7;
    state.sites[7] = Some(moved);
    state.sites[5].as_mut().unwrap().entered_at = 102;
    assert!(state.site_is_silenced(7));
    assert!(!state.site_is_silenced(5));
}

#[test]
fn vindictive_nation_charges_for_a_site_sinterfee_silences() {
    for (target, charged) in [(5u8, 1), (6, 0)] {
        let mut state = realm();
        state.sites[5] = Some(Site::played(card("Vindictive Nation"), 1, 5));
        let life = state.avatar_of(0).unwrap().life;
        cast_minion(&mut state, 0, "Sinterfee", 6);
        act(&mut state, 0, Action::ChooseSquare { sq: Some(target) });
        assert_eq!(life - state.avatar_of(0).unwrap().life, charged);
    }
}

#[test]
fn silencing_a_site_consumes_only_hostile_ward() {
    for owner in [0, 1] {
        let mut state = realm();
        state.sites[5] = Some(Site::played(card("Spire"), owner, 5));
        state.sites[5].as_mut().unwrap().ward = true;
        let before = state.thresholds_of(owner).air;
        cast_minion(&mut state, 0, "Sinterfee", 6);
        act(&mut state, 0, Action::ChooseSquare { sq: Some(5) });
        assert_eq!(state.sites[5].unwrap().ward, owner == 0);
        assert_eq!(state.site_is_silenced(5), owner == 0);
        assert_eq!(state.thresholds_of(owner).air, before - u8::from(owner == 0));
    }
}

#[test]
fn end_turn_strike_excludes_invisible_minions_and_spends_hostile_ward_before_rolling() {
    let mut state = realm();
    put(&mut state, "Tusslin' Trolls", 0, 6, Region::Surface);
    let hidden = put(&mut state, "Moss Troll", 1, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 11, Region::Surface);
    unit_mut(&mut state, hidden).stealth = true;
    unit_mut(&mut state, enemy).ward = true;
    act(&mut state, 0, Action::EndTurn);
    let offers = actions(&state, 0);
    assert!(!offers.contains(&choose(Some(hidden))));
    assert!(offers.contains(&choose(Some(ally))));
    assert!(offers.contains(&choose(Some(enemy))));
    let seed = state.seed;
    act(&mut state, 0, choose(Some(enemy)));
    assert_eq!(state.active_player, 1);
    assert_eq!(state.seed, seed);
    assert!(alive(&state, enemy) && !unit(&state, enemy).ward);
}

#[test]
fn die_choices_show_every_face_only_to_the_random_controller() {
    use sorcery_engine::ecs::observation::{RandomSelection, observe_for_policy};
    let mut state = realm();
    put(&mut state, "Tusslin' Trolls", 0, 6, Region::Surface);
    put(&mut state, "Black Cat", 1, 18, Region::Surface);
    let target = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let registry = StaticScriptRegistry::build();
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, choose(Some(target)));
    assert_eq!(state.action_player(), 1);
    let waiting = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert!(waiting.visible_choices.is_empty() && waiting.random.is_none());
    let chooser = observe_for_policy(&state, 1u8.try_into().unwrap(), &registry);
    let decision = chooser.random.unwrap();
    assert_eq!(decision.controller, Player::P0);
    assert_eq!(decision.options.len(), 6);
    assert_eq!(chooser.visible_choices, actions(&state, 1));
    for (face, option) in (1..=6).zip(decision.options) {
        assert_eq!(option.selection, RandomSelection::DieFace { face, sides: 6 });
        assert_eq!(option.action, chooser.visible_choices[usize::from(face - 1)]);
    }
    act(&mut state, 1, chooser.visible_choices[5]);
    assert!(!alive(&state, target));
}
