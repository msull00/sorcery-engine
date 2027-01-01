use sorcery_engine::session::Player;
use sorcery_engine::engine::Activation;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Thresholds, card_by_name};
use sorcery_engine::effects::{HookKind, ScriptRegistry, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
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
    for (owner, sq) in [(0, 1), (1, 19)] {
        let avatar = state.players[owner].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn realm() -> GameState {
    realm_with_avatars("Elementalist", "Sorcerer")
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, owner, sq, region).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].entered_turn = 1;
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

fn cast_with_native_genesis(state: &mut GameState, player: u8, name: &str, sq: u8, region: Region) -> u16 {
    let reg = StaticScriptRegistry::build();
    state.players[usize::from(player)].hand.push(card(name));
    let hand_idx = (state.players[usize::from(player)].hand.len() - 1) as u8;
    let action = Action::CastMinion {
        hand_idx,
        sq,
        region,
    };
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, player, action, &reg, &mut trace).unwrap();
    let id = card(name);
    if name == "Archangel Samael" {
        let unit_id = state.units.last().unwrap().id;
        apply_action_with::<true, _>(state, player, Action::OrderGenesis { unit_id }, &reg, &mut trace).unwrap();
    }
    assert!(reg.genesis(id).is_none(), "duplicate script owner for {name}");
    assert!(sorcery_engine::generated_effects::CARD_IR[id.0 as usize].genesis.is_empty());
    let hits = trace.iter().filter(|hit| {
        hit.card == id && hit.controller == player && matches!(hit.hook_kind, HookKind::Genesis)
    });
    assert_eq!(hits.count(), 1);
    state.units.last().unwrap().id
}

#[test]
fn elementalist_grants_all_four_thresholds() {
    let mut state = realm_with_avatars("Elementalist", "Sorcerer");
    for site in &mut state.sites {
        *site = None;
    }
    assert_eq!(
        state.thresholds_of(0),
        Thresholds { air: 1, earth: 1, fire: 1, water: 1 }
    );
    assert_eq!(state.thresholds_of(1), Thresholds::default());
}

#[test]
fn ether_core_provides_three_mana_only_in_void() {
    let mut state = realm();
    for site in &mut state.sites {
        *site = None;
    }
    let bearer = state.players[0].avatar_unit_id;
    sorcery_engine::effects::move_unit_to(&mut state, bearer, 7, Region::Surface);
    state.gain_mana(0, 1);
    state.players[0].hand = vec![card("Ether Core")];
    let reg = StaticScriptRegistry::build();
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer },
        &reg,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(state.source_mana(0), 3);

    // Move bearer onto a site -> Ether Core no longer in void.
    state.sites[8] = Some(Site::played(card("Valley"), 1, 8));
    sorcery_engine::effects::move_unit_to(&mut state, bearer, 8, Region::Surface);
    assert_eq!(state.source_mana(0), 0);
}

#[test]
fn blightstone_disables_site_mana_and_affinity() {
    let mut state = realm();
    for s in state.sites.iter_mut().flatten() {
        s.controller = 1;
    }
    state.sites[7] = Some(Site::played(card("Red Desert"), 0, 7));
    state.sites[7].as_mut().unwrap().ward = true;
    assert_eq!(state.source_mana(0), 1);
    assert_eq!(state.thresholds_of(0).fire, 2); // 1 Elementalist + 1 Red Desert

    let bearer = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.gain_mana(0, 3);
    state.players[0].hand = vec![card("Blightstone")];
    let reg = StaticScriptRegistry::build();
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer },
        &reg,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(state.source_mana(0), 0);
    assert_eq!(state.thresholds_of(0).fire, 1); // Only Elementalist remains
    assert!(!state.sites[7].unwrap().ward, "Codex, Ward: a disabled site loses Ward");

    // The same physical artifact can stop disabling one site and affect another.
    state.sites[8] = Some(Site::played(card("Pond"), 0, 8));
    let water = 1u32 << 8;
    assert_ne!(state.terrain_masks().water & water, 0);
    let stone = state.artifacts.iter().position(|a| a.card == card("Blightstone")).unwrap();
    state.artifacts[stone].carried_by = None;
    state.artifacts[stone].sq = 8;
    assert_eq!(state.source_mana(0), 1);
    assert_eq!(state.thresholds_of(0).fire, 2);
    assert_eq!(state.terrain_masks().water & water, 0);

    state.artifacts[stone].region = Region::Underground;
    assert_eq!(state.source_mana(0), 2);
    assert_ne!(state.terrain_masks().water & water, 0);
    state.artifacts[stone].region = Region::Surface;
    let id = state.alloc_id();
    let entered_turn = state.turn;
    state.auras.push(sorcery_engine::state::Aura {
        id, card: card("Acid Rain"), sq_mask: water, controller: 1, owner: 1,
        entered_turn, entered_at: 0, border: None, mesmerism: None,
        animation: None, copied_from: None,
    });
    assert_eq!(state.source_mana(0), 2);
    assert_ne!(state.terrain_masks().water & water, 0);
    state.auras.clear();
    assert_eq!(state.source_mana(0), 1);
    assert_eq!(state.terrain_masks().water & water, 0);
}

#[test]
fn archangel_samael_genesis_drains_life_for_evil_minions() {
    let mut state = realm();
    state.gain_mana(0, 10);
    state.sites[7] = Some(Site::played(card("Red Desert"), 0, 7));
    state.sites[8] = Some(Site::played(card("Red Desert"), 0, 8));
    state.sites[9] = Some(Site::played(card("Red Desert"), 0, 9));
    // P0 has 1 Evil minion in play, 1 in cemetery.
    put(&mut state, "Pith Imp", 0, 7, Region::Surface);
    state.players[0].cemetery.push(card("Pith Imp"));
    // P1 has 1 Evil minion in play.
    put(&mut state, "Pith Imp", 1, 12, Region::Surface);

    let p0_before = state.units[state.unit_index(state.players[0].avatar_unit_id).unwrap()].life;
    let p1_before = state.units[state.unit_index(state.players[1].avatar_unit_id).unwrap()].life;

    cast_with_native_genesis(&mut state, 0, "Archangel Samael", 1, Region::Surface);

    let p0_after = state.units[state.unit_index(state.players[0].avatar_unit_id).unwrap()].life;
    let p1_after = state.units[state.unit_index(state.players[1].avatar_unit_id).unwrap()].life;
    assert_eq!(p0_before - p0_after, 2);
    assert_eq!(p1_before - p1_after, 1);
}

#[test]
fn cemetery_rats_and_deep_sea_mermaids_genesis() {
    let mut state = realm();
    state.gain_mana(0, 10);
    state.sites[2] = Some(Site::played(card("Stream"), 0, 2));
    state.players[0].spellbook = vec![
        card("Fireball"),   // bottom
        card("Zap!"),
        card("Lightning Bolt"), // top
    ].into();
    cast_with_native_genesis(&mut state, 0, "Cemetery Rats", 1, Region::Surface);
    assert_eq!(state.players[0].cemetery.len(), 2);
    assert_eq!(state.players[0].spellbook.as_slice(), &[card("Fireball")]);

    state.players[0].spellbook = vec![card("Fireball"), card("Zap!")].into();
    cast_with_native_genesis(&mut state, 0, "Deep-Sea Mermaids", 2, Region::Surface);
    assert!(state.players[0].hand.contains(&card("Fireball")));
    assert_eq!(state.players[0].spellbook.as_slice(), &[card("Zap!")]);
}

#[test]
fn wraetannis_titan_strikes_each_enemy_here_on_genesis() {
    let mut state = realm();
    state.gain_mana(0, 10);
    let e1 = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let e2 = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 1, Region::Surface);

    let oversized = put(&mut state, "Mountain Giant", 1, 0, Region::Surface);
    cast_with_native_genesis(&mut state, 0, "Wraetannis Titan", 1, Region::Surface);
    assert_eq!(unit(&state, oversized).damage, 6, "part of it is there");
    assert!(state.unit_index(e1).is_none());
    assert!(state.unit_index(e2).is_none());
    assert!(state.unit_index(ally).is_some());
}

#[test]
fn noisome_twosome_deathrite_summons_skeleton() {
    let mut state = realm();
    let id = put(&mut state, "Noisome Twosome", 0, 7, Region::Surface);
    let def = state.unit_defence(unit(&state, id));
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, id, def - 1);
    let reg = StaticScriptRegistry::build();
    state.players[0].hand = vec![card("Zap!")];
    let caster_id = state.players[0].avatar_unit_id;
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: Some(id),
        },
        &reg,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(state.unit_index(id).is_none());
    assert!(
        state
            .units
            .iter()
            .any(|u| u.card == card("Skeleton") && u.sq == 7 && u.controller == 0)
    );
}

#[test]
fn conqueror_worm_cannot_claim_a_site_occupied_by_any_part_of_an_enemy() {
    for (anchor, expected) in [(6, 1), (7, 0)] {
        let mut state = realm();
        state.sites[11] = Some(Site::played(card("Valley"), 1, 11));
        put(&mut state, "Conqueror Worm", 0, 11, Region::Surface);
        put(&mut state, "Mountain Giant", 1, anchor, Region::Surface);
        act(&mut state, 0, Action::EndTurn);
        let site = state.sites[11].unwrap();
        assert_eq!((site.owner, site.controller), (1, expected));
    }
}

fn burrow(sq: u8) -> Action {
    Action::ChooseStep { dest: Some(Loc { sq, region: Region::Underground }) }
}

#[test]
fn gneissgnath_gnomes_choose_whether_to_burrow_at_the_end_of_their_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let id = put(&mut state, "Gneissgnath Gnomes", 0, 8, Region::Surface);
    let pass = Action::ChooseStep { dest: None };
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, id).region, Region::Surface);
    assert_eq!(expand_actions_with(&state, 0, &registry), [burrow(8), pass]);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    for action in [pass, burrow(8)] {
        assert_eq!(state.pending_choice_source(Player::P0, action), Some(card("Gneissgnath Gnomes")));
        assert_eq!(state.pending_choice_source(Player::P1, action), None);
    }
    for (seat, invalid) in [(1, pass), (0, burrow(9))] {
        assert!(apply_action_with::<false, _>(&mut state, seat, invalid, &registry, &mut vec![]).is_err());
        assert_eq!(expand_actions_with(&state, 0, &registry), [burrow(8), pass]);
    }
    for (reply, expected) in [(pass, Region::Surface), (burrow(8), Region::Underground)] {
        let mut branch = state.clone();
        act(&mut branch, 0, reply);
        assert_eq!(unit(&branch, id).region, expected);
        assert_eq!(branch.active_player, 1);
        assert!(expand_actions_with(&branch, 0, &registry).is_empty());
    }

    let mut water = realm();
    water.sites[8] = Some(Site::played(card("Pond"), 0, 8));
    let id = put(&mut water, "Gneissgnath Gnomes", 0, 8, Region::Surface);
    act(&mut water, 0, Action::EndTurn);
    assert_eq!(water.active_player, 1);
    assert_eq!(unit(&water, id).region, Region::Surface);
}

#[test]
fn conqueror_worm_and_gneissgnath_gnomes_end_of_turn() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
    let worm = put(&mut state, "Conqueror Worm", 0, 7, Region::Surface);
    let gnomes = put(&mut state, "Gneissgnath Gnomes", 0, 8, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, Action::OrderEndTrigger { source_id: worm });
    assert_eq!(state.sites[7].unwrap().controller, 0);
    assert_eq!(unit(&state, gnomes).region, Region::Surface);
    act(&mut state, 0, burrow(8));
    assert_eq!(state.sites[7].unwrap().controller, 0);
    assert_eq!(unit(&state, gnomes).region, Region::Underground);
}

#[test]
fn ancient_dragon_vikings_midland_army_and_bonekite_tap_abilities() {
    let mut state = realm();
    let dragon = put(&mut state, "Ancient Dragon", 0, 7, Region::Surface);
    let target = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: dragon,
            ability: Activation::Printed { slot: 0, target_sq: Some(8), target_unit: None },
        },
    );
    assert!(unit(&state, dragon).tapped);
    assert!(state.unit_index(target).is_none());

    let vikings = put(&mut state, "Vikings", 0, 7, Region::Surface);
    let v_target = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: vikings,
            ability: Activation::Printed { slot: 0, target_sq: Some(2), target_unit: None },
        },
    );
    assert!(state.unit_index(v_target).is_none());

    let kite = put(&mut state, "Draconian Bonekite", 0, 7, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: kite,
            ability: Activation::Printed { slot: 0, target_sq: Some(12), target_unit: None },
        },
    );
    assert!(state.unit_index(victim).is_none());
    assert!(
        state
            .units
            .iter()
            .any(|u| u.card == card("Skeleton") && u.sq == 12 && u.controller == 0)
    );

    let army = put(&mut state, "Midland Army", 0, 0, Region::Surface);
    let far_enemy = put(&mut state, "Bosk Troll", 1, 3, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: army,
            ability: Activation::Printed { slot: 0, target_sq: Some(3), target_unit: None },
        },
    );
    assert!(state.unit_index(far_enemy).is_none());
}

#[test]
fn midland_army_deathrite_summons_adjacent_foot_soldiers() {
    let mut state = realm();
    let army = put(&mut state, "Midland Army", 0, 6, Region::Surface);
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, army, 7);
    let reg = StaticScriptRegistry::build();
    state.players[0].hand = vec![card("Zap!")];
    let caster_id = state.players[0].avatar_unit_id;
    apply_action_with::<false, _>(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: Some(army),
        },
        &reg,
        &mut Vec::new(),
    )
    .unwrap();
    for adj_sq in [1u8, 5, 6, 7, 11] {
        assert!(
            state
                .units
                .iter()
                .any(|u| u.card == card("Foot Soldier") && u.sq == adj_sq && u.controller == 0),
            "missing Foot Soldier at {adj_sq}"
        );
    }
}

#[test]
fn field_laborers_and_diluvian_kraken_tap_abilities() {
    let mut state = realm();
    let laborers = put(&mut state, "Field Laborers", 0, 7, Region::Surface);
    let before = state.available_mana(0);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: laborers,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert_eq!(state.available_mana(0), before + 2);

    let kraken = put(&mut state, "Diluvian Kraken", 0, 7, Region::Underwater);
    let enemy = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: kraken,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert_eq!(unit(&state, kraken).region, Region::Surface);
    assert!(unit(&state, kraken).tapped);
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn demetrius_overseer_golgor_and_swealand_longship_once_per_turn() {
    let mut state = realm();
    let demetrius = put(&mut state, "Doctor Demetrius", 0, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: demetrius,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(ally) },
        },
    );
    assert!(unit(&state, ally).ward);

    let overseer = put(&mut state, "Cranky Overseer", 0, 7, Region::Surface);
    let tapped_ord = put(&mut state, "Bosk Troll", 0, 6, Region::Surface);
    let slot = state.unit_index(tapped_ord).unwrap();
    state.units[slot].tapped = true;
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: overseer,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(tapped_ord) },
        },
    );
    assert!(!unit(&state, tapped_ord).tapped);
    assert_eq!(unit(&state, tapped_ord).damage, 1);

    let golgor = put(&mut state, "Golgor", 0, 7, Region::Surface);
    let weak = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Ruby Core", 1, 12, Region::Surface, Some(weak));
    let core = state.artifacts.last().unwrap().id;
    let strong = put(&mut state, "Bosk Troll", 1, 12, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: golgor,
            ability: Activation::Printed { slot: 0, target_sq: Some(12), target_unit: None },
        },
    );
    assert!(state.unit_index(weak).is_none());
    let dropped = state.artifacts.iter().find(|item| item.id == core).unwrap();
    assert_eq!((dropped.sq, dropped.carried_by), (12, None));
    assert!(state.unit_index(strong).is_some());

    state.sites[8] = Some(Site::played(card("Stream"), 0, 8));
    let longship = put(&mut state, "Swealand Longship", 0, 7, Region::Surface);
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: longship,
            ability: Activation::Printed { slot: 0, target_sq: Some(8), target_unit: None },
        },
    );
    assert_eq!(unit(&state, longship).sq, 8);
}

#[test]
fn end_turn_native_handlers_use_each_occurrence_and_skip_silenced_units() {
    let reg = StaticScriptRegistry::build();
    for name in ["Conqueror Worm", "Gneissgnath Gnomes"] {
        assert!(reg.end_of_turn(card(name)).is_none());
        let mut state = realm();
        let a = put(&mut state, name, 0, 7, Region::Surface);
        let b = put(&mut state, name, 0, 8, Region::Surface);
        let silent = put(&mut state, name, 0, 9, Region::Surface);
        let index = state.unit_index(silent).unwrap();
        state.units[index].silenced = true;
        for sq in [7, 8, 9] {
            state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
        }
        act(&mut state, 0, Action::EndTurn);
        for first in [a,b] {
            let mut branch = state.clone();
            let mut trace = vec![];
            let choices = expand_actions_with(&branch, 0, &reg);
            assert!(choices.contains(&Action::OrderEndTrigger { source_id: first }));
            assert!(!choices.contains(&Action::OrderEndTrigger { source_id: silent }));
            apply_action_with::<true, _>(&mut branch, 0, Action::OrderEndTrigger { source_id: first }, &reg, &mut trace).unwrap();
            if name == "Gneissgnath Gnomes" {
                for mover in [first, if first == a { b } else { a }] {
                    let step = burrow(unit(&branch, mover).sq);
                    assert_eq!(expand_actions_with(&branch, 0, &reg), [step, Action::ChooseStep { dest: None }]);
                    apply_action_with::<true, _>(&mut branch, 0, step, &reg, &mut trace).unwrap();
                }
            }
            assert_eq!(trace.iter().filter(|h| h.card==card(name) && matches!(h.hook_kind,HookKind::EndOfTurn)).count(),2);
            if name == "Conqueror Worm" {
                assert_eq!([7,8,9].map(|sq|branch.sites[sq].unwrap().controller), [0,0,1]);
            } else {
                assert_eq!([a,b,silent].map(|id|unit(&branch,id).region),[Region::Underground,Region::Underground,Region::Surface]);
            }
        }
    }
}

#[test]
fn genesis_counts_evil_minions_in_the_controlled_cemetery() {
    let mut state = realm();
    state.gain_mana(0, 10);
    for sq in 7..=9 {
        state.sites[sq] = Some(Site::played(card("Red Desert"), 0, sq as u8));
    }
    state.sites[6] = Some(Site::played(card("Mismanaged Mortuary"), 1, 6));
    state.players[0].cemetery.extend(["Pith Imp", "Pith Imp"].map(card));
    state.players[1].cemetery.push(card("Foot Soldier"));
    put(&mut state, "Pith Imp", 0, 7, Region::Surface);
    let lives = |s: &GameState| [0, 1].map(|p| s.avatar_of(p).unwrap().life);
    let [us, them] = lives(&state);
    cast_with_native_genesis(&mut state, 0, "Archangel Samael", 1, Region::Surface);
    assert_eq!(lives(&state), [us - 1, them - 2]);
}

fn printed_action(source: u16, target_sq: Option<u8>, target_unit: Option<u16>) -> Action {
    Action::activate(source, Activation::Printed { slot: 0, target_sq, target_unit })
}

#[test]
fn overseer_requires_a_visible_ordinary_target() {
    let mut state = realm();
    let source = put(&mut state, "Cranky Overseer", 0, 6, Region::Surface);
    let enemy = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let exceptional = put(&mut state, "Tringh Constrictor", 0, 7, Region::Surface);
    let index = state.unit_index(enemy).unwrap();
    state.units[index].stealth = true;
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(!legal.contains(&printed_action(source, None, Some(enemy))));
    assert!(!legal.contains(&printed_action(source, None, Some(exceptional))));
}

#[test]
fn overseer_requires_damage_before_attempting_to_untap() {
    for owner in [0, 1] {
        let mut state = realm();
        let source = put(&mut state, "Cranky Overseer", 0, 6, Region::Surface);
        let victim = put(&mut state, "Bosk Troll", owner, 7, Region::Surface);
        let index = state.unit_index(victim).unwrap();
        state.units[index].tapped = true;
        state.units[index].ward = true;
        act(&mut state, 0, printed_action(source, None, Some(victim)));
        let target = unit(&state, victim);
        assert!(!target.ward);
        assert_eq!(target.damage, 0);
        assert!(target.tapped);
    }
}

#[test]
fn doctor_cannot_grant_ward_to_evil_minions() {
    let mut state = realm();
    let source = put(&mut state, "Doctor Demetrius", 0, 6, Region::Surface);
    let evil = put(&mut state, "Pith Imp", 0, 7, Region::Surface);
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(!legal.contains(&printed_action(source, None, Some(evil))));
}

#[test]
fn kraken_cannot_surface_through_ice() {
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    state.sites[7] = Some(Site::played(card("Iceberg"), 0, 7));
    let source = put(&mut state, "Diluvian Kraken", 0, 6, Region::Underwater);
    let legal = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(!legal.contains(&printed_action(source, None, None)));
}

#[test]
fn location_damage_counts_a_non_anchor_part_once() {
    let mut state = realm();
    let source = put(&mut state, "Vikings", 0, 8, Region::Surface);
    let giant = put(&mut state, "Mountain Giant", 1, 6, Region::Surface);
    act(&mut state, 0, printed_action(source, Some(7), None));
    assert_eq!(unit(&state, giant).damage, 2);
}

#[test]
fn activated_damage_resumes_after_a_guard_intercepts_the_hit() {
    use sorcery_engine::engine::DamageRedirect;

    for name in ["Diluvian Kraken", "Draconian Bonekite"] {
        let mut state = realm();
        state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
        let avatar = state.players[1].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = 7;
        let life = state.units[index].life;
        let guard = put(&mut state, "Royal Bodyguard", 1, 13, Region::Surface);
        let index = state.unit_index(guard).unwrap();
        state.units[index].damage = state.unit_defence(&state.units[index]) - 1;
        let rises = name == "Diluvian Kraken";
        let region = if rises { Region::Underwater } else { Region::Surface };
        let source = put(&mut state, name, 0, 6, region);
        act(&mut state, 0, printed_action(source, (!rises).then_some(7), None));
        assert_eq!(state.action_player(), 1);
        assert!(unit(&state, source).tapped);
        assert_eq!(unit(&state, avatar).life, life);
        assert!(state.unit_index(guard).is_some());
        act(&mut state, 1, Action::ChooseDamageRedirect {
            from: avatar, choice: Some(DamageRedirect::Printed { unit_id: guard }),
        });
        assert!(state.unit_index(guard).is_none());
        assert_eq!(unit(&state, avatar).life, life);
        assert_eq!(state.action_player(), 0);
        let skeletons = state.units.iter()
            .filter(|u| u.card == card("Skeleton") && u.controller == 0 && u.sq == 7)
            .count();
        assert_eq!(skeletons, usize::from(!rises));
    }
}

#[test]
fn adjacent_location_damage_includes_the_origin_but_still_excludes_diagonals() {
    let mut s = realm();
    let source = put(&mut s, "Vikings", 0, 6, Region::Surface);
    let ally = put(&mut s, "Bosk Troll", 0, 6, Region::Surface);
    let enemy = put(&mut s, "Bosk Troll", 1, 6, Region::Surface);
    let diagonal = put(&mut s, "Foot Soldier", 1, 12, Region::Surface);
    let actions = expand_actions_with(&s, 0, &StaticScriptRegistry::build());
    assert!(!actions.contains(&printed_action(source, Some(12), None)));
    act(&mut s, 0, printed_action(source, Some(6), None));
    for id in [source, ally, enemy] {
        assert_eq!(unit(&s, id).damage, 2);
    }
    assert_eq!(unit(&s, diagonal).damage, 0);
}

#[test]
fn adjacent_allies_include_other_minions_here_but_not_the_doctor() {
    let mut s = realm();
    let doctor = put(&mut s, "Doctor Demetrius", 0, 6, Region::Surface);
    let other = put(&mut s, "Bosk Troll", 0, 6, Region::Surface);
    assert!(!expand_actions_with(&s, 0, &StaticScriptRegistry::build())
        .contains(&printed_action(doctor, None, Some(doctor))));
    act(&mut s, 0, printed_action(doctor, None, Some(other)));
    assert!(unit(&s, other).ward);
}
