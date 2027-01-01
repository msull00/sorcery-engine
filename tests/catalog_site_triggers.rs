use sorcery_engine::session::Player;
use sorcery_engine::engine::SearchPick;
use sorcery_engine::engine::HandChoice;
use sorcery_engine::engine::Placement;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::SiteTarget;
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::engine::CardinalDirection;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{deal_damage_to_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Bosk Troll"); 8],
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

fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    let offers = expand_actions_with(state, player, registry);
    assert!(offers.contains(&action), "{action:?} not in {offers:?}");
    apply_action_with::<true, _>(state, player, action, registry, &mut Vec::new()).unwrap();
}

fn play_site(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, name: &str, sq: u8) {
    state.sites[sq as usize] = None;
    state.players[player as usize].hand.push(card(name));
    let hand_idx = state.players[player as usize].hand.len() - 1;
    let avatar_idx = state.unit_index(state.players[player as usize].avatar_unit_id).unwrap();
    state.units[avatar_idx].tapped = false;
    act(
        state,
        registry,
        player,
        Action::AvatarPlaySite { hand_idx, sq },
    );
}

fn pass_to_player_main(state: &mut GameState, registry: &StaticScriptRegistry) {
    act(state, registry, state.active_player, Action::EndTurn);
    act(
        state,
        registry,
        state.active_player,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
}

#[test]
fn remaining_text_clauses_ferrymans_coin_city_of_souls_orpheus_ignis_mortuary_tom_thumb() {
    let registry = StaticScriptRegistry::build();

    // 1. Ferryman's Coin: banish up to 3 cards from any cemetery
    let mut state = realm();
    state.gain_mana(0, 5);
    state.players[0].cemetery.push(card("Bosk Troll"));
    state.players[1].cemetery.push(card("Pudge Butcher"));
    state.players[0].hand.push(card("Ferryman's Coin"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    let av0 = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        0,
        Action::CastCarriedArtifact {
            hand_idx,
            unit_id: av0,
        },
    );
    let coin_id = state.artifacts.last().unwrap().id;
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateAbility {
            source_id: coin_id,
            ability: Activation::Printed { slot: 1, target_sq: None, target_unit: None },
        },
    );
    // Banish 1 from P1 cemetery, then finish early.
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 0 }) },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCemeteryCard { card: None },
    );
    assert!(state.players[1].cemetery.is_empty());
    assert!(state.players[1].banished.contains(&card("Pudge Butcher")));
    assert_eq!(state.players[0].cemetery.len(), 1);

    // 2. City of Souls: enemy can redirect damage dealt to this site to any unit
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("City of Souls"), 0, 2));
    let target = summon_token_at(&mut state, "Skeleton", 0, 5, Region::Surface).unwrap();
    // P1 attacks City of Souls or deals site damage via Firebolts/direct site damage? Use Avatar attack on site 2.
    let p1_av_idx = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[p1_av_idx].sq = 2;
    state.units[p1_av_idx].tapped = false;
    state.active_player = 1;
    let av1 = state.players[1].avatar_unit_id;
    act(
        &mut state,
        &registry,
        1,
        Action::AttackSite {
            attacker_id: av1,
            sq: 2,
        },
    );
    // P1 (enemy of City of Souls controller P0) chooses to redirect to `target` (Skeleton, 1 def -> dies!).
    act(
        &mut state,
        &registry,
        1,
        Action::ChooseEntity { entity_id: Some(target) },
    );
    assert!(state.unit_index(target).is_none());
    assert_eq!(state.avatar_of(0).unwrap().life, 20);

    // 3. Orpheus' Crossing: Death's Door + Summon a dead minion here
    let mut state = realm();
    state.players[0].cemetery.push(card("Bosk Troll"));
    play_site(&mut state, &registry, 0, "Orpheus' Crossing", 2);
    assert!(state.avatar_of(0).unwrap().deaths_door);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) },
    );
    act(&mut state, &registry, 0, Action::ChooseDestination { dest: Loc { sq: 2, region: Region::Surface } });
    assert!(state.units.iter().any(|u| u.card == card("Bosk Troll") && u.sq == 2));

    // 4. Ignis Rex: discard a fire card -> deal 3 damage to units at adjacent location
    let mut state = realm();
    let rex = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    let ri = state.unit_index(rex).unwrap();
    state.units[ri].card = card("Ignis Rex");
    let victim = summon_token_at(&mut state, "Bosk Troll", 1, 2, Region::Surface).unwrap();
    state.players[0].hand.push(card("Flame Strike"));
    let hand_idx = state.players[0].hand.len() - 1;
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateAbility { source_id: rex, ability: Activation::DiscardAt { hand_idx, sq: 2 } },
    );
    assert!(state.unit_index(victim).is_none());

    // 5. Mismanaged Mortuary: odd count swaps, even count cancels
    let mut state = realm();
    state.players[0].cemetery.push(card("Bosk Troll"));
    state.players[1].cemetery.push(card("Pudge Butcher"));
    state.sites[1] = Some(Site::played(card("Mismanaged Mortuary"), 0, 1));
    assert_eq!(state.effective_cemetery_owner(0), 1);
    assert_eq!(state.effective_cemetery_owner(1), 0);
    state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 1, 2));
    assert_eq!(state.effective_cemetery_owner(0), 0);

    // 6. Sir Tom Thumb: may be carried by any Beast (including enemy Beast) without losing control
    let mut state = realm();
    let tom = summon_token_at(&mut state, "Sir Tom Thumb", 0, 2, Region::Surface).unwrap();
    let beast = summon_token_at(&mut state, "Grey Wolves", 1, 2, Region::Surface).unwrap();
    let ti = state.unit_index(tom).unwrap();
    let bi = state.unit_index(beast).unwrap();
    state.active_player = 1;
    act(
        &mut state,
        &registry,
        1,
        Action::PickUpCargo {
            unit_id: beast,
            artifacts: 0,
            units: 1 << ti,
        },
    );
    assert_eq!(state.units[ti].carried_by, Some(beast));
    assert_eq!(state.units[ti].controller, 0);
    assert_eq!(state.units[bi].controller, 1);
}

#[test]
fn genesis_sites_bonfire_camlann_forgotten_tomb_pyre_chapel_lookout() {
    let registry = StaticScriptRegistry::build();

    // Bonfire: destroys nearby Weapons and Armor
    let mut state = realm();
    state.gain_mana(0, 10);
    state.players[0].hand.push(card("Excalibur"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    act(
        &mut state,
        &registry,
        0,
        Action::CastArtifact {
            hand_idx,
            sq: 1,
            region: Region::Surface,
        },
    );
    play_site(&mut state, &registry, 0, "Bonfire", 2);
    act(&mut state, &registry, 0, Action::ChoosePayment { pay: true });
    assert!(state.artifacts.is_empty());

    // Fields of Camlann: (F)(F)(F) keeps 1 minion per player, kills the rest
    let mut state = realm();
    for sq in 4..7u8 {
        state.sites[sq as usize] = Some(Site::played(card("Arid Desert"), 0, sq));
    }
    let k0 = summon_token_at(&mut state, "Skeleton", 0, 1, Region::Surface).unwrap();
    let d0 = summon_token_at(&mut state, "Skeleton", 0, 2, Region::Surface).unwrap();
    let k1 = summon_token_at(&mut state, "Skeleton", 1, 12, Region::Surface).unwrap();
    let d1 = summon_token_at(&mut state, "Skeleton", 1, 13, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Fields of Camlann", 3);
    // Non-active player (P1) chooses first, then active player (P0) chooses.
    act(&mut state, &registry, 1, Action::ChooseEntity { entity_id: Some(k1) });
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(k0) });
    assert!(state.unit_index(k0).is_some());
    assert!(state.unit_index(k1).is_some());
    assert!(state.unit_index(d0).is_none());
    assert!(state.unit_index(d1).is_none());

    // Forgotten Tomb: search top 5 spells for a minion to discard, bottom the rest
    let mut state = realm();
    state.players[0].spellbook = vec![
        card("Flame Strike"),
        card("Flame Strike"),
        card("Flame Strike"),
        card("Flame Strike"),
        card("Pudge Butcher"),
        card("Flame Strike"),
    ].into();
    play_site(&mut state, &registry, 0, "Forgotten Tomb", 2);
    act(&mut state, &registry, 0, minion_occurrence("Pudge Butcher", 0));
    assert!(state.players[0].cemetery.contains(&card("Pudge Butcher")));
    assert_eq!(state.players[0].spellbook.len(), 5);

    // Codex, Automaton: "Automatons are artifacts that are minions."
    let mut state = realm();
    state.players[0].spellbook = vec![card("Flame Strike"), card("Undertaker Engine")].into();
    play_site(&mut state, &registry, 0, "Forgotten Tomb", 2);
    act(&mut state, &registry, 0, minion_occurrence("Undertaker Engine", 0));
    assert!(state.players[0].cemetery.contains(&card("Undertaker Engine")));

    // Funeral Pyre: banish up to 3 from one cemetery
    let mut state = realm();
    state.players[1].cemetery.push(card("Bosk Troll"));
    state.players[1].cemetery.push(card("Pudge Butcher"));
    play_site(&mut state, &registry, 0, "Funeral Pyre", 2);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 0 }) },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCemeteryCard { card: None },
    );
    assert_eq!(state.players[1].cemetery.len(), 1);

    // Hillside Chapel: pay (1) to tap and Ward nearby allied minion
    let mut state = realm();
    state.gain_mana(0, 2);
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Hillside Chapel", 2);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(ally) });
    let ai = state.unit_index(ally).unwrap();
    assert!(state.units[ai].tapped);
    assert!(state.units[ai].ward);

    // Monks of Kobalsa: "Can't be modified, except by Wards."
    let mut state = realm();
    state.gain_mana(0, 2);
    let monks = summon_token_at(&mut state, "Monks of Kobalsa", 0, 1, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Hillside Chapel", 2);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(monks) });
    assert!(state.units[state.unit_index(monks).unwrap()].ward);

    // The looking seat receives the observed hand privately.
    let mut state = realm();
    state.players[1].hand = vec![card("Zap!")];
    play_site(&mut state, &registry, 0, "Lookout", 2);
    let view = sorcery_engine::ecs::observation::observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert_eq!(view.players[1].revealed_hand, [card("Zap!")]);
}

#[test]
fn genesis_sites_mudslide_road_sphinx_kelp_undertow() {
    let registry = StaticScriptRegistry::build();

    // Mudslide: slides all units at land sites in column left or right
    let mut state = realm();
    let u = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap(); // col 2
    play_site(&mut state, &registry, 0, "Mudslide", 2); // col 2
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseDirection { direction: CardinalDirection::East },
    );
    assert_eq!(state.units[state.unit_index(u).unwrap()].sq, 8);

    // Road to Perdition: target nearby Evil gains or loses 1 power this turn
    let mut state = realm();
    let evil = summon_token_at(&mut state, "Pudge Butcher", 0, 1, Region::Surface).unwrap();
    let base = state.unit_power(&state.units[state.unit_index(evil).unwrap()]);
    play_site(&mut state, &registry, 0, "Road to Perdition", 2);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(evil) });
    act(
        &mut state,
        &registry,
        0,
        Action::ChoosePower { unit_id: evil, delta: 1 },
    );
    assert_eq!(state.unit_power(&state.units[state.unit_index(evil).unwrap()]), base + 1);

    // Sphinx Sarcophagus: banish two identical spells from cemeteries to draw a spell
    let mut state = realm();
    state.players[0].cemetery.push(card("Flame Strike"));
    state.players[1].cemetery.push(card("Flame Strike"));
    let hand_before = state.players[0].hand.len();
    play_site(&mut state, &registry, 0, "Sphinx Sarcophagus", 2);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseCard { card: Some(card("Flame Strike")) },
    );
    assert_eq!(state.players[0].hand.len(), hand_before + 1);
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.players[1].cemetery.is_empty());

    // Stinging Kelp: 1 damage to each minion at target site in this body of water
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spring River"), 0, 1));
    let target = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Stinging Kelp", 2);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseSquare { sq: Some(1) },
    );
    assert!(state.unit_index(target).is_none());

    // Undertow: move target unit 1 step within this body of water
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spring River"), 0, 1));
    let swimmer = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Undertow", 2);
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(swimmer) });
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseSquare { sq: Some(2) },
    );
    assert_eq!(state.units[state.unit_index(swimmer).unwrap()].sq, 2);
}

#[test]
fn movement_and_combat_sites_alcazar_fence_wall_pass_tunnel_updraft_dread() {
    let registry = StaticScriptRegistry::build();

    // Astral Alcazar: move between Astral Alcazar and any void
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Astral Alcazar"), 0, 2));
    state.sites[14] = None; // void
    let u = summon_token_at(&mut state, "Vril Revenant", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveUnit {
            unit_id: u,
            dest: Loc {
                sq: 14,
                region: Region::Void,
            },
        },
    );
    assert_eq!(state.units[state.unit_index(u).unwrap()].sq, 14);
    assert_eq!(state.units[state.unit_index(u).unwrap()].region, Region::Void);

    // "An avatar may never enter the void" (Codex, Voidwalk), so it can't use the link.
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Astral Alcazar"), 0, 2));
    state.sites[14] = None;
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 2;
    let into_void = |action: &Action| matches!(action, Action::MoveUnit { dest: Loc { region: Region::Void, .. }, .. });
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(into_void));

    // Jormungand "occupies all outer locations", so there's nowhere else that it fits.
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Astral Alcazar"), 0, 0));
    state.sites[14] = None;
    let ring = summon_token_at(&mut state, "Jormungand", 0, 0, Region::Surface).unwrap();
    state.turn = 6;
    let moves = |action: &Action| matches!(action, Action::MoveUnit { unit_id, .. } if *unit_id == ring);
    assert!(!expand_actions_with(&state, 0, &registry).iter().any(moves));

    // Endless Fence: minions can't enter this span of land from void
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Endless Fence"), 0, 2));
    let vw = summon_token_at(&mut state, "Vril Revenant", 0, 3, Region::Surface).unwrap();
    state.sites[4] = None; // void adjacent to sq 3
    let vwi = state.unit_index(vw).unwrap();
    state.units[vwi].sq = 4;
    state.units[vwi].region = Region::Void;
    state.turn = 6;
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: vw,
        dest: Loc {
            sq: 3,
            region: Region::Surface,
        },
    }));

    // Great Wall: enemy ground units can't move through top border, Airborne can
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Great Wall"), 0, 2)); // top border is sq 2 <-> sq 7
    let ground = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let flyer = summon_token_at(&mut state, "Sacred Scarabs", 1, 7, Region::Surface).unwrap();
    state.active_player = 1;
    state.turn = 6;
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: ground,
        dest: Loc {
            sq: 2,
            region: Region::Surface,
        },
    }));
    assert!(offers.contains(&Action::MoveUnit {
        unit_id: flyer,
        dest: Loc {
            sq: 2,
            region: Region::Surface,
        },
    }));

    // Mountain Pass: minions can't enter on the ground if there's already a minion atop
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Mountain Pass"), 0, 2));
    summon_token_at(&mut state, "Skeleton", 1, 2, Region::Surface).unwrap();
    let walker = summon_token_at(&mut state, "Bosk Troll", 0, 1, Region::Surface).unwrap();
    state.turn = 6;
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&Action::MoveUnit {
        unit_id: walker,
        dest: Loc {
            sq: 2,
            region: Region::Surface,
        },
    }));

    // Secret Tunnel: burrowed allies can move as if adjacent to your other sites
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Secret Tunnel"), 0, 1));
    let worm = summon_token_at(&mut state, "Sand Worm", 0, 1, Region::Underground).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveUnit {
            unit_id: worm,
            dest: Loc {
                sq: 8,
                region: Region::Underground,
            },
        },
    );
    assert_eq!(state.units[state.unit_index(worm).unwrap()].sq, 8);

    // Updraft Ridge: Airborne minions atop Updraft Ridge move freely away, which saves the step but not the tap
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Updraft Ridge"), 0, 2));
    let flyer = summon_token_at(&mut state, "Sacred Scarabs", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveByPath {
            unit_id: flyer,
            path: sorcery_engine::movement::MovePath::from_steps(&[Loc { sq: 3, region: Region::Surface }]).unwrap(),
            attack: None,
        },
    );
    assert!(state.units[state.unit_index(flyer).unwrap()].tapped);

    // Dread Thicket: first attack out of this site each turn can't be defended
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Dread Thicket"), 0, 2));
    state.sites[3] = Some(Site::played(card("Valley"), 1, 3));
    let atk = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    let _def = summon_token_at(&mut state, "Bosk Troll", 1, 4, Region::Surface).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveUnit {
            unit_id: atk,
            dest: Loc {
                sq: 3,
                region: Region::Surface,
            },
        },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseMoveAttack {
            attacker_id: atk,
            target: Some(sorcery_engine::engine::AttackTarget::Site),
        },
    );
    // Attack resolved immediately without Response::Defend!
    assert_eq!(state.avatar_of(1).unwrap().life, 20 - 3);
}

#[test]
fn fae_city_checks_effective_type_and_local_allies_on_activation() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Fae City"), 0, 2));
    let bearer = summon_token_at(&mut state, "Foot Soldier", 0, 2, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Tooth Faeries", 1, 2, Region::Surface).unwrap();
    let distant = summon_token_at(&mut state, "Tooth Faeries", 0, 8, Region::Surface).unwrap();
    for id in [bearer, enemy, distant] {
        let slot = state.unit_index(id).unwrap();
        state.units[slot].entered_turn = state.turn - 1;
    }
    let shoot = |id| Action::ActivateSite { sq: 2, target: SiteTarget::Aim { unit_id: id, direction: CardinalDirection::East } };
    assert!(!expand_actions_with(&state, 0, &registry).contains(&shoot(bearer)));
    state.players[0].hand = vec![card("Fourberie Knot")];
    state.gain_mana(0, 5);
    act(&mut state, &registry, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer });
    for id in [enemy, distant] {
        assert!(!expand_actions_with(&state, 0, &registry).contains(&shoot(id)));
        assert!(apply_action_with::<false, _>(&mut state, 0, shoot(id), &registry, &mut Vec::new()).is_err());
        assert!(!state.units[state.unit_index(id).unwrap()].tapped);
    }
    act(&mut state, &registry, 0, shoot(bearer));
    assert!(state.units[state.unit_index(bearer).unwrap()].tapped);
}

#[test]
fn shrike_orchard_checks_effective_beasts_and_target_protection() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Shrike Orchard"), 0, 2));
    state.sites[9] = Some(Site::played(card("Bower of Bliss"), 0, 9));
    state.sites[3] = Some(Site::played(card("Varmint Warrens"), 1, 3));
    let beast = summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let protected = summon_token_at(&mut state, "Foot Soldier", 1, 3, Region::Surface).unwrap();
    let hidden = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let slot = state.unit_index(hidden).unwrap();
    state.units[slot].stealth = true;
    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Apprentice Wizard")];
    act(&mut state, &registry, 0, Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface });
    let kill = Action::ChooseEntity { entity_id: Some(beast) };
    assert_eq!(expand_actions_with(&state, 0, &registry), [kill]);
    act(&mut state, &registry, 0, kill);
    assert!(state.unit_index(beast).is_none());
    assert!(state.unit_index(protected).is_some());
    assert!(state.unit_index(hidden).is_some());
}

#[test]
fn discard_blast_validates_before_payment_and_spends_only_the_source() {
    let mut state = realm();
    let [first, second] = [6, 8].map(|sq| {
        summon_token_at(&mut state, "Ignis Rex", 0, sq, Region::Surface).unwrap()
    });
    state.players[0].hand = vec![card("Flame Strike"), card("Flame Strike"), card("Valley")];
    let blast = |source_id, hand_idx, sq| Action::ActivateAbility {
        source_id, ability: Activation::DiscardAt { hand_idx, sq },
    };
    for illegal in [blast(first, 2, 7), blast(first, 0, 19)] {
        assert!(!state.actions(Player::P0).contains(&illegal));
        assert!(state.apply(Player::P0, illegal).is_err());
    }
    assert_eq!(state.players[0].hand.len(), 3);
    let action = blast(first, 0, 7);
    assert!(state.actions(Player::P0).contains(&action));
    state.apply(Player::P0, action).unwrap();
    assert!(!state.actions(Player::P0).contains(&action));
    assert!(state.apply(Player::P0, action).is_err());
    assert_eq!(state.players[0].hand.len(), 2);
    assert!(state.actions(Player::P0).contains(&blast(second, 0, 7)));
}

#[test]
fn activated_and_triggered_sites_dock_rapids_heights_fae_shrike_soldout_troll() {
    let registry = StaticScriptRegistry::build();

    // Innsmouth Dock: lure adjacent minion to step here
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Innsmouth Dock"), 0, 2));
    let prey = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Lance", 1, 3, Region::Surface, Some(prey));
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 2, target: SiteTarget::Unit(prey) },
    );
    assert_eq!(state.units[state.unit_index(prey).unwrap()].sq, 2);

    assert_eq!(state.artifacts.last().unwrap().sq, 2);
    assert_eq!(state.artifacts.last().unwrap().carried_by, Some(prey));

    // River Rapids: push minion on connected Rivers one step
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("River Rapids"), 0, 2));
    state.sites[3] = Some(Site::played(card("Spring River"), 1, 3));
    let rafter = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Surface).unwrap();
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 2, target: SiteTarget::Move { unit_id: rafter, dest: 4 } },
    );
    assert_eq!(state.units[state.unit_index(rafter).unwrap()].sq, 4);

    // Wuthering Heights: fly minion atop here onto a nearby site
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Wuthering Heights"), 0, 2));
    let rider = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 2, target: SiteTarget::Move { unit_id: rider, dest: 8 } },
    );
    assert_eq!(state.units[state.unit_index(rider).unwrap()].sq, 8);

    // Fae City: tap allied Faerie here -> shoot 1-damage projectile
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Fae City"), 0, 2));
    let faerie = summon_token_at(&mut state, "Tooth Faeries", 0, 2, Region::Surface).unwrap();
    let slot = state.unit_index(faerie).unwrap();
    state.units[slot].entered_turn = state.turn - 1;
    let target = summon_token_at(&mut state, "Skeleton", 1, 4, Region::Surface).unwrap();
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 2, target: SiteTarget::Aim { unit_id: faerie, direction: CardinalDirection::East } },
    );
    assert!(state.units[state.unit_index(faerie).unwrap()].tapped);
    assert!(state.unit_index(target).is_none());

    // Shrike Orchard: summon minion here -> kill nearby enemy Beast with <= 2 power
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Shrike Orchard"), 0, 2));
    let beast = summon_token_at(&mut state, "Grey Wolves", 1, 3, Region::Surface).unwrap();
    state.gain_mana(0, 5);
    state.players[0].hand.push(card("Apprentice Wizard"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx,
            sq: 2,
            region: Region::Surface,
        },
    );
    // The Wizard's Genesis triggers too, so their controller orders the 2 (Codex, Simultaneous Triggers).
    let wizard = state.units.iter().find(|u| u.card == card("Apprentice Wizard")).unwrap().id;
    act(&mut state, &registry, 0, Action::OrderSummonSite { unit_id: wizard, sq: 2, granted: false });
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(beast) });
    assert!(state.unit_index(beast).is_none());

    // Sold-out Cemetery: Undead enters -> pushes another Undead away one step
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sold-out Cemetery"), 0, 2));
    let first = summon_token_at(&mut state, "Skeleton", 0, 2, Region::Surface).unwrap();
    let second = summon_token_at(&mut state, "Skeleton", 0, 3, Region::Surface).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveUnit {
            unit_id: second,
            dest: Loc {
                sq: 2,
                region: Region::Surface,
            },
        },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseUnitStep { unit_id: first, dest: Loc { sq: 1, region: Region::Surface } },
    );
    assert_ne!(state.units[state.unit_index(first).unwrap()].sq, 2);

    // Troll Bridge: lone enemy enters -> discard or take 3 damage
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Troll Bridge"), 0, 2));
    let intruder = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Surface).unwrap();
    state.active_player = 1;
    state.turn = 6;
    act(
        &mut state,
        &registry,
        1,
        Action::MoveUnit {
            unit_id: intruder,
            dest: Loc {
                sq: 2,
                region: Region::Surface,
            },
        },
    );
    act(
        &mut state,
        &registry,
        1,
        Action::ChooseHandCard { choice: HandChoice::DeclineDiscard },
    );
    assert!(state.unit_index(intruder).is_none());
}

#[test]
fn static_and_replacement_sites_copse_crematory_sanctuary_permafrost_shrine_grave_wormelow_heirloom() {
    let registry = StaticScriptRegistry::build();

    // Impenetrable Copse: blocks projectiles entering from outside
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Arid Desert"), 0, 0));
    state.sites[3] = Some(Site::played(card("Impenetrable Copse"), 0, 3));
    let target = summon_token_at(&mut state, "Skeleton", 0, 3, Region::Surface).unwrap();
    state.gain_mana(0, 5);
    state.players[0].hand.push(card("Firebolts"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    let av0 = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        0,
        Action::CastMagic {
            hand_idx,
            caster_id: av0,
            target_sq: None,
            target_unit: None,
        },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseDirection {
            direction: sorcery_engine::engine::CardinalDirection::East,
        },
    );
    // Projectile stopped before entering sq 3; Skeleton survives!
    assert!(state.unit_index(target).is_some());

    // Kor Crematory: (F)(F)(F)(F) banishes cards instead of placing in cemetery
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Kor Crematory"), 0, 2));
    for sq in 4..8u8 {
        state.sites[sq as usize] = Some(Site::played(card("Arid Desert"), 0, sq));
    }
    let doomed = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    deal_damage_to_unit_id(&mut state, doomed, 5);
    check_state_based(&mut state);
    assert!(state.players[1].cemetery.is_empty());
    assert!(state.players[1].banished.contains(&card("Bosk Troll")));

    // Mount Ussar Sanctuary: (E)(E)(E)(E) Avatar arriving at Death's Door flees here and gains Ward
    let mut state = realm();
    state.sites[3] = Some(Site::played(card("Mount Ussar Sanctuary"), 0, 3));
    let av = state.players[0].avatar_unit_id;
    state.gain_mana(0, 2);
    let hand_idx = state.players[0].hand.len() as u8;
    state.players[0].hand.push(card("Toolbox"));
    act(&mut state, &StaticScriptRegistry::build(), 0, Action::CastCarriedArtifact { hand_idx, unit_id: av });
    deal_damage_to_unit_id(&mut state, av, 20);
    let avi = state.unit_index(av).unwrap();
    assert!(state.units[avi].deaths_door);
    assert_eq!(state.units[avi].sq, 3);
    assert!(state.units[avi].ward);
    assert_eq!(state.artifacts.last().unwrap().sq, 3);
    assert_eq!(state.artifacts.last().unwrap().carried_by, Some(av));

    // Permafrost: holds disable across start of turn, clears when leaving
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Permafrost"), 0, 2));
    let u = summon_token_at(&mut state, "Vril Revenant", 0, 2, Region::Surface).unwrap();
    let ui = state.unit_index(u).unwrap();
    state.units[ui].disabled = true;
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(state.units[state.unit_index(u).unwrap()].is_disabled());
    // The Dock requires a step of the minion's own (Codex, Lure).
    // A disabled minion can still leave by teleportation.
    state.sites[3] = Some(Site::played(card("Innsmouth Dock"), 0, 3));
    let lure = Action::ActivateSite { sq: 3, target: SiteTarget::Unit(u) };
    assert!(!state.actions(Player::P0).contains(&lure));
    assert!(state.apply(Player::P0, lure).is_err());
    assert!(state.units[state.unit_index(u).unwrap()].is_disabled());
    state.sites[4] = Some(Site::played(card("Spire"), 0, 4));
    state.gain_mana(0, 2);
    cast_at(&mut state, "Blink", None);
    act(
        &mut state,
        &registry,
        0,
        Action::Teleport { unit_id: u, dest: Loc { sq: 3, region: Region::Surface } },
    );
    act(&mut state, &registry, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.units[state.unit_index(u).unwrap()].sq, 3);
    assert!(!state.units[state.unit_index(u).unwrap()].is_disabled());

    // Pilgrim's Shrine: transfers Ward to leaving minion
    let mut state = realm();
    play_site(&mut state, &registry, 0, "Pilgrim's Shrine", 2);
    assert!(state.sites[2].unwrap().ward);
    let pilgrim = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    state.turn = 6;
    act(
        &mut state,
        &registry,
        0,
        Action::MoveUnit {
            unit_id: pilgrim,
            dest: Loc {
                sq: 3,
                region: Region::Surface,
            },
        },
    );
    assert!(state.units[state.unit_index(pilgrim).unwrap()].ward);
    assert!(!state.sites[2].unwrap().ward);

    // Watery Grave: enemy drowns nearby -> summons Skeleton token atop that site
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Watery Grave"), 0, 2));
    state.sites[3] = Some(Site::played(card("Spring River"), 0, 3));
    let drowner = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Underwater).unwrap();
    check_state_based(&mut state);
    assert!(state.unit_index(drowner).is_none());
    assert!(state
        .units
        .iter()
        .any(|u| u.card == card("Skeleton") && u.controller == 0 && u.sq == 3));

    // Wormelow Tump: (E)(E)(E) opponents can't affect cards in your cemetery
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Wormelow Tump"), 1, 2));
    state.players[1].cemetery.push(card("Bosk Troll"));
    state.gain_mana(0, 5);
    state.players[0].hand.push(card("Ferryman's Coin"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    let av0 = state.players[0].avatar_unit_id;
    act(
        &mut state,
        &registry,
        0,
        Action::CastCarriedArtifact {
            hand_idx,
            unit_id: av0,
        },
    );
    let coin_id = state.artifacts.last().unwrap().id;
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(!offers.contains(&Action::ActivateAbility {
        source_id: coin_id,
        ability: Activation::Printed { slot: 1, target_sq: None, target_unit: None },
    }));

    // Heirloom Lost: replace any player's Elite/Unique site under their control
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Dread Thicket"), 1, 12)); // Elite
    state.players[0].hand.push(card("Heirloom Lost"));
    let hand_idx = state.players[0].hand.len() - 1;
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].tapped = false;
    act(
        &mut state,
        &registry,
        0,
        Action::AvatarPlaySite { hand_idx, sq: 12 },
    );
    assert_eq!(state.sites[12].unwrap().card, card("Heirloom Lost"));
    assert_eq!(state.sites[12].unwrap().controller, 1);
    assert!(state.players[1].banished.contains(&card("Dread Thicket")));
}

#[test]
fn bone_rabble_and_forgotten_tomb_resolve_in_offer_order() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.players[0].cemetery.push(card("Bone Rabble"));
    state.players[0].spellbook = vec![card("Pudge Butcher")].into();
    play_site(&mut state, &registry, 0, "Forgotten Tomb", 2);
    let offers = expand_actions_with(&state, 0, &registry);
    assert_eq!(offers.len(), 2);
    for choice in [None, Some((0, Region::Surface))] {
        let mut branch = state.clone();
        let placement = choice.map(|(index, region)| Placement::Cemetery { index, region });
        act(&mut branch, &registry, 0, Action::ChoosePlacement { placement });
        assert_eq!(branch.players[0].cemetery.is_empty(), choice.is_some());
        act(&mut branch, &registry, 0, minion_occurrence("Pudge Butcher", 0));
        assert!(branch.players[0].cemetery.contains(&card("Pudge Butcher")));
        assert!(!branch.has_pending_response());
    }
}

#[test]
fn open_grave_token_choice_between_two_bone_rabble_offers() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.players[0].cemetery.push(card("Bone Rabble"));
    state.players[0].cemetery.push(card("Bone Rabble"));
    play_site(&mut state, &registry, 0, "Open Grave", 2);
    act(&mut state, &registry, 0, Action::ChoosePlacement {
        placement: Some(Placement::Cemetery { index: 1, region: Region::Surface }),
    });
    for region in [None, Some(Region::Surface)] {
        let mut branch = state.clone();
        act(&mut branch, &registry, 0, Action::ChooseSiteGenesisToken { source_sq: 2, region });
        act(&mut branch, &registry, 0, Action::ChoosePlacement { placement: None });
        assert!(!branch.has_pending_response());
    }
}

fn minion_occurrence(name: &str, occurrence: u8) -> Action {
    Action::ChooseFoundCard {
        card: Some(SearchPick::SpellbookOccurrence { card: card(name), occurrence }),
    }
}

#[test]
fn top_search_hides_positions_and_preserves_each_choice_of_copy() {
    use sorcery_engine::ecs::observation::observe_for_policy;

    let registry = StaticScriptRegistry::build();
    let play = |book: [&str; 6]| {
        let mut state = realm();
        state.players[0].spellbook = book.map(card).to_vec().into();
        play_site(&mut state, &registry, 0, "Forgotten Tomb", 2);
        state
    };
    let mut state = play(["Polar Bears", "Pudge Butcher", "Zap!", "Bosk Troll", "Pudge Butcher", "Zap!"]);
    let other = play(["Polar Bears", "Zap!", "Pudge Butcher", "Zap!", "Pudge Butcher", "Bosk Troll"]);
    let view = |state: &GameState, viewer: u8| observe_for_policy(state, viewer.try_into().unwrap(), &registry);
    let offers = view(&state, 0).visible_choices;
    assert_eq!(view(&other, 0).visible_choices, offers);
    assert!(view(&state, 1).visible_choices.is_empty());
    assert_eq!(offers.len(), 4);
    let first = minion_occurrence("Pudge Butcher", 0);
    let second = minion_occurrence("Pudge Butcher", 1);
    let skip = Action::ChooseFoundCard { card: None };
    for choice in [first, second, minion_occurrence("Bosk Troll", 0), skip] {
        assert!(offers.contains(&choice));
        assert_eq!(state.pending_choice_source(Player::P0, choice), Some(card("Forgotten Tomb")));
        assert_eq!(state.pending_choice_source(Player::P1, choice), None);
    }
    for invalid in [
        minion_occurrence("Pudge Butcher", 2),
        minion_occurrence("Polar Bears", 0),
        Action::ChooseLookedDeckCard { slot: 1 },
    ] {
        assert_eq!(state.pending_choice_source(Player::P0, invalid), None);
        assert!(state.apply(Player::P0, invalid).is_err());
        assert_eq!(view(&state, 0).visible_choices, offers);
    }
    let mut other_copy = state.clone();
    let mut declined = state.clone();
    act(&mut state, &registry, 0, first);
    act(&mut other_copy, &registry, 0, second);
    act(&mut declined, &registry, 0, skip);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Pudge Butcher")]);
    assert_eq!(other_copy.players[0].cemetery, state.players[0].cemetery);
    assert_ne!(other_copy.players[0].spellbook, state.players[0].spellbook);
    assert!(declined.players[0].cemetery.is_empty());
    assert_eq!(declined.players[0].spellbook.len(), 6);
}

#[test]
fn cemetery_replacement_covers_mill_cost_spell_and_destroyed_site_for_both_owners() {
    let registry = StaticScriptRegistry::build();
    for fire in [3, 4] {
        let mut state = realm();
        state.sites[19] = Some(Site::played(card("Kor Crematory"), 1, 19));
        for i in 0..fire - 1 {
            let sq = i + 15;
            state.sites[sq as usize] = Some(Site::played(card("Arid Desert"), 1, sq));
        }
        assert_eq!(state.thresholds_of(1).fire, fire);
        state.players[0].hand = vec![card("Craterize"), card("Pond")];
        state.players[0].spellbook = vec![card("Zap!"), card("Blink")].into();
        state.players[1].cemetery.push(card("Sling Pixies"));
        let victim = summon_token_at(&mut state, "Field Laborers", 1, 12, Region::Surface).unwrap();
        let caster_id = state.players[0].avatar_unit_id;
        state.gain_mana(0, 8);
        sorcery_engine::effects::mill_spellbook(&mut state, 0, 3);
        act(&mut state, &registry, 0, Action::CastMagic {
            hand_idx: 0, caster_id, target_sq: Some(12), target_unit: None,
        });
        assert!(state.unit_index(victim).is_none());
        assert!(state.sites[12].unwrap().is_rubble);
        let [a, b] = &state.players;
        assert!(a.spellbook.is_empty() && a.hand.is_empty());
        let caster = [card("Blink"), card("Zap!"), card("Pond"), card("Craterize")];
        let opponent = [card("Valley"), card("Field Laborers")];
        assert_eq!(b.cemetery[0], card("Sling Pixies"));
        if fire == 4 {
            assert_eq!(a.banished, caster);
            assert_eq!(b.banished, opponent);
            assert!(a.cemetery.is_empty());
            assert_eq!(b.cemetery.len(), 1);
        } else {
            assert_eq!(a.cemetery.as_slice(), caster);
            assert_eq!(&b.cemetery[1..], &opponent);
            assert!(a.banished.is_empty() && b.banished.is_empty());
        }
    }
}

#[test]
fn site_projectile_leaves_its_source_in_play_without_depositing_a_second_card() {
    let registry = StaticScriptRegistry::build();
    for hit in [false, true] {
        let mut state = realm();
        let site = card("Fae City");
        state.sites[2] = Some(Site::played(site, 0, 2));
        let shooter = summon_token_at(&mut state, "Tooth Faeries", 0, 2, Region::Surface).unwrap();
        let slot = state.unit_index(shooter).unwrap();
        state.units[slot].entered_turn = state.turn - 1;
        let victim = summon_token_at(&mut state, "Brown Bears", 1, 4, Region::Surface).unwrap();
        let direction = if hit { CardinalDirection::East } else { CardinalDirection::North };
        act(&mut state, &registry, 0, Action::ActivateSite {
            sq: 2,
            target: SiteTarget::Aim { unit_id: shooter, direction },
        });
        assert_eq!(state.sites[2].unwrap().card, site);
        assert!(state.units[state.unit_index(shooter).unwrap()].tapped);
        assert_eq!(state.units[state.unit_index(victim).unwrap()].damage, i16::from(hit));
        assert!(!state.has_pending_response());
        for p in &state.players {
            assert!(!p.cemetery.contains(&site));
            assert!(!p.banished.contains(&site));
        }
    }
}

#[test]
fn start_sites_choose_each_target_once_and_only_hostile_ward_resists() {
    let registry = StaticScriptRegistry::build();
    for first in [6, 13] {
        let mut state = realm();
        for sq in [6, 13] {
            state.sites[sq as usize] = Some(Site::played(card("Mudflow"), 0, sq));
        }
        state.sites[7].as_mut().unwrap().ward = true;
        state.sites[14] = Some(Site::played(card("Pond"), 1, 14));
        state.sites[14].as_mut().unwrap().ward = true;
        let land = summon_token_at(&mut state, "Cave Trolls", 1, 7, Region::Underground).unwrap();
        let water = summon_token_at(&mut state, "Tide Naiads", 0, 14, Region::Underwater).unwrap();
        pass_to_player_main(&mut state, &registry);
        act(&mut state, &registry, 1, Action::EndTurn);
        act(&mut state, &registry, 0, Action::OrderStartSiteTrigger { sq: first });
        for source in [first, 19 - first] {
            let offers = expand_actions_with(&state, 0, &registry);
            assert!(!offers.contains(&Action::ChooseSquare { sq: None }));
            assert!(!offers.contains(&Action::ChooseSquare { sq: Some(4) }));
            let target = if source == 6 { 7 } else { 14 };
            act(&mut state, &registry, 0, Action::ChooseSquare { sq: Some(target) });
        }
        assert!(state.sites[7].unwrap().ward);
        assert!(!state.sites[14].unwrap().ward);
        assert_eq!(state.units[state.unit_index(land).unwrap()].region, Region::Surface);
        assert_eq!(state.units[state.unit_index(water).unwrap()].region, Region::Underwater);
        act(&mut state, &registry, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
}

#[test]
fn pyre_chooses_the_pile_with_the_first_card_and_cannot_switch() {
    let registry = StaticScriptRegistry::build();
    for owner in [0u8, 1] {
        let mut state = realm();
        for seat in &mut state.players {
            seat.cemetery.extend([card("Bosk Troll"), card("Pudge Butcher")]);
        }
        play_site(&mut state, &registry, 0, "Funeral Pyre", 2);
        let pick = |owner| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: 0 }) };
        act(&mut state, &registry, 0, pick(owner));
        let available = expand_actions_with(&state, 0, &registry);
        assert!(!available.contains(&pick(1 - owner)));
        act(&mut state, &registry, 0, pick(owner));
        assert!(!state.has_pending_response());
        assert_eq!(state.players[usize::from(1 - owner)].cemetery.len(), 2);
        assert_eq!(state.players[usize::from(owner)].banished.as_slice(), [card("Bosk Troll"), card("Pudge Butcher")]);
    }
}

#[test]
fn pyre_access_fee_is_optional_and_covers_every_pick() {
    let registry = StaticScriptRegistry::build();
    for pay in [false, true] {
        let mut state = realm();
        state.sites[7] = Some(Site::played(card("Bureau of Occult Control"), 1, 7));
        state.gain_mana(0, 4);
        state.players[1].cemetery.extend([card("Zap!"); 4]);
        play_site(&mut state, &registry, 0, "Funeral Pyre", 2);
        let mana = state.available_mana(0);
        act(&mut state, &registry, 0, Action::ChoosePayment { pay });
        if pay {
            for _ in 0..3 {
                act(&mut state, &registry, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 0 }) });
            }
        }
        assert!(!state.has_pending_response());
        assert_eq!(state.available_mana(0), mana - if pay { 2 } else { 0 });
        assert_eq!(state.players[1].cemetery.len(), if pay { 1 } else { 4 });
    }
}

#[test]
fn crossing_must_summon_when_possible_and_cannot_take_protected_cards() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[17] = Some(Site::played(card("Wormelow Tump"), 1, 17));
    for player in &mut state.players {
        player.cemetery.push(card("Bosk Troll"));
    }
    play_site(&mut state, &registry, 0, "Orpheus' Crossing", 2);
    let only = Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) };
    assert_eq!(expand_actions_with(&state, 0, &registry), vec![only]);
    act(&mut state, &registry, 0, only);
    assert!(expand_actions_with(&state, 0, &registry).contains(&Action::ChooseDestination { dest: Loc { sq: 2, region: Region::Underground } }));
    act(&mut state, &registry, 0, Action::ChooseDestination { dest: Loc { sq: 2, region: Region::Surface } });
    assert_eq!(state.players[1].cemetery.len(), 1);
    assert!(state.units.iter().any(|u| u.sq == 2 && u.card == card("Bosk Troll")));
}

#[test]
fn sarcophagus_requires_spells_and_preserves_which_piles_pay_for_the_pair() {
    let registry = StaticScriptRegistry::build();
    for first in [0, 1] {
        let mut state = realm();
        state.players[0].cemetery.extend([card("Valley"), card("Zap!"), card("Zap!")]);
        state.players[1].cemetery.extend([card("Valley"), card("Zap!")]);
        let before = state.players[0].hand.len();
        play_site(&mut state, &registry, 0, "Sphinx Sarcophagus", 2);
        assert!(!expand_actions_with(&state, 0, &registry).contains(&Action::ChooseCard { card: Some(card("Valley")) }));
        act(&mut state, &registry, 0, Action::ChooseCard { card: Some(card("Zap!")) });
        let choice = Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: first, index: 1 }) };
        act(&mut state, &registry, 0, choice);
        assert!(!expand_actions_with(&state, 0, &registry).contains(&choice));
        act(&mut state, &registry, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 2 }) });
        assert_eq!(state.players[0].hand.len(), before + 1);
        assert_eq!(state.players[0].banished.len(), 2 - usize::from(first));
        assert_eq!(state.players[1].banished.len(), usize::from(first));
        assert!(!state.has_pending_response());
    }
}

#[test]
fn look_at_a_hand_is_private_triggers_sight_and_hides_subsequent_draws() {
    use sorcery_engine::ecs::observation::{observe_for_policy, public_hands};
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let view = |state: &GameState, viewer: u8| observe_for_policy(state, viewer.try_into().unwrap(), &registry);
    let viewed = [card("Blink"), card("The Inquisition"), card("Blink")];
    state.players[1].hand = viewed.to_vec();
    assert!(view(&state, 0).players[1].revealed_hand.is_empty());
    play_site(&mut state, &registry, 0, "Lookout", 2);
    assert_eq!(view(&state, 0).players[1].revealed_hand, viewed);
    assert!(public_hands(&state)[1].0.is_empty());
    assert!(view(&state, 1).players[1].revealed_hand.is_empty());
    assert!(view(&state, 1).visible_choices.contains(&Action::SummonRevealed { card: viewed[1], sq: 19, region: Region::Surface }));
    assert!(view(&state, 0).visible_choices.is_empty());
    state.players[1].hand.push(card("Polar Bears"));
    assert_eq!(view(&state, 0).players[1].revealed_hand, viewed);
}

#[test]
fn undertow_targets_only_visible_movable_units_and_respects_hostile_ward() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[1] = Some(Site::played(card("Spring River"), 0, 1));
    let id = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    let hidden = summon_token_at(&mut state, "Bosk Troll", 1, 1, Region::Surface).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].ward = true;
    let idx = state.unit_index(hidden).unwrap();
    state.units[idx].stealth = true;
    play_site(&mut state, &registry, 0, "Undertow", 2);
    let choices = expand_actions_with(&state, 0, &registry);
    assert!(!choices.contains(&Action::ChooseEntity { entity_id: Some(hidden) }));
    assert!(!choices.contains(&Action::ChooseEntity { entity_id: None }));
    act(&mut state, &registry, 0, Action::ChooseEntity { entity_id: Some(id) });
    let unit = &state.units[state.unit_index(id).unwrap()];
    assert_eq!((unit.sq, unit.ward), (1, false));
    assert!(!state.has_pending_response());
}

#[test]
fn ward_on_the_chosen_site_stops_hostile_water_damage() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let mut water = Site::played(card("Spring River"), 1, 1);
    water.ward = true;
    state.sites[1] = Some(water);
    let id = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Stinging Kelp", 2);
    act(&mut state, &registry, 0, Action::ChooseSquare { sq: Some(1) });
    assert!(state.unit_index(id).is_some());
    assert!(!state.sites[1].unwrap().ward);
}

#[test]
fn road_requires_a_visible_target_and_applies_the_chosen_change() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let ally = summon_token_at(&mut state, "Pudge Butcher", 0, 1, Region::Surface).unwrap();
    let hidden = summon_token_at(&mut state, "Pudge Butcher", 1, 1, Region::Surface).unwrap();
    let original = state.unit_power(&state.units[state.unit_index(ally).unwrap()]);
    let idx = state.unit_index(hidden).unwrap();
    state.units[idx].stealth = true;
    play_site(&mut state, &registry, 0, "Road to Perdition", 2);
    let target = Action::ChooseEntity { entity_id: Some(ally) };
    assert_eq!(expand_actions_with(&state, 0, &registry), vec![target]);
    act(&mut state, &registry, 0, target);
    act(&mut state, &registry, 0, Action::ChoosePower { unit_id: ally, delta: -1 });
    assert_eq!(state.unit_power(&state.units[state.unit_index(ally).unwrap()]), original - 1);
    assert!(state.units[state.unit_index(hidden).unwrap()].stealth);
}

// Mount Ussar Sanctuary FAQ. Flight uses the fewest steps and Ward waits for arrival.
#[test]
fn sanctuary_flight_chooses_a_shortest_path_and_stops_for_troll_bridge() {
    use sorcery_engine::movement::MovePath;
    let mut state = realm();
    state.active_player = 1;
    state.sites[1] = Some(Site::played(card("Troll Bridge"), 1, 1));
    state.sites[6] = Some(Site::played(card("Mount Ussar Sanctuary"), 0, 6));
    let unit_id = state.players[0].avatar_unit_id;
    let slot = state.unit_index(unit_id).unwrap();
    state.units[slot].tapped = true;
    deal_damage_to_unit_id(&mut state, unit_id, 20);
    let registry = StaticScriptRegistry::build();
    let route = |via| Action::MoveByPath {
        unit_id,
        path: MovePath::from_steps(&[via, 6].map(|sq| Loc { sq, region: Region::Surface })).unwrap(),
        attack: None,
    };
    let offers = expand_actions_with(&state, 0, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&route(1)) && offers.contains(&route(5)));
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    let mut direct = state.clone();
    act(&mut direct, &registry, 0, route(5));
    assert!(!direct.has_pending_response());
    assert!(direct.avatar_of(0).unwrap().ward);
    act(&mut state, &registry, 0, route(1));
    let avatar = state.avatar_of(0).unwrap();
    assert_eq!(avatar.sq, 1);
    assert!(!avatar.ward);
    act(&mut state, &registry, 0, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    let avatar = state.avatar_of(0).unwrap();
    assert_eq!(avatar.sq, 6);
    assert!(avatar.ward && avatar.tapped);
    assert!(!state.has_pending_response());
}

#[test]
fn sanctuary_grants_no_ward_when_the_avatar_has_no_route() {
    let mut state = realm();
    state.sites[1] = None;
    state.sites[5] = None;
    state.sites[3] = Some(Site::played(card("Mount Ussar Sanctuary"), 0, 3));
    let id = state.players[0].avatar_unit_id;
    deal_damage_to_unit_id(&mut state, id, 20);
    let avatar = state.avatar_of(0).unwrap();
    assert!(avatar.deaths_door);
    assert_eq!(avatar.sq, 0);
    assert!(!avatar.ward);
    assert!(!state.has_pending_response());
}

/// Kor Crematory with 4 fire: "If a card would be placed in a cemetery, banish it instead."
fn crematory_at(sq: u8) -> GameState {
    let mut state = realm();
    state.sites[usize::from(sq)] = Some(Site::played(card("Kor Crematory"), 1, sq));
    for fire in 15..18u8 {
        state.sites[usize::from(fire)] = Some(Site::played(card("Arid Desert"), 1, fire));
    }
    assert_eq!(state.thresholds_of(1).fire, 4);
    state.gain_mana(0, 12);
    state
}

fn cast_at(state: &mut GameState, name: &str, target_sq: Option<u8>) {
    state.players[0].hand.push(card(name));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic { hand_idx, caster_id, target_sq, target_unit: None };
    act(state, &StaticScriptRegistry::build(), 0, action);
}

fn revolt_realm(crematory: u8) -> GameState {
    let mut state = crematory_at(crematory);
    for sq in 1..=3 {
        state.sites[sq] = Some(Site::played(card("Arid Desert"), 0, sq as u8));
    }
    state
}

#[test]
fn warded_kor_crematory_still_banishes_peasant_revolt() {
    let mut state = revolt_realm(12);
    state.sites[12].as_mut().unwrap().ward = true;

    cast_at(&mut state, "Peasant Revolt", None);

    let site = state.sites[12].unwrap();
    assert!(!site.ward && !site.is_rubble);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished, [card("Peasant Revolt")]);
}

#[test]
fn peasant_revolt_reaches_the_cemetery_after_kor_crematory_banishes_both_sites() {
    for (crematory, pillar) in [(11, 12), (12, 11)] {
        let mut state = revolt_realm(crematory);
        state.sites[usize::from(pillar)] = Some(Site::played(card("Pillar of Zeiros"), 1, pillar));

        cast_at(&mut state, "Peasant Revolt", None);

        for sq in [crematory, pillar] {
            assert!(state.sites[usize::from(sq)].unwrap().is_rubble);
        }
        assert!(state.players[1].cemetery.is_empty());
        for name in ["Kor Crematory", "Pillar of Zeiros"] {
            assert!(state.players[1].banished.contains(&card(name)), "{name}");
        }
        assert_eq!(
            state.players[0].cemetery.as_slice(),
            [card("Peasant Revolt")]
        );
        assert!(state.players[0].banished.is_empty());
    }
}

fn cast_armageddon(state: &mut GameState) {
    for (sq, name) in [
        "Arid Desert",
        "Remote Desert",
        "Pond",
        "Spring River",
        "Cloud City",
        "Dark Tower",
    ]
    .iter()
    .enumerate()
    {
        state.sites[sq + 4] = Some(Site::played(card(name), 0, sq as u8 + 4));
    }
    cast_at(state, "Armageddon", None);
}

#[test]
fn armageddon_checks_fire_after_granary_rats_leave_a_warded_site() {
    for saved in [2, 3] {
        let mut state = crematory_at(12);
        state.sites[18] = Some(Site::played(card("Arid Desert"), 1, 18));
        state.sites[12].as_mut().unwrap().ward = true;
        for sq in 15..15 + saved {
            state.sites[sq].as_mut().unwrap().ward = true;
        }
        summon_token_at(&mut state, "Granary Rats", 1, 15, Region::Surface).unwrap();
        assert_eq!(state.thresholds_of(1).fire, 4);
        cast_armageddon(&mut state);

        assert_eq!(state.thresholds_of(1).fire, saved as u8 + 1);
        for name in ["Granary Rats", "Arid Desert"] {
            assert!(state.players[1].banished.contains(&card(name)), "{name}");
        }
        let spell = card("Armageddon");
        assert_eq!(state.players[0].banished.contains(&spell), saved == 3);
        assert_eq!(state.players[0].cemetery.contains(&spell), saved == 2);
    }
}

/// Everything destroyed by 1 effect goes together, so the Crematory still replaces it all.
#[test]
fn kor_crematory_banishes_itself_and_what_is_destroyed_with_it() {
    let mut state = crematory_at(12);
    summon_token_at(&mut state, "Field Laborers", 1, 12, Region::Surface).unwrap();
    summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Toolbox", 1, 13, Region::Surface, None);
    cast_armageddon(&mut state);
    assert!(state.sites[12].unwrap().is_rubble);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Armageddon")]);
    assert!(!state.players[0].banished.contains(&card("Armageddon")));
    assert!(state.players[1].cemetery.is_empty());
    for name in ["Kor Crematory", "Field Laborers", "Arid Desert", "Valley"] {
        assert!(state.players[1].banished.contains(&card(name)), "{name}");
    }
    assert!(state.players[0].banished.contains(&card("Bosk Troll")));

    // Craterize destroys it and kills the minion there at the same moment.
    let mut state = crematory_at(12);
    state.players[0].hand = vec![card("Pond")];
    summon_token_at(&mut state, "Field Laborers", 1, 12, Region::Surface).unwrap();
    cast_at(&mut state, "Craterize", Some(12));
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.players[1].banished, [card("Kor Crematory"), card("Field Laborers")]);
    // The spell gets there after resolving, when the Crematory has gone. Its cost was paid before.
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Craterize")]);
    assert_eq!(state.players[0].banished, [card("Pond")]);

    // It has gone, so later cards reach the cemetery.
    state.players[1].spellbook.push(card("Blink"));
    sorcery_engine::effects::mill_spellbook(&mut state, 1, 1);
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Blink")]);
}

/// A fire site that kept the Crematory at 4 fire is destroyed while it still works.
#[test]
fn kor_crematory_banishes_the_fire_site_it_needed() {
    let mut state = crematory_at(12);
    state.players[0].hand = vec![card("Pond")];
    cast_at(&mut state, "Craterize", Some(15));
    assert_eq!(state.players[1].banished, [card("Arid Desert")]);
    state.players[1].spellbook.push(card("Blink"));
    sorcery_engine::effects::mill_spellbook(&mut state, 1, 1);
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Blink")]);
}

#[test]
fn kor_crematory_banishes_the_ruby_core_it_needed() {
    let mut state = crematory_at(12);
    state.sites[17] = Some(Site::played(card("Valley"), 1, 17));
    let sq = state.units[state.unit_index(state.players[0].avatar_unit_id).unwrap()].sq;
    let bearer = summon_token_at(&mut state, "Bosk Troll", 1, sq, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Ruby Core", 1, sq, Region::Surface, Some(bearer));
    assert_eq!(state.thresholds_of(1).fire, 4);
    for near in 4..6 {
        state.sites[near] = Some(Site::played(card("Cloud City"), 0, near as u8));
    }
    cast_at(&mut state, "Disenchant", Some(sq));
    assert_eq!(state.thresholds_of(1).fire, 3);
    assert_eq!(state.players[1].banished, [card("Ruby Core")]);
}

#[test]
fn a_sacrificed_kor_crematory_is_banished() {
    let registry = StaticScriptRegistry::build();
    let mut state = crematory_at(12);
    for site in state.sites.iter_mut().flatten() {
        (site.owner, site.controller) = (0, 0);
    }
    state.players[0].hand = vec![card("King Krakalak")];
    let cast = expand_actions_with(&state, 0, &registry).into_iter()
        .find(|action| matches!(action, Action::CastMinion { sq: 12, .. })).unwrap();
    act(&mut state, &registry, 0, cast);
    assert!(state.sites[12].unwrap().is_rubble);
    assert_eq!(state.players[0].banished, [card("Kor Crematory")]);
    assert!(state.players[0].cemetery.is_empty());
}
