use sorcery_engine::engine::CastDeclaration;
use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn realm() -> GameState {
    realm_with("Animist", "Sorcerer")
}

fn realm_with(first: &str, second: &str) -> GameState {
    let deck = |avatar| DeckSpec {
        avatar: card(avatar),
        collection: vec![],
        spellbook: vec![],
        atlas: vec![],
    };
    let mut state =
        create_game_in_format([deck(first), deck(second)], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, name, player) in [
        (5, "Valley", 0),
        (6, "Court of Equity", 0),
        (7, "Gnome Hollows", 0),
        (8, "Spire", 0),
        (9, "Spire", 0),
        (10, "Spire", 0),
        (11, "Aqueduct", 0),
        (12, "Aqueduct", 0),
        (13, "Valley", 0),
        (19, "Steppe", 1),
    ] {
        state.sites[usize::from(sq)] = Some(Site::played(card(name), player, sq));
    }
    state.gain_mana(0, 15);
    for (player, sq) in [(0, 5), (1, 19)] {
        let avatar = state.players[player].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = sq;
        state.units[index].region = Region::Surface;
    }
    state
}

fn declare(state: &GameState, sq: u8, x: Option<u16>) -> Action {
    Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Spirit {
            dest: surface(sq),
            x,
        },
    }
}

fn play_as(state: &mut GameState, player: u8, action: Action, registry: &StaticScriptRegistry) {
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    apply_action_with::<true, _>(state, player, action, registry, &mut Vec::new()).unwrap();
}

fn play(state: &mut GameState, action: Action, registry: &StaticScriptRegistry) {
    play_as(state, 0, action, registry);
}

#[test]
fn vivien_borrows_the_opposing_animists_spirit_cast() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with("Sorcerer", "Animist");
    state.sites.fill(None);
    state.sites[5] = Some(Site::played(card("Steppe"), 0, 5));
    state.sites[11] = Some(Site::played(card("Haystack"), 0, 11));
    state.sites[6] = Some(Site::played(card("Steppe"), 1, 6));
    let enemy = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[enemy].sq = 6;
    let life = state.units[enemy].life;
    assert!(state.pay_mana(0, (state.available_mana(0) - 4) as u8));
    let smite = card("Smite");
    state.players[0].hand.push(smite);
    let vivien =
        summon_token_at(&mut state, "Vivien the Enchantress", 0, 5, Region::Surface).unwrap();
    let slot = state.unit_index(vivien).unwrap();
    state.units[slot].tapped = true;
    let action = declare(&state, 11, None);
    assert_eq!(state.available_mana(0), 4);
    let mut unavailable = state.clone();
    unavailable.units[slot].controller = 1;
    assert!(!expand_actions_with(&unavailable, 0, &registry).contains(&action));
    unavailable.units[slot].controller = 0;
    unavailable.units[slot].disabled = true;
    assert!(!expand_actions_with(&unavailable, 0, &registry).contains(&action));
    unavailable.units[slot].disabled = false;
    unavailable.units[slot].silenced = true;
    assert!(!expand_actions_with(&unavailable, 0, &registry).contains(&action));
    unavailable.units.remove(slot);
    assert!(!expand_actions_with(&unavailable, 0, &registry).contains(&action));
    assert!(
        apply_action_with::<true, _>(&mut unavailable, 0, action, &registry, &mut Vec::new())
            .is_err()
    );

    play(&mut state, action, &registry);
    let spirit = state.units.iter().find(|unit| unit.card == smite).unwrap();
    assert_eq!(
        (spirit.controller, spirit.sq, state.unit_attack(spirit)),
        (0, 11, 4)
    );
    assert_eq!(state.avatar_of(1).unwrap().life, life);
    assert_eq!(state.available_mana(0), 0);
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty());
}

#[test]
fn craterize_is_a_blank_earth_elite_spirit_with_its_printed_power() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let craterize = card("Craterize");
    state.players[0].hand.push(craterize);
    let orb = state.alloc_id();
    state.artifacts.push(Artifact {
        id: orb,
        card: card("Orb of Ba'al Berith"),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });

    for illegal in [
        declare(&state, 7, None),
        declare(&state, 19, None),
        declare(&state, u8::MAX, None),
        declare(&state, 6, Some(8)),
    ] {
        assert!(!expand_actions_with(&state, 0, &registry).contains(&illegal));
        assert!(
            apply_action_with::<false, _>(&mut state, 0, illegal, &registry, &mut Vec::new())
                .is_err()
        );
    }
    assert_eq!(state.players[0].hand.as_slice(), &[craterize]);

    let action = declare(&state, 6, None);
    let avatar = state.players[0].avatar_unit_id;
    let mana = state.available_mana(0);
    play(&mut state, action, &registry);
    let spirit = state
        .units
        .iter()
        .find(|unit| !unit.is_avatar && unit.card == craterize)
        .unwrap();
    let spirit_id = spirit.id;
    assert_eq!(spirit.physical_card(), craterize);
    assert_eq!(
        (state.unit_attack(spirit), state.unit_defence(spirit)),
        (8, 8)
    );
    assert!(
        !state
            .unit_keywords(spirit)
            .has(Keywords::AIRBORNE | Keywords::VOIDWALK)
    );
    assert_eq!(state.available_mana(0), mana - 9);
    assert_eq!(state.sites[6].unwrap().card, card("Court of Equity"));
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty());
    assert!(!state.has_pending_response());
    state.players[0].hand.push(card("Zap!"));
    play(
        &mut state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: avatar,
            target_sq: Some(6),
            target_unit: Some(spirit_id),
        },
        &registry,
    );
    assert!(
        expand_actions_with(&state, 0, &registry)
            .contains(&Action::ChooseCast { declaration: CastDeclaration::KeepTargets })
    );
}

#[test]
fn spirit_subtype_grants_wild_hunt_charge_and_x_ignores_the_court_surcharge() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    summon_token_at(&mut state, "The Wild Hunt", 0, 8, Region::Surface).unwrap();
    let barrage = card("Arcane Barrage");
    let avatar = state.players[0].avatar_unit_id;
    let ring = state.alloc_id();
    state.artifacts.push(Artifact {
        id: ring,
        card: card("Ring of Morrigan"),
        owner: 0,
        controller: 0,
        sq: 5,
        region: Region::Surface,
        carried_by: Some(avatar),
        facing: 0,
        tapped: false,
    });
    summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    state.players[0].hand.push(barrage);
    let mana = state.available_mana(0);
    let action = declare(&state, 9, Some(4));
    assert!(!expand_actions_with(&state, 0, &registry).contains(&declare(&state, 9, None)));
    play(&mut state, action, &registry);
    assert!(!state.units.iter().any(|unit| unit.card == barrage));
    play(
        &mut state,
        Action::ChooseTarget { target_id: None },
        &registry,
    );
    let spirit = state
        .units
        .iter()
        .find(|unit| unit.card == barrage)
        .unwrap();
    assert_eq!(
        (state.unit_attack(spirit), state.unit_defence(spirit)),
        (4, 4)
    );
    assert!(state.unit_keywords(spirit).has(Keywords::CHARGE));
    assert_eq!(state.available_mana(0), mana - 5);
    assert!(state.players[0].cemetery.is_empty());
}

#[test]
fn a_basic_copy_of_an_animist_spirit_visits_the_original_owners_cemetery() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let craterize = card("Craterize");
    let selfsame = card("Selfsame Simulacrum");
    state.players[0].hand.extend([craterize, selfsame]);
    let action = declare(&state, 12, None);
    play(&mut state, action, &registry);
    let source = state
        .units
        .iter()
        .find(|unit| unit.card == craterize)
        .unwrap()
        .id;
    play(
        &mut state,
        Action::CastMinion {
            hand_idx: 0,
            sq: 11,
            region: Region::Surface,
        },
        &registry,
    );
    let before = state.next_id;
    play(
        &mut state,
        Action::ChooseEntity { entity_id: Some(source) },
        &registry,
    );
    assert_eq!(state.next_id, before);
    assert_eq!(state.players[0].cemetery.as_slice(), &[selfsame]);
    assert!(state.players[0].banished.is_empty());
    assert!(
        !state
            .units
            .iter()
            .any(|unit| unit.physical_card() == selfsame)
    );
    assert!(state.unit_index(source).is_some());
    assert!(state.sites[11].is_some());
}

#[test]
fn boneyard_preserves_both_cemetery_occurrences_when_selfsame_copies_a_spirit() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let magic = card("Craterize");
    let selfsame = card("Selfsame Simulacrum");
    state.players[0].hand.extend([magic, card("Boneyard")]);
    for player in &mut state.players {
        player.cemetery.push(selfsame);
    }
    let action = declare(&state, 12, None);
    play(&mut state, action, &registry);
    let source = state
        .units
        .iter()
        .find(|unit| unit.card == magic)
        .unwrap()
        .id;
    play(
        &mut state,
        Action::AvatarPlaySite {
            hand_idx: 0,
            sq: 17,
        },
        &registry,
    );
    let select = Action::ChoosePlacement {
        placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
    };
    play_as(&mut state, 1, select, &registry);
    play_as(&mut state, 0, select, &registry);
    let copy = Action::ChooseEntity { entity_id: Some(source) };
    play_as(&mut state, 1, copy, &registry);
    play_as(&mut state, 0, copy, &registry);
    for player in &state.players {
        assert_eq!(player.cemetery.as_slice(), &[selfsame]);
        assert!(player.banished.is_empty());
    }
    assert!(
        !state
            .units
            .iter()
            .any(|unit| unit.physical_card() == selfsame)
    );
    assert!(!state.has_pending_response());
}

#[test]
fn a_spirit_can_be_cast_wherever_another_card_lets_minions_go() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.players[0].hand.push(card("Craterize"));
    let offers = |state: &GameState, sq| expand_actions_with(state, 0, &registry).contains(&declare(state, sq, None));
    assert!(!offers(&state, 19));

    let mut owl = state.clone();
    summon_token_at(&mut owl, "Ominous Owl", 0, 19, Region::Surface).unwrap();
    assert!(offers(&owl, 19));
    let action = declare(&owl, 19, None);
    play(&mut owl, action, &registry);
    assert!(owl.units.iter().any(|unit| unit.card == card("Craterize") && unit.sq == 19));

    let id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        animation: None, copied_from: None, mesmerism: None, owner: 0, id, card: card("Summoning Sphere"),
        controller: 0, sq_mask: 1 << 19, entered_turn: 1, entered_at: u32::from(id), border: None,
    });
    assert!(offers(&state, 19));
}

#[test]
fn a_spirit_can_be_cast_to_sites_that_give_it_stealth_or_charge() {
    let registry = StaticScriptRegistry::build();
    let mut base = realm();
    base.players[0].hand.push(card("Craterize"));
    let offers = |state: &GameState, sq| expand_actions_with(state, 0, &registry).contains(&declare(state, sq, None));
    let spirit = |state: &GameState| *state.units.iter().find(|unit| unit.card == card("Craterize")).unwrap();

    // City of Traitors: "your opponent can cast minions to this site Stealthed."
    let mut state = base.clone();
    state.sites[18] = Some(Site::played(card("City of Traitors"), 1, 18));
    assert!(offers(&state, 18));
    let action = declare(&state, 18, None);
    play(&mut state, action, &registry);
    assert!(spirit(&state).stealth);

    // Evil Presence: "You may summon Spirits to affected sites."
    let mut state = base;
    let id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        animation: None, copied_from: None, mesmerism: None, owner: 0, id, card: card("Evil Presence"),
        controller: 0, sq_mask: 1 << 19, entered_turn: 1, entered_at: u32::from(id), border: None,
    });
    assert!(offers(&state, 19));
    let action = declare(&state, 19, None);
    play(&mut state, action, &registry);
    assert!(state.unit_keywords(&spirit(&state)).has(Keywords::CHARGE));
    assert!(state.auras.is_empty() && state.players[0].hand.contains(&card("Evil Presence")));
}
