use sorcery_engine::engine::Activation;
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{kill_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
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
    state.unit_index(id).is_some()
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

/// Player 0 controls every site but 19 and has at least three of each threshold.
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
            1..=3 => "Pond",
            4 | 5 => "Steppe",
            9 | 14 | 15 => "Updraft Ridge",
            10 => "Remote Desert",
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

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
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
    state
        .units
        .iter()
        .filter(|u| u.card == card(name))
        .map(|u| u.id)
        .max()
        .unwrap()
}

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

fn token(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn unit_choices(state: &GameState, player: u8) -> Vec<u16> {
    let mut ids: Vec<u16> = actions(state, player)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseEntity { entity_id: Some(id) } => Some(id),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

/// End player 0's turn, resolving end-of-turn trigger order in listed order.
fn end_turn(state: &mut GameState, player: u8) {
    apply(state, player, Action::EndTurn).unwrap();
    for _ in 0..8 {
        let Some(order) = actions(state, player)
            .into_iter()
            .find(|a| matches!(a, Action::OrderEndTrigger { .. }))
        else {
            break;
        };
        apply(state, player, order).unwrap();
    }
}

#[test]
fn helpful_hob_untaps_a_chosen_adjacent_ally() {
    let mut state = realm();
    let near_a = token(&mut state, "Foot Soldier", 0, 6);
    let near_b = token(&mut state, "Foot Soldier", 0, 12);
    let far = token(&mut state, "Foot Soldier", 0, 14);
    let enemy = token(&mut state, "Foot Soldier", 1, 8);
    for id in [near_a, near_b, far, enemy] {
        unit_mut(&mut state, id).tapped = true;
    }
    let hob = cast_minion(&mut state, 0, "Helpful Hob", 7);
    assert_eq!(unit_choices(&state, 0), vec![near_a, near_b], "only tapped adjacent allies");
    assert!(apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(far) }).is_err());
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(near_b) }).unwrap();
    assert!(!unit(&state, near_b).tapped);
    assert!(unit(&state, near_a).tapped);
    assert!(unit(&state, far).tapped && unit(&state, enemy).tapped);
    assert!(alive(&state, hob));
    assert!(!state.has_pending_response());
}

#[test]
fn lava_elemental_damages_a_chosen_adjacent_unit_but_not_a_hidden_enemy() {
    let mut state = realm();
    let enemy = token(&mut state, "Foot Soldier", 1, 8);
    let ally = token(&mut state, "Apprentice Wizard", 0, 7);
    let hidden = token(&mut state, "Foot Soldier", 1, 12);
    unit_mut(&mut state, hidden).stealth = true;
    let far = token(&mut state, "Foot Soldier", 1, 9);
    let lava = cast_minion(&mut state, 0, "Lava Elemental", 7);
    assert_eq!(unit_choices(&state, 0), vec![enemy, ally]);
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(enemy) }).unwrap();
    assert!(!alive(&state, enemy), "2 damage kills a 1-power minion");
    assert!(alive(&state, ally) && alive(&state, hidden) && alive(&state, far));
    assert!(state.unit_keywords(&unit(&state, lava)).has(Keywords::SPELLCASTER));
}

#[test]
fn targeting_breaks_ward_before_damage_prevention_is_needed() {
    let mut state = realm();
    let target = token(&mut state, "Tufted Turtles", 1, 8);
    unit_mut(&mut state, target).ward = true;
    cast_minion(&mut state, 0, "Lava Elemental", 7);
    assert!(!state.has_pending_response(), "a stopped target never reaches the prevention queue");
    assert!(!unit(&state, target).ward);
    assert_eq!(unit(&state, target).damage, 0);
    cast_minion(&mut state, 0, "Lava Elemental", 7);
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(target) }).unwrap();
    assert!(alive(&state, target));
    assert_eq!(unit(&state, target).damage, 0, "first damage this turn is still prevented");
}

#[test]
fn mesmer_demon_taps_and_pulls_an_adjacent_enemy_unless_warded() {
    let mut state = realm();
    let enemy = token(&mut state, "Foot Soldier", 1, 8);
    let demon = cast_minion(&mut state, 0, "Mesmer Demon", 7);
    // A single legal target resolves without a prompt.
    assert!(!state.has_pending_response());
    let pulled = unit(&state, enemy);
    assert!(pulled.tapped);
    assert_eq!(pulled.sq, unit(&state, demon).sq);

    let mut state = realm();
    let warded = token(&mut state, "Foot Soldier", 1, 12);
    unit_mut(&mut state, warded).ward = true;
    let avatar_neighbour = token(&mut state, "Foot Soldier", 0, 6);
    let _ = avatar_neighbour;
    cast_minion(&mut state, 0, "Mesmer Demon", 7);
    let target = unit(&state, warded);
    assert!(!target.ward, "the Ward breaks instead");
    assert!(!target.tapped);
    assert_eq!(target.sq, 12);
}

#[test]
fn runeling_draws_a_private_spell_only_it_can_cast() {
    let mut state = realm();
    state.players[0].spellbook.push(card("Lava Elemental"));
    let hand_before = state.players[0].hand.len();
    let runeling = cast_minion(&mut state, 0, "Runeling", 7);
    assert_eq!(state.private_spell_at(runeling, 0, 0), Some(card("Lava Elemental")));
    assert_eq!(state.players[0].hand.len(), hand_before, "the spell is not in the shared hand");
    assert_eq!(state.private_spell_at(runeling, 0, 1), None, "the opponent cannot see it");
}

#[test]
fn hibernal_legion_freezes_its_site_and_other_minions_until_it_leaves() {
    let mut state = realm();
    let legion = token(&mut state, "Hibernal Legion", 0, 7);
    let ally = token(&mut state, "Foot Soldier", 0, 7);
    let enemy = token(&mut state, "Foot Soldier", 1, 7);
    let elsewhere = token(&mut state, "Foot Soldier", 1, 8);
    let mana_before = state.source_mana(0);
    end_turn(&mut state, 0);
    assert!(unit(&state, ally).is_disabled());
    assert!(unit(&state, enemy).is_disabled());
    assert!(!unit(&state, elsewhere).is_disabled());
    assert!(!unit(&state, legion).is_disabled());
    assert_eq!(state.source_mana(0), mana_before - 1, "a frozen site provides no mana");

    // Moving away does not thaw a frozen minion; the Legion leaving the realm does.
    unit_mut(&mut state, enemy).sq = 12;
    settle(&mut state);
    assert!(unit(&state, enemy).is_disabled());
    kill_unit_id(&mut state, legion);
    settle(&mut state);
    assert!(!alive(&state, legion));
    assert!(!unit(&state, ally).is_disabled());
    assert!(!unit(&state, enemy).is_disabled());
    assert_eq!(state.source_mana(0), mana_before);
}

#[test]
fn lilith_summons_an_opposing_top_minion_or_bottoms_another_spell() {
    let mut state = realm();
    let lilith = token(&mut state, "Lilith", 0, 7);
    state.players[1].spellbook.push(card("Apprentice Wizard"));
    let spells = state.players[1].spellbook.len();
    use sorcery_engine::effects::HookKind;
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace).unwrap();
    for _ in 0..8 {
        let Some(order) = actions(&state, 0).into_iter()
            .find(|a| matches!(a, Action::OrderEndTrigger { .. })) else { break };
        apply_action_with::<true, _>(&mut state, 0, order, &registry, &mut trace).unwrap();
    }
    let hits: Vec<_> = trace.iter().filter(|hit| hit.card == card("Apprentice Wizard"))
        .map(|hit| hit.hook_kind).collect();
    assert!(matches!(hits.first(), Some(HookKind::SearchReveal { source }) if *source == card("Lilith")));
    assert!(hits.iter().any(|hit| matches!(hit,
        HookKind::SpellbookPlacement { source, source_controller: 0, dest }
            if *source == card("Lilith") && dest.sq == 7)));
    assert!(!hits.iter().any(|hit| matches!(hit, HookKind::CemeteryPlacement { .. })));
    let summoned = state
        .units
        .iter()
        .find(|u| u.card == card("Apprentice Wizard"))
        .copied()
        .expect("summoned from the opposing spellbook");
    assert_eq!((summoned.owner, summoned.controller), (1, 0));
    assert_eq!(summoned.sq, unit(&state, lilith).sq);
    assert_eq!(state.players[1].spellbook.len(), spells - 1);

    let mut state = realm();
    token(&mut state, "Lilith", 0, 7);
    state.players[1].spellbook.push(card("Lightning Bolt"));
    let spells = state.players[1].spellbook.len();
    end_turn(&mut state, 0);
    assert_eq!(state.players[1].spellbook.len(), spells);
    assert_eq!(state.players[1].spellbook[0], card("Lightning Bolt"), "the magic goes to the bottom");
}

#[test]
fn locusts_of_illyria_summons_one_tapped_token_copy_per_turn() {
    let mut state = realm();
    let first = token(&mut state, "Locusts of Illyria", 0, 7);
    let locusts = |state: &GameState| state.units.iter().filter(|u| u.card == card("Locusts of Illyria")).count();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    let dest = actions(&state, 0)
        .into_iter()
        .find_map(|a| match a {
            Action::ChooseDestination { dest } => Some(dest),
            _ => None,
        })
        .expect("choose a nearby location");
    assert!(actions(&state, 0).iter().all(|a| match a {
        Action::ChooseDestination { dest } => [1, 2, 3, 6, 7, 8, 11, 12, 13].contains(&dest.sq),
        _ => true,
    }));
    apply(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 12, region: Region::Surface } }).unwrap();
    let _ = dest;
    assert_eq!(locusts(&state), 2);
    let copy = state.units.iter().find(|u| u.card == card("Locusts of Illyria") && u.id != first).copied().unwrap();
    assert!(copy.tapped);
    assert_eq!(copy.sq, 12);

    // Next own turn: two Locusts, still only one new copy.
    apply(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    end_turn(&mut state, 1);
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    end_turn(&mut state, 0);
    while let Some(choice) = actions(&state, 0).into_iter().find(|a| matches!(a, Action::ChooseDestination { .. })) {
        apply(&mut state, 0, choice).unwrap();
    }
    assert_eq!(locusts(&state), 3);

    // The copy is a token: it is banished rather than put in the cemetery.
    let cemetery = state.players[0].cemetery.len();
    kill_unit_id(&mut state, copy.id);
    settle(&mut state);
    assert_eq!(state.players[0].cemetery.len(), cemetery);
}

#[test]
fn mage_slayer_kills_a_chosen_visible_spellcaster_nearby() {
    let mut state = realm();
    let diagonal = token(&mut state, "Apprentice Wizard", 1, 13);
    let warded = token(&mut state, "Apprentice Wizard", 1, 6);
    unit_mut(&mut state, warded).ward = true;
    let hidden = token(&mut state, "Apprentice Wizard", 1, 8);
    unit_mut(&mut state, hidden).stealth = true;
    let plain = token(&mut state, "Foot Soldier", 1, 12);
    let far = token(&mut state, "Apprentice Wizard", 1, 9);
    assert!(state.unit_keywords(&unit(&state, diagonal)).has(Keywords::SPELLCASTER));
    cast_minion(&mut state, 0, "Mage Slayer", 7);
    assert_eq!(unit_choices(&state, 0), vec![diagonal, warded]);
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(warded) }).unwrap();
    assert!(alive(&state, warded), "Ward breaks instead");
    assert!(!unit(&state, warded).ward);
    assert!(alive(&state, diagonal) && alive(&state, hidden) && alive(&state, plain) && alive(&state, far));

    let mut state = realm();
    let only = token(&mut state, "Apprentice Wizard", 1, 13);
    cast_minion(&mut state, 0, "Mage Slayer", 7);
    assert!(!alive(&state, only), "a lone target dies without a prompt");
}

#[test]
fn monster_hunter_kills_a_nearby_monster_even_in_stealth() {
    let mut state = realm();
    let hidden = token(&mut state, "Horrible Hybrids", 1, 13);
    unit_mut(&mut state, hidden).stealth = true;
    let ally = token(&mut state, "Horrible Hybrids", 0, 6);
    let mortal = token(&mut state, "Ogre Goons", 1, 8);
    let far = token(&mut state, "Horrible Hybrids", 1, 9);
    cast_minion(&mut state, 0, "Monster Hunter", 7);
    assert_eq!(unit_choices(&state, 0), vec![hidden, ally], "not targeted, so Stealth does not hide");
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(hidden) }).unwrap();
    assert!(!alive(&state, hidden));
    assert!(alive(&state, ally) && alive(&state, mortal) && alive(&state, far));
}

#[test]
fn kissers_of_wounds_ward_a_wounded_minion_or_heal_two() {
    let mut state = realm();
    let wounded = token(&mut state, "Ogre Goons", 1, 13);
    unit_mut(&mut state, wounded).damage = 1;
    let healthy = token(&mut state, "Ogre Goons", 0, 12);
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).life = 15;
    cast_minion(&mut state, 0, "Kissers of Wounds", 7);
    let mut offered = actions(&state, 0);
    offered.sort_by_key(|a| format!("{a:?}"));
    assert_eq!(
        offered,
        vec![
            Action::ChooseEntity { entity_id: None },
            Action::ChooseEntity { entity_id: Some(wounded) },
        ]
    );
    apply(&mut state, 0, Action::ChooseEntity { entity_id: None }).unwrap();
    assert_eq!(unit(&state, avatar).life, 17);
    assert!(!unit(&state, wounded).ward && !unit(&state, healthy).ward);

    let mut state = realm();
    let wounded = token(&mut state, "Ogre Goons", 1, 13);
    unit_mut(&mut state, wounded).damage = 1;
    cast_minion(&mut state, 0, "Kissers of Wounds", 7);
    apply(&mut state, 0, Action::ChooseEntity { entity_id: Some(wounded) }).unwrap();
    assert!(unit(&state, wounded).ward);

    // Nothing wounded nearby: the Avatar heals without a choice.
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).life = 15;
    cast_minion(&mut state, 0, "Kissers of Wounds", 7);
    assert!(!state.has_pending_response());
    assert_eq!(unit(&state, avatar).life, 17);
}

#[test]
fn heretics_of_seth_steal_a_nearby_unit_or_site_ward() {
    let mut state = realm();
    let warded = token(&mut state, "Ogre Goons", 1, 13);
    unit_mut(&mut state, warded).ward = true;
    let far = token(&mut state, "Ogre Goons", 1, 9);
    unit_mut(&mut state, far).ward = true;
    state.sites[6].as_mut().unwrap().ward = true;
    let heretics = cast_minion(&mut state, 0, "Heretics of Seth", 7);
    assert_eq!(unit_choices(&state, 0), vec![warded]);
    assert!(actions(&state, 0).contains(&Action::ChooseDestination {
        dest: Loc { sq: 6, region: Region::Surface }
    }));
    apply(&mut state, 0, Action::ChooseDestination { dest: Loc { sq: 6, region: Region::Surface } }).unwrap();
    assert!(!state.sites[6].unwrap().ward);
    assert!(unit(&state, heretics).ward);
    assert!(unit(&state, warded).ward && unit(&state, far).ward);

    let mut state = realm();
    let warded = token(&mut state, "Ogre Goons", 1, 13);
    unit_mut(&mut state, warded).ward = true;
    let heretics = cast_minion(&mut state, 0, "Heretics of Seth", 7);
    assert!(!unit(&state, warded).ward);
    assert!(unit(&state, heretics).ward);
}

fn swaps(state: &GameState, player: u8, mover: u16) -> Vec<(u8, u8)> {
    actions(state, player)
        .into_iter()
        .filter_map(|a| match a {
            Action::ActivateAbility { source_id, ability: Activation::SwapSites { first: a, second: b } }
                if source_id == mover => Some((a, b)),
            _ => None,
        })
        .collect()
}

#[test]
fn mover_of_mountains_swaps_two_nearby_empty_sites_once_per_turn() {
    let mut state = realm();
    let mover = token(&mut state, "Mover of Mountains", 0, 7);
    token(&mut state, "Foot Soldier", 1, 6);
    let offered = swaps(&state, 0, mover);
    assert!(offered.contains(&(1, 13)));
    assert!(offered.iter().all(|&(a, b)| ![6, 7].contains(&a) && ![6, 7].contains(&b)), "occupied sites are not empty");
    assert!(offered.iter().all(|&(a, b)| [1, 2, 3, 8, 11, 12, 13].contains(&a) && [1, 2, 3, 8, 11, 12, 13].contains(&b)));
    assert!(swaps(&state, 1, mover).is_empty());
    let owner = state.sites[1].unwrap().controller;
    apply(&mut state, 0, Action::ActivateAbility {
        source_id: mover,
        ability: Activation::SwapSites { first: 1, second: 13 },
    }).unwrap();
    assert_eq!(state.sites[1].unwrap().card, card("Valley"));
    assert_eq!(state.sites[13].unwrap().card, card("Pond"));
    assert_eq!(state.sites[13].unwrap().controller, owner);
    assert!(swaps(&state, 0, mover).is_empty(), "once on your turn");
    assert!(apply(&mut state, 0, Action::ActivateAbility {
        source_id: mover,
        ability: Activation::SwapSites { first: 2, second: 12 },
    }).is_err());
    assert!(state.unit_keywords(&unit(&state, mover)).has(Keywords::SPELLCASTER));
}

fn can_cast_with(state: &GameState, caster: u16) -> bool {
    let needle = format!("caster_id: {caster},");
    actions(state, 0).iter().any(|a| format!("{a:?}").contains(&needle))
}

#[test]
fn lava_elemental_casts_only_earth_and_fire_spells() {
    let mut state = realm();
    let lava = token(&mut state, "Lava Elemental", 0, 7);
    state.players[0].hand.push(card("Lightning Bolt"));
    assert!(!can_cast_with(&state, lava), "an Air spell");
    state.players[0].hand.clear();
    state.players[0].hand.push(card("Firebolts"));
    assert!(can_cast_with(&state, lava), "a Fire spell");
}

#[test]
fn printed_keywords_of_the_batch() {
    let mut state = realm();
    let mut at = 0u8;
    let mut check = |state: &mut GameState, name: &str, keywords: u32| {
        let id = token(state, name, 0, 5 + at % 14);
        at += 1;
        let unit = unit(state, id);
        assert!(keywords == 0 || state.unit_keywords(&unit).has(keywords), "{name}");
        unit
    };
    check(&mut state, "Ominous Owl", Keywords::AIRBORNE);
    check(&mut state, "Locusts of Illyria", Keywords::AIRBORNE);
    check(&mut state, "Nimbus Jinn", Keywords::AIRBORNE);
    check(&mut state, "Moss Troll", Keywords::STEALTH);
    check(&mut state, "Kingswood Poachers", Keywords::STEALTH);
    check(&mut state, "Questing Beast", Keywords::LETHAL | Keywords::STEALTH);
    check(&mut state, "Phase Assassin", Keywords::VOIDWALK);
    check(&mut state, "Putrid Presence", Keywords::SUBMERGE | Keywords::BURROWING);
    check(&mut state, "Sand Worm", Keywords::BURROWING | Keywords::LANDBOUND);
    check(&mut state, "Ruler of Thul", Keywords::CHARGE);
    check(&mut state, "Saracen Raiders", Keywords::CHARGE);
    check(&mut state, "Runeling", Keywords::SPELLCASTER);
    let oak = check(&mut state, "Order of the Sacred Oak", Keywords::WARD);
    assert!(oak.ward);
    let stag = check(&mut state, "Sacred Stag", Keywords::WARD);
    assert!(stag.ward);
    let plain = check(&mut state, "Foot Soldier", 0);
    let base = state.movement_range(&plain);
    let steed = check(&mut state, "Phantom Steed", Keywords::VOIDWALK);
    assert_eq!(state.movement_range(&steed), base + 2);
    let cheetah = check(&mut state, "Namira Cheetah", 0);
    assert_eq!(state.movement_range(&cheetah), base + 3);
}

#[test]
fn regurgitator_eats_a_dead_minion_then_spits_it_as_a_projectile() {
    use sorcery_engine::grid::CardinalDirection;
    let mut state = realm();
    let regurgitator = token(&mut state, "Regurgitator", 0, 7);
    state.players[1].cemetery.extend([card("Lightning Bolt"), card("Ogre Goons"), card("Foot Soldier")]);
    apply(&mut state, 0, Action::EndTurn).unwrap();
    let eat = |owner: u8, index: u16| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: usize::from(index) }) };
    let mut offered = actions(&state, 0);
    offered.sort_by_key(|a| format!("{a:?}"));
    assert_eq!(offered, vec![eat(1, 1), eat(1, 2)], "only dead minions, and eating is mandatory");
    apply(&mut state, 0, eat(1, 1)).unwrap();
    assert_eq!(state.players[1].cemetery.to_vec(), vec![card("Lightning Bolt"), card("Foot Soldier")]);
    assert!(state.players[1].banished.contains(&card("Ogre Goons")));

    apply(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    end_turn(&mut state, 1);
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    let victim = token(&mut state, "Ogre Goons", 1, 9);
    let behind = token(&mut state, "Ogre Goons", 1, 9);
    let _ = behind;
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(actions(&state, 0).contains(&Action::ChooseDirection { direction: CardinalDirection::East }));
    apply(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::East }).unwrap();
    if actions(&state, 0).contains(&Action::ChooseProjectileHit { unit_id: victim }) {
        apply(&mut state, 0, Action::ChooseProjectileHit { unit_id: victim }).unwrap();
    }
    assert!(!alive(&state, victim), "3 damage from the eaten Ogre Goons");
    assert_eq!(state.players[1].cemetery.len(), 3, "the belly is empty again; nothing more was eaten");
    assert!(alive(&state, regurgitator));
}

use sorcery_engine::engine::SearchPick;

const STOP: Action = Action::ChooseFoundCard { card: None };
fn book(name: &str) -> Action {
    Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(card(name))) }
}

fn collection(owner: u8, index: usize, name: &str) -> Action {
    Action::ChooseFoundCard { card: Some(SearchPick::Collection { owner, index, card: card(name) }) }
}

#[test]
fn kingswood_poachers_banish_up_to_three_beasts_from_a_chosen_spellbook() {
    let mut state = realm();
    state.players[1].spellbook = vec![
        card("Foot Soldier"),
        card("Namira Cheetah"),
        card("Ogre Goons"),
        card("Ominous Owl"),
        card("Sand Worm"),
        card("Raal Dromedary"),
    ]
    .into();
    cast_minion(&mut state, 0, "Kingswood Poachers", 7);
    let pick = |owner: u8| Action::ChoosePlayer { player: owner };
    assert!(actions(&state, 0).contains(&pick(0)) && actions(&state, 0).contains(&pick(1)));
    apply(&mut state, 0, pick(1)).unwrap();
    let mut beasts = ["Namira Cheetah", "Ominous Owl", "Sand Worm", "Raal Dromedary"];
    beasts.sort_by_key(|name| card(name).0);
    let expected: Vec<_> = beasts.map(book).into_iter().chain([STOP]).collect();
    assert_eq!(actions(&state, 0), expected);
    let before = format!("{state:?}");
    for bad in [book("Foot Soldier"), Action::ChooseLookedDeckCard { slot: 1 }, collection(1, 1, "Namira Cheetah")] {
        assert!(apply(&mut state, 0, bad).is_err());
        assert_eq!(format!("{state:?}"), before);
    }
    apply(&mut state, 0, book("Namira Cheetah")).unwrap();
    assert!(actions(&state, 0).contains(&STOP), "up to three");
    apply(&mut state, 0, book("Ominous Owl")).unwrap();
    apply(&mut state, 0, STOP).unwrap();
    assert!(!state.has_pending_response());
    let banished = &state.players[1].banished;
    assert!(banished.contains(&card("Namira Cheetah")) && banished.contains(&card("Ominous Owl")));
    assert_eq!(state.players[1].spellbook.len(), 4);

    // At most three, even with more Beasts available.
    let mut state = realm();
    state.players[0].spellbook = vec![card("Sand Worm"); 5].into();
    cast_minion(&mut state, 0, "Kingswood Poachers", 7);
    apply(&mut state, 0, pick(0)).unwrap();
    for _ in 0..3 {
        assert_eq!(actions(&state, 0), [book("Sand Worm"), STOP]);
        apply(&mut state, 0, book("Sand Worm")).unwrap();
    }
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].spellbook.len(), 2);
}

#[test]
fn legion_of_gall_banishes_three_cards_from_a_collection_or_all_if_fewer() {
    let mut state = realm();
    state.players[1].collection = vec![card("Foot Soldier"), card("Lightning Bolt"), card("Valley"), card("Ogre Goons")];
    state.players[0].collection = vec![card("Firebolts")];
    cast_minion(&mut state, 0, "Legion of Gall", 7);
    let pick = |owner: u8| Action::ChoosePlayer { player: owner };
    apply(&mut state, 0, pick(1)).unwrap();
    assert_eq!(actions(&state, 0), [
        collection(1, 0, "Foot Soldier"), collection(1, 1, "Lightning Bolt"),
        collection(1, 2, "Valley"), collection(1, 3, "Ogre Goons"),
    ]);
    let before = format!("{state:?}");
    for bad in [STOP, book("Ogre Goons"), collection(0, 0, "Foot Soldier"), collection(1, 0, "Lightning Bolt")] {
        assert!(apply(&mut state, 0, bad).is_err());
        assert_eq!(format!("{state:?}"), before);
    }
    for (index, name) in [(3, "Ogre Goons"), (0, "Foot Soldier"), (0, "Lightning Bolt")] {
        apply(&mut state, 0, collection(1, index, name)).unwrap();
    }
    assert!(!state.has_pending_response());
    assert_eq!(state.players[1].collection, vec![card("Valley")]);
    assert_eq!(state.players[1].banished.len(), 3);

    let mut state = realm();
    state.players[0].collection = vec![card("Firebolts")];
    cast_minion(&mut state, 0, "Legion of Gall", 7);
    apply(&mut state, 0, pick(0)).unwrap();
    apply(&mut state, 0, collection(0, 0, "Firebolts")).unwrap();
    assert!(state.players[0].collection.is_empty());
    assert!(!state.has_pending_response());
    assert!(state.unit_keywords(&state.units.iter().find(|u| u.card == card("Legion of Gall")).copied().unwrap()).has(Keywords::AIRBORNE));
}

#[test]
fn legion_pays_the_bureau_once_before_choosing_either_collection() {
    for (owner, count) in [(0, 3), (1, 2)] {
        let mut state = realm();
        state.sites[6] = Some(Site::played(card("Bureau of Occult Control"), 1, 6));
        set_mana(&mut state, 0, 8);
        let cards = vec![card("Firebolts"); count];
        state.players[usize::from(owner)].collection = cards.clone();
        cast_minion(&mut state, 0, "Legion of Gall", 7);
        assert_eq!(state.available_mana(0), 3);
        assert_eq!(
            actions(&state, 0),
            [
                Action::ChoosePayment { pay: true },
                Action::ChoosePayment { pay: false }
            ]
        );
        let pick = Action::ChoosePlayer { player: owner };
        assert!(apply(&mut state, 0, pick).is_err());
        apply(&mut state, 0, Action::ChoosePayment { pay: true }).unwrap();
        assert_eq!(state.available_mana(0), 1);
        apply(&mut state, 0, pick).unwrap();
        for _ in 0..count {
            apply(&mut state, 0, collection(owner, 0, "Firebolts")).unwrap();
        }
        assert_eq!(state.available_mana(0), 1);
        assert_eq!(state.players[usize::from(owner)].banished, cards);
        assert!(state.players[usize::from(owner)].collection.is_empty());
        assert!(!state.has_pending_response());
    }
}

#[test]
fn legion_can_look_but_cannot_banish_without_paying_the_bureau() {
    for mana in [6, 7] {
        let mut state = realm();
        state.sites[6] = Some(Site::played(card("Bureau of Occult Control"), 0, 6));
        set_mana(&mut state, 0, mana);
        state.players[0].collection = vec![card("Valley")];
        state.players[1].collection = vec![card("Firebolts")];
        let legion = cast_minion(&mut state, 0, "Legion of Gall", 7);
        if mana == 7 {
            apply(&mut state, 0, Action::ChoosePayment { pay: false }).unwrap();
        } else {
            assert!(apply(&mut state, 0, Action::ChoosePayment { pay: true }).is_err());
        }
        apply(&mut state, 0, Action::ChoosePlayer { player: 1 }).unwrap();
        assert!(apply(&mut state, 0, collection(1, 0, "Firebolts")).is_err());
        assert_eq!(actions(&state, 0), [STOP]);
        let look = |state: &GameState, viewer: u8| {
            sorcery_engine::ecs::observation::observe(
                state,
                viewer.try_into().unwrap(),
                &StaticScriptRegistry::build(),
            )
            .looked_collection
        };
        assert_eq!(look(&state, 0), Some(vec![card("Firebolts")]));
        assert_eq!(look(&state, 1), None);
        apply(&mut state, 0, STOP).unwrap();
        assert_eq!(look(&state, 0), None);
        assert!(alive(&state, legion));
        assert_eq!(state.available_mana(0), mana - 5);
        assert_eq!(state.players[0].collection, [card("Valley")]);
        assert_eq!(state.players[1].collection, [card("Firebolts")]);
        assert!(state.players.iter().all(|seat| seat.banished.is_empty()));
        assert!(!state.has_pending_response());
    }
}

#[test]
fn golden_dawn_declares_legions_access_before_king_krakalak_sacrifices_the_bureau() {
    for (entrant, pay) in [
        ("Legion of Gall", true),
        ("Legion of Gall", false),
        ("Evil Twin", true),
        ("Selfsame Simulacrum", false),
    ] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Bureau of Occult Control"), 0, 0));
        state.players[0].spellbook = vec![card(entrant), card("King Krakalak")].into();
        state.players[0].hand = vec![card("Golden Dawn")];
        state.players[1].collection = vec![card("Firebolts")];
        set_mana(&mut state, 0, 9);
        let original = token(&mut state, "Legion of Gall", 1, 9);
        let caster_id = state.players[0].avatar_unit_id;
        apply(
            &mut state,
            0,
            Action::CastMagic {
                hand_idx: 0,
                caster_id,
                target_sq: None,
                target_unit: None,
            },
        )
        .unwrap();
        for sq in [0, 4] {
            apply(&mut state, 0, Action::ChooseSquare { sq: Some(sq) }).unwrap();
        }
        if entrant != "Legion of Gall" {
            apply(
                &mut state,
                0,
                Action::ChooseEntity {
                    entity_id: Some(original),
                },
            )
            .unwrap();
        }
        let king = state
            .units
            .iter()
            .find(|unit| unit.card == card("King Krakalak"))
            .unwrap()
            .id;
        apply(&mut state, 0, Action::OrderPassiveEntry { unit_id: king }).unwrap();
        apply(&mut state, 0, Action::OrderGenesis { unit_id: king }).unwrap();
        assert_eq!(
            actions(&state, 0),
            [
                Action::ChoosePayment { pay: true },
                Action::ChoosePayment { pay: false }
            ]
        );
        assert!(!state.sites[0].unwrap().is_rubble);
        assert_eq!(state.available_mana(0), 2);
        apply(&mut state, 0, Action::ChoosePayment { pay }).unwrap();
        assert!(state.sites[0].unwrap().is_rubble);
        assert_eq!(state.available_mana(0), if pay { 0 } else { 1 });
        apply(&mut state, 0, Action::ChoosePlayer { player: 1 }).unwrap();
        if pay {
            apply(&mut state, 0, collection(1, 0, "Firebolts")).unwrap();
        } else {
            assert_eq!(actions(&state, 0), [STOP]);
            apply(&mut state, 0, STOP).unwrap();
        }
        assert_eq!(state.players[1].collection.is_empty(), pay);
        assert!(!state.has_pending_response());
    }
}

#[test]
fn deathspeaker_and_rasputin_pay_for_legions_genesis_separately_from_cemetery_access() {
    use sorcery_engine::engine::{CastSource, CastTarget};

    for inherited in [false, true] {
        let mut state = realm();
        state.sites[6] = Some(Site::played(card("Bureau of Occult Control"), 0, 6));
        let caster_id = state.players[0].avatar_unit_id;
        let dest = Loc {
            sq: 7,
            region: Region::Surface,
        };
        state.players[0].collection = vec![card("Firebolts")];
        let cast = if inherited {
            state.players[0].cemetery.push(card("Grigori Rasputin"));
            let ally = token(&mut state, "Legion of Gall", 0, 7);
            set_mana(&mut state, 0, 6);
            Action::CastByBanishment {
                cemetery_idx: 0,
                caster_id,
                origin: None,
                ally,
                dest,
            }
        } else {
            unit_mut(&mut state, caster_id).card = card("Deathspeaker");
            state.players[1].cemetery.push(card("Legion of Gall"));
            set_mana(&mut state, 0, 9);
            Action::CastSpell {
                source: CastSource::BanishForCopy { owner: 1, index: 0 },
                caster_id,
                target: CastTarget::minion(dest),
            }
        };
        apply(&mut state, 0, cast).unwrap();
        assert_eq!(state.available_mana(0), 2);
        apply(&mut state, 0, Action::ChoosePayment { pay: true }).unwrap();
        assert_eq!(state.available_mana(0), 0);
        apply(&mut state, 0, Action::ChoosePlayer { player: 0 }).unwrap();
        apply(&mut state, 0, collection(0, 0, "Firebolts")).unwrap();
        assert!(state.players[0].collection.is_empty());
        assert!(!state.units.iter().any(|u| u.card == card("Legion of Gall")));
        assert!(!state.has_pending_response());
    }
}

#[test]
fn geistwood_declares_both_legion_fees_before_either_deathrite_resolves() {
    let mut state = realm();
    state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
    state.sites[6] = Some(Site::played(card("Bureau of Occult Control"), 0, 6));
    let first = token(&mut state, "Legion of Gall", 0, 5);
    let second = token(&mut state, "Legion of Gall", 0, 5);
    state.players[0].collection = vec![card("Firebolts")];
    set_mana(&mut state, 0, 2);
    kill_unit_id(&mut state, first);
    kill_unit_id(&mut state, second);
    settle(&mut state);
    apply(
        &mut state,
        0,
        Action::OrderSiteDeathTrigger {
            sq: 5,
            victim_id: first,
        },
    )
    .unwrap();
    apply(&mut state, 0, Action::ChoosePayment { pay: false }).unwrap();
    apply(&mut state, 0, Action::ChoosePayment { pay: true }).unwrap();
    assert_eq!(state.available_mana(0), 0);
    apply(&mut state, 0, Action::ChoosePlayer { player: 0 }).unwrap();
    assert_eq!(state.players[0].collection, [card("Firebolts")]);
    apply(&mut state, 0, Action::ChoosePlayer { player: 0 }).unwrap();
    apply(&mut state, 0, collection(0, 0, "Firebolts")).unwrap();
    assert!(!state.has_pending_response());
    assert!(!alive(&state, first) && !alive(&state, second));
}

#[test]
fn a_silenced_bureau_does_not_charge_legion() {
    let mut state = realm();
    let mut site = Site::played(card("Bureau of Occult Control"), 0, 6);
    site.silenced = true;
    state.sites[6] = Some(site);
    set_mana(&mut state, 0, 7);
    state.players[0].collection = vec![card("Firebolts")];
    cast_minion(&mut state, 0, "Legion of Gall", 7);
    apply(&mut state, 0, Action::ChoosePlayer { player: 0 }).unwrap();
    apply(&mut state, 0, collection(0, 0, "Firebolts")).unwrap();
    assert_eq!(state.available_mana(0), 2);
}

#[test]
fn kingswood_poachers_search_a_spellbook_without_paying_the_bureau() {
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Bureau of Occult Control"), 0, 6));
    set_mana(&mut state, 0, 7);
    state.players[1].spellbook = vec![card("Sand Worm")].into();
    cast_minion(&mut state, 0, "Kingswood Poachers", 7);
    apply(&mut state, 0, Action::ChoosePlayer { player: 1 }).unwrap();
    apply(&mut state, 0, book("Sand Worm")).unwrap();
    assert_eq!(state.available_mana(0), 3);
    assert_eq!(state.players[1].banished, [card("Sand Worm")]);
}

#[test]
fn riddle_sphinx_bury_exchange_then_draw() {
    let mut state = realm();
    // Spellbook bottom is index 0, top is the last card.
    state.players[0].spellbook = vec![card("Ogre Goons"), card("Foot Soldier"), card("Lightning Bolt")].into();
    let sphinx = cast_minion(&mut state, 0, "Riddle Sphinx", 7);
    let options = vec![Action::ChooseBottom { bottom: false }, Action::ChooseBottom { bottom: true }];
    assert_eq!(actions(&state, 0), options);
    apply(&mut state, 0, Action::ChooseBottom { bottom: true }).unwrap();
    assert_eq!(state.players[0].spellbook.to_vec(), vec![card("Lightning Bolt"), card("Ogre Goons"), card("Foot Soldier")]);
    // The opponent decides the exchange.
    assert!(actions(&state, 0).is_empty());
    assert_eq!(actions(&state, 1), options);
    apply(&mut state, 1, Action::ChooseBottom { bottom: true }).unwrap();
    assert_eq!(state.players[0].spellbook.to_vec(), vec![card("Foot Soldier"), card("Ogre Goons"), card("Lightning Bolt")]);
    // Drawing a site is allowed.
    assert!(actions(&state, 0).contains(&Action::DrawChoice { deck: DeckChoice::Atlas }));
    let hand = state.players[0].hand.len();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert_eq!(*state.players[0].hand.last().unwrap(), card("Lightning Bolt"));
    assert!(!state.has_pending_response());
    assert!(alive(&state, sphinx));
    assert!(state.unit_keywords(&unit(&state, sphinx)).has(Keywords::AIRBORNE));
}

#[test]
fn mandatory_reveal_banishes_a_blocked_match_once_for_its_owner() {
    let mut s = realm();
    token(&mut s, "Lilith", 0, 19);
    let giant = card("Mountain Giant");
    let original = s.players[1].spellbook.clone();
    s.players[1].spellbook.push(giant);
    end_turn(&mut s, 0);
    assert_eq!(s.players[1].spellbook, original);
    assert_eq!(s.players[1].banished.iter().filter(|&&c| c == giant).count(), 1);
    assert!(!s.players[0].banished.contains(&giant));
    assert!(!s.units.iter().any(|u| u.card == giant));
}

#[test]
fn expired_ally_choice_consumes_the_prompt_without_untapping_a_distant_unit() {
    let mut state = realm();
    let ally = token(&mut state, "Foot Soldier", 0, 6);
    let other = token(&mut state, "Foot Soldier", 0, 12);
    unit_mut(&mut state, ally).tapped = true;
    unit_mut(&mut state, other).tapped = true;
    cast_minion(&mut state, 0, "Helpful Hob", 7);
    unit_mut(&mut state, ally).sq = 14;
    let reply = Action::ChooseEntity { entity_id: Some(ally) };
    apply(&mut state, 0, reply).unwrap();
    assert!(unit(&state, ally).tapped && unit(&state, other).tapped);
    assert!(!state.has_pending_response());
    assert!(apply(&mut state, 0, reply).is_err());
}
