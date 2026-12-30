use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{query::View, world::UnitId};
use sorcery_engine::effects::{HookKind, summon_token_at};
use sorcery_engine::engine::{
    CastSource,
    Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        spellbook: vec![card("Bosk Troll"); 8],
        atlas: vec![card("Valley"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let (name, owner) = match sq {
            3 | 4 => ("Bonfire", 1),
            9 => ("Spire", 1),
            11 => ("Pond", 0),
            _ => ("Valley", 0),
        };
        *site = Some(Site::played(card(name), owner, sq as u8));
    }
    state.sites[6] = None;
    state.sites[8] = None;
    for (player, sq) in [(0, 5), (1, 9)] {
        let slot = state
            .unit_index(state.players[player].avatar_unit_id)
            .unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn act(
    state: &mut GameState,
    registry: &StaticScriptRegistry,
    action: Action,
) -> Vec<sorcery_engine::effects::TraceHit> {
    let player = state.action_player();
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    let mut trace = vec![];
    apply_action_with::<true, _>(state, player, action, registry, &mut trace)
        .unwrap_or_else(|error| panic!("{action:?}: {error}"));
    trace
}

fn start_next_turn(state: &mut GameState, registry: &StaticScriptRegistry) {
    act(state, registry, Action::EndTurn);
    if state.phase == Phase::Start {
        act(
            state,
            registry,
            Action::DrawChoice {
                deck: DeckChoice::Spellbook,
            },
        );
    }
    assert_eq!(state.phase, Phase::Main);
}

fn establish_protection(state: &mut GameState, registry: &StaticScriptRegistry) {
    state.players[0].hand = vec![card("Humming Hummocks")];
    let trace = act(
        state,
        registry,
        Action::AvatarPlaySite { hand_idx: 0, sq: 6 },
    );
    assert!(
        trace
            .iter()
            .any(|hit| hit.card == card("Humming Hummocks") && hit.hook_kind == HookKind::Genesis)
    );
    assert!(!state.has_pending_response());
}

fn protected(state: &GameState, id: u16) -> bool {
    View::new(state)
        .effective_unit(UnitId::try_from(id).unwrap())
        .unwrap()
        .protected_from_magic
}

#[test]
fn protection_tracks_nearby_allies_and_terrain_and_expires_on_the_controllers_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let underground =
        summon_token_at(&mut state, "Root Spider", 0, 12, Region::Underground).unwrap();
    let underwater =
        summon_token_at(&mut state, "Giant Shark", 0, 11, Region::Underwater).unwrap();
    let avatar = state.players[0].avatar_unit_id;
    assert!(!protected(&state, ally));
    establish_protection(&mut state, &registry);
    for id in [ally, underground, avatar] {
        assert!(protected(&state, id));
    }
    for id in [enemy, underwater] {
        assert!(!protected(&state, id));
    }

    let entrant = summon_token_at(&mut state, "Bosk Troll", 0, 2, Region::Surface).unwrap();
    assert!(protected(&state, entrant));
    let ally_slot = state.unit_index(ally).unwrap();
    state.units[ally_slot].sq = 3;
    assert!(!protected(&state, ally));
    state.units[ally_slot].sq = 7;
    start_next_turn(&mut state, &registry);
    assert!(protected(&state, ally));

    let mut moved_site = state.clone();
    moved_site.sites.swap(6, 9);
    moved_site.sites[6].as_mut().unwrap().sq = 6;
    moved_site.sites[9].as_mut().unwrap().sq = 9;
    assert!(!protected(&moved_site, ally));
    moved_site.units[ally_slot].sq = 4;
    assert!(protected(&moved_site, ally));
    moved_site.sites[9] = None;
    assert!(!protected(&moved_site, ally));

    start_next_turn(&mut state, &registry);
    for id in [ally, underground, avatar, entrant] {
        assert!(!protected(&state, id));
    }
}

#[test]
fn protected_allies_ignore_site_and_magic_sources_but_take_strike_damage() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    establish_protection(&mut state, &registry);
    start_next_turn(&mut state, &registry);

    state.players[1].hand = vec![card("Red Desert")];
    act(
        &mut state,
        &registry,
        Action::AvatarPlaySite { hand_idx: 0, sq: 8 },
    );
    act(
        &mut state,
        &registry,
        Action::ChooseSiteGenesisTarget {
            source_sq: 8,
            target_sq: 7,
        },
    );
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 0);
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].damage, 1);

    let caster_id = state.players[1].avatar_unit_id;
    state.players[1].hand = vec![card("Zap!")];
    let zap = |unit| Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(7),
        target_unit: Some(unit),
    };
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(offers.contains(&zap(enemy)));
    assert!(!offers.contains(&zap(ally)));
    assert!(
        apply_action_with::<false, _>(&mut state, 1, zap(ally), &registry, &mut vec![])
            .is_err()
    );

    let mut blast = state.clone();
    blast.players[1].hand = vec![card("Minor Explosion")];
    act(
        &mut blast,
        &registry,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(7),
            target_unit: None,
        },
    );
    assert_eq!(blast.units[blast.unit_index(ally).unwrap()].damage, 0);
    assert!(blast.unit_index(enemy).is_none());

    let foot_soldier =
        summon_token_at(&mut state, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    let attacker = state.unit_index(foot_soldier).unwrap();
    state.units[attacker].entered_turn = 1;
    act(
        &mut state,
        &registry,
        Action::AttackUnit {
            attacker_id: foot_soldier,
            target_id: ally,
        },
    );
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 1);
}

#[test]
fn protection_blocks_beneficial_magic_and_site_life_loss_while_the_avatar_is_nearby() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let target = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
    let caster_id = state.players[0].avatar_unit_id;
    let avatar_slot = state.unit_index(caster_id).unwrap();
    state.units[avatar_slot].life = 15;
    establish_protection(&mut state, &registry);
    state.players[0].hand = vec![card("Invigorate")];
    act(
        &mut state,
        &registry,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: Some(3),
            target_unit: Some(target),
        },
    );
    assert_eq!(state.avatar_of(0).unwrap().life, 15);
    assert_eq!(state.units[state.unit_index(target).unwrap()].temp_power, 3);

    start_next_turn(&mut state, &registry);
    state.players[1].hand = vec![card("Poisoned Well")];
    let play = Action::AvatarPlaySite { hand_idx: 0, sq: 8 };
    let mut outside = state.clone();
    outside.units[avatar_slot].sq = 15;
    act(&mut outside, &registry, play);
    assert!(outside.avatar_of(0).unwrap().life < 15);
    act(&mut state, &registry, play);
    assert_eq!(state.avatar_of(0).unwrap().life, 15);
}

#[test]
fn a_protected_avatar_ignores_life_loss_from_artifacts() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let bearer = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
    let avatar_slot = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    establish_protection(&mut state, &registry);
    state.artifacts.push(Artifact {
        id: 900,
        card: card("Blade of Thorns"),
        owner: 0,
        controller: 0,
        sq: 3,
        region: Region::Surface,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });

    let life_after = |avatar_sq: u8| {
        let mut state = state.clone();
        state.units[avatar_slot].sq = avatar_sq;
        let before = state.avatar_of(0).unwrap().life;
        act(&mut state, &registry, Action::EndTurn);
        before - state.avatar_of(0).unwrap().life
    };
    assert_eq!(life_after(15), 2);
    assert_eq!(life_after(5), 0);
}

#[test]
fn a_protected_minion_ignores_burrowing_from_a_site() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let near = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Bosk Troll", 0, 15, Region::Surface).unwrap();
    state.sites[17] = Some(Site::played(card("Kingdom of Agartha"), 0, 17));
    let burrows = |state: &GameState, id| {
        state.unit_keywords(&state.units[state.unit_index(id).unwrap()]).has(Keywords::BURROWING)
    };
    assert!(burrows(&state, near) && burrows(&state, far));
    establish_protection(&mut state, &registry);
    assert!(!burrows(&state, near));
    assert!(burrows(&state, far));
}

// Ring of Morrigan: "Whenever this unit casts a spell, they may deal 1 damage". The unit deals it.
#[test]
fn an_enemy_ring_bearer_damages_a_protected_ally() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 15..20 {
        state.sites[sq] = Some(Site::played(card(if sq < 17 { "Valley" } else { "Pond" }), 1, sq as u8));
    }
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 5, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 15, Region::Surface).unwrap();
    establish_protection(&mut state, &registry);
    let caster_id = state.players[1].avatar_unit_id;
    let slot = state.unit_index(caster_id).unwrap();
    state.units[slot].sq = 10;
    state.units[slot].life = 15;
    state.artifacts.push(Artifact {
        id: 900,
        card: card("Ring of Morrigan"),
        owner: 1,
        controller: 1,
        sq: 10,
        region: Region::Surface,
        carried_by: Some(caster_id),
        tapped: false,
        facing: 0,
    });
    start_next_turn(&mut state, &registry);
    state.players[1].hand = vec![card("Invigorate")];
    act(&mut state, &registry, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(15), target_unit: Some(other),
    });
    act(&mut state, &registry, Action::ChooseTarget { target_id: Some(ally) });
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 1);
    // 3 from Invigorate, 1 from the Ring.
    assert_eq!(state.avatar_of(1).unwrap().life, 19);
}

fn equip(state: &mut GameState, name: &str, bearer: u16) -> u16 {
    let unit = state.units[state.unit_index(bearer).unwrap()];
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: unit.controller,
        controller: unit.controller,
        sq: unit.sq,
        region: unit.region,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    id
}

// Codex, Protected from X: "X cannot ... modify ... the Protected unit." Its own artifacts are X too,
// so they give it no power and no abilities. An unprotected bearer keeps both.
#[test]
fn a_protected_bearer_gets_no_power_or_abilities_from_its_artifacts() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let near = summon_token_at(&mut state, "Bosk Troll", 0, 5, Region::Surface).unwrap();
    let far = summon_token_at(&mut state, "Bosk Troll", 0, 19, Region::Surface).unwrap();
    for unit in &mut state.units {
        unit.entered_turn = 1;
    }
    let plain = state.effective_stats(&state.units[state.unit_index(near).unwrap()]);
    let gear = ["Sword and Shield", "Rhongomyniad", "Meat Hook", "Silver Bullet", "Poisonous Dagger"];
    let [on_near, on_far] = [near, far].map(|bearer| gear.map(|name| equip(&mut state, name, bearer)));
    state.players[0].collection = vec![card("Kite Archer")];
    establish_protection(&mut state, &registry);
    let unit = |id| state.units[state.unit_index(id).unwrap()];
    let offers = expand_actions_with(&state, 0, &registry);
    let offered = |id| offers.iter().any(|action| matches!(action, Action::ActivateAbility { source_id, .. } if *source_id == id));
    assert_eq!(state.effective_stats(&unit(near)), plain);
    assert_eq!(state.effective_stats(&unit(far)), (plain.0 + 2, plain.1 + 2));
    for keyword in [Keywords::STRIKE_FIRST, Keywords::LETHAL] {
        assert!(!state.unit_keywords(&unit(near)).has(keyword));
        assert!(state.unit_keywords(&unit(far)).has(keyword));
    }
    for slot in 1..4 {
        assert!(!offered(on_near[slot]), "{}", gear[slot]);
        assert!(offered(on_far[slot]), "{}", gear[slot]);
    }
}

// Rolling Boulder: "Units here have ...", so a protected unit doesn't get the ability.
#[test]
fn a_protected_unit_cannot_push_a_rolling_boulder() {
    for protect in [false, true] {
        let registry = StaticScriptRegistry::build();
        let mut state = realm();
        let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
        state.units.last_mut().unwrap().entered_turn = 1;
        let boulder = equip(&mut state, "Rolling Boulder", ally);
        state.artifacts.last_mut().unwrap().carried_by = None;
        if protect {
            establish_protection(&mut state, &registry);
        }
        let offers = expand_actions_with(&state, 0, &registry);
        let push = offers.iter().any(|action| format!("{action:?}").contains(&format!("source_id: {boulder},")));
        assert_eq!(push, !protect);
    }
}

// These artifacts have the ability themselves and don't change their bearer.
#[test]
fn a_protected_bearer_still_uses_toolbox_and_the_book_of_the_dead() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let toolbox = equip(&mut state, "Toolbox", avatar);
    let book = equip(&mut state, "Book of the Dead", avatar);
    state.players[0].collection = vec![card("Foot Soldier")];
    state.players[1].cemetery = vec![card("Field Laborers")].into();
    establish_protection(&mut state, &registry);
    state.gain_mana(0, 5);
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.iter().any(|action| matches!(action, Action::ActivateAbility { source_id, .. } if *source_id == toolbox)));
    assert!(offers.iter().any(|action| matches!(action, Action::CastSpell { source: CastSource::Document { artifact_id, .. }, .. } if *artifact_id == book)));
}

// Ring of Morrigan: "Bearer has ...", so a protected bearer doesn't have the ability.
#[test]
fn a_protected_avatar_gains_nothing_from_its_ring_of_morrigan() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 0, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 3, Region::Surface).unwrap();
    let caster_id = state.players[0].avatar_unit_id;
    let avatar_slot = state.unit_index(caster_id).unwrap();
    state.units[avatar_slot].life = 15;
    establish_protection(&mut state, &registry);
    equip(&mut state, "Ring of Morrigan", caster_id);
    state.players[0].hand = vec![card("Invigorate")];
    let cast = Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(3), target_unit: Some(ally) };
    act(&mut state, &registry, cast);
    assert!(!state.has_pending_response());
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].damage, 0);
    assert_eq!(state.avatar_of(0).unwrap().life, 15);
}

/// Doubling or splashing strike damage changes the damage, not the bearer (Codex, Modifying Damage).
#[test]
fn protected_bearers_still_deal_doubled_and_splashed_strike_damage() {
    let registry = StaticScriptRegistry::build();
    for (item, struck, beside) in [("Grim Guisarme", 2, 0), ("Flaming Sword", 1, 1)] {
        let mut state = realm();
        establish_protection(&mut state, &registry);
        let bearer = summon_token_at(&mut state, "Foot Soldier", 0, 7, Region::Surface).unwrap();
        let [target, other] = std::array::from_fn(|_| {
            summon_token_at(&mut state, "Amazon Warriors", 1, 7, Region::Surface).unwrap()
        });
        let slot = state.unit_index(other).unwrap();
        state.units[slot].tapped = true;
        let slot = state.unit_index(bearer).unwrap();
        state.units[slot].entered_turn = 1;
        state.artifacts.push(sorcery_engine::state::Artifact {
            id: 900, card: card(item), owner: 0, controller: 0, sq: 7, region: Region::Surface,
            carried_by: Some(bearer), facing: 0, tapped: false,
        });
        act(&mut state, &registry, Action::AttackUnit { attacker_id: bearer, target_id: target });
        let damage = |id| state.units[state.unit_index(id).unwrap()].damage;
        assert_eq!((damage(target), damage(other)), (struck, beside), "{item}");
    }
}

// The Empyrean: "Provides (A)(E)(F)(W) if you control a nearby Angel or Ward." Codex, Protected from X: a protected Key
// bearer still counts, and its player still has The Empyrean's threshold. Kingdom of Agartha: "(E)(E)(E) — All minions
// have Burrowing." It asks for that threshold while the engine works out the terrain that protection needs.
#[test]
fn a_protected_angel_or_ward_still_powers_the_empyrean() {
    let registry = StaticScriptRegistry::build();
    // Square 7 is nearby both sites. Square 3 is nearby only The Empyrean. Mountain Giant takes 4 squares.
    for (name, ward, sq, powered) in [
        ("Guardian Angel", false, 7, true),
        ("Guardian Angel", false, 3, true),
        ("Bosk Troll", true, 7, true),
        ("Bosk Troll", true, 3, true),
        ("Bosk Troll", false, 7, false),
        ("Bosk Troll", false, 3, false),
        ("Mountain Giant", true, 7, true),
        ("Mountain Giant", false, 7, false),
    ] {
        let mut state = realm();
        // The Kingdom and the Hummocks give 1 earth each.
        for site in state.sites.iter_mut().flatten() {
            if site.card == card("Valley") {
                site.card = card("Spire");
            }
        }
        state.sites[7] = Some(Site::played(card("The Empyrean"), 0, 7));
        state.sites[8] = Some(Site::played(card("Spire"), 0, 8));
        state.sites[17] = Some(Site::played(card("Kingdom of Agartha"), 0, 17));
        let ally = summon_token_at(&mut state, name, 0, sq, Region::Surface).unwrap();
        let far = summon_token_at(&mut state, "Bosk Troll", 0, 19, Region::Surface).unwrap();
        let slot = state.unit_index(ally).unwrap();
        state.units[slot].ward = ward;
        let earth = |state: &GameState| state.thresholds_of(0).earth;
        assert_eq!(earth(&state), 1 + u8::from(powered), "{name} {ward} {sq}");
        establish_protection(&mut state, &registry);
        assert_eq!(protected(&state, ally), sq == 7);
        assert!(!protected(&state, far));
        assert_eq!(earth(&state), 2 + u8::from(powered), "{name} {ward} {sq}");
        assert_eq!(state.terrain_masks().all_minions_burrow, powered);
        let burrows = |id| state.unit_keywords(&state.units[state.unit_index(id).unwrap()]).has(Keywords::BURROWING);
        assert_eq!(burrows(far), powered);
        assert!(sq == 3 || !burrows(ally));
    }
}
