use sorcery_engine::engine::Activation;
use sorcery_engine::{
    actions::expand_actions_without_hooks,
    cards::{Keywords, card_by_name},
    ecs::query::{View, validate_world},
    effects::{banish_minion, move_unit_to, summon_token_at},
    engine::{Action, DeckSpec, apply_action_without_hooks, check_state_based, create_game_with_first},
    grid::Region,
    state::{Artifact, GameState, Phase, Site},
};
fn card(name: &str) -> sorcery_engine::cards::CardId {
    card_by_name(name).unwrap()
}
fn setup() -> (GameState, u16) {
    let deck = DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut s = create_game_with_first([deck.clone(), deck], 42, 0);
    s.turn = 4;
    s.phase = Phase::Main;
    for sq in 0..20 {
        s.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    let id = s.alloc_id();
    s.artifacts.push(Artifact {
        id,
        card: card("Sword and Shield"),
        owner: 1,
        controller: 1,
        sq: 6,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 2,
    });
    (s, id)
}
#[test]
fn factory_preserves_identity_and_grants_own_bearer_power_once() {
    let (mut s, id) = setup();
    for sq in [5, 7] {
        s.sites[sq] = Some(Site::played(card("Infusion Factory"), 0, sq as u8));
    }
    check_state_based(&mut s);
    let u = &s.units[s.unit_index(id).unwrap()];
    assert_eq!(s.unit_power(u), 4);
    assert!(s.unit_keywords(u).has(Keywords::AUTOMATON));
    assert!(s.artifacts.is_empty());
    validate_world(View::new(&s)).unwrap();
    s.sites[5] = Some(Site::played(card("Spire"), 0, 5));
    check_state_based(&mut s);
    assert!(s.unit_index(id).is_some());
    move_unit_to(&mut s, id, 16, Region::Surface);
    check_state_based(&mut s);
    assert!(s.unit_index(id).is_none());
    assert_eq!(s.artifacts.len(), 1);
    assert_eq!(
        (s.artifacts[0].id, s.artifacts[0].sq, s.artifacts[0].facing),
        (id, 16, 2)
    );
    validate_world(View::new(&s)).unwrap();
}
#[test]
fn possession_detaches_a_carried_artifact_and_expires_when_source_leaves() {
    let (mut s, id) = setup();
    let source = summon_token_at(&mut s, "Grösse Poltergeist", 0, 7, Region::Surface).unwrap();
    let bearer = summon_token_at(&mut s, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    s.artifacts[0].carried_by = Some(bearer);
    let a = Action::ActivateAbility {
        source_id: source,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(id) },
    };
    assert!(!expand_actions_without_hooks(&s, 0).contains(&a));
    let slot = s.unit_index(source).unwrap();
    s.units[slot].entered_turn = 1;
    s.units[slot].stealth = true;
    assert!(expand_actions_without_hooks(&s, 0).contains(&a));
    assert!(s.units[slot].stealth);
    apply_action_without_hooks(&mut s, 0, a).unwrap();
    let ghost = &s.units[s.unit_index(source).unwrap()];
    assert!(ghost.tapped);
    assert!(!ghost.stealth);
    assert!(apply_action_without_hooks(&mut s, 0, a).is_err());
    let u = &s.units[s.unit_index(id).unwrap()];
    assert_eq!((u.owner, u.controller, u.carried_by), (1, 0, None));
    assert_eq!(s.unit_power(u), i16::from(u.card.def().cost.unwrap()) + 2);
    s.sites[5] = Some(Site::played(card("Infusion Factory"), 0, 5));
    banish_minion(&mut s, source, false);
    check_state_based(&mut s);
    let u = &s.units[s.unit_index(id).unwrap()];
    assert_eq!(u.controller, 1);
    assert_eq!(s.unit_power(u), 4);
    s.sites[5] = Some(Site::played(card("Spire"), 0, 5));
    check_state_based(&mut s);
    assert_eq!(s.artifacts.len(), 1);
    assert_eq!((s.artifacts[0].id, s.artifacts[0].carried_by), (id, None));
    validate_world(View::new(&s)).unwrap();
}

#[test]
fn realm_tracks_one_primary_form_per_branch() {
    use sorcery_engine::ecs::world::{Entity, EntityId};
    let (original, raw) = setup();
    let id = EntityId::try_from(raw).unwrap();
    let mut branch = original.clone();
    branch.sites[5] = Some(Site::played(card("Infusion Factory"), 0, 5));
    check_state_based(&mut branch);
    let live = branch.realm.entity(id).unwrap();
    assert!(matches!(live, Entity::Unit(_)));
    assert_eq!(live.owner(), 1);
    assert_eq!(live.squares(), 1 << 6);
    assert_eq!(branch.realm.entities().filter(|e| e.id() == raw).count(), 1);
    assert_eq!(branch.realm.controller(id), Some(1));
    assert_eq!(original.realm.controller(id), None);
    branch.clone_from(&original);
    assert!(matches!(branch.realm.entity(id), Some(Entity::Artifact(_))));
    assert_eq!(branch.realm.controller(id), None);
    validate_world(View::new(&branch)).unwrap();
}

#[test]
fn factory_returns_a_pushed_boulder_to_its_conjurer() {
    for (player, conjurer) in [(0, 1), (1, 0), (0, 0)] {
        let (mut s, _) = setup();
        s.artifacts.clear();
        s.active_player = player;
        s.sites[8] = Some(Site::played(card("Infusion Factory"), player, 8));
        let pusher = summon_token_at(&mut s, "Tooth Faeries", player, 6, Region::Surface).unwrap();
        let slot = s.unit_index(pusher).unwrap();
        s.units[slot].entered_turn = 1;
        sorcery_engine::effects::conjure_artifact_for(
            &mut s,
            "Rolling Boulder",
            conjurer,
            6,
            Region::Surface,
            None,
        );
        let id = s.artifacts[0].id;
        let pickup = Action::PickUp {
            unit_id: pusher,
            artifact_id: id,
        };
        apply_action_without_hooks(&mut s, player, pickup).unwrap();
        assert_eq!(s.realm.controller(id.try_into().unwrap()), Some(player));
        let push = Action::activate(
            id,
            Activation::Push {
                pusher_id: pusher,
                direction: sorcery_engine::grid::CardinalDirection::East,
            },
        );
        assert!(expand_actions_without_hooks(&s, player).contains(&push));
        assert!(!s.units[slot].tapped);
        apply_action_without_hooks(&mut s, player, push).unwrap();
        assert!(s.units[s.unit_index(pusher).unwrap()].tapped);
        let u = &s.units[s.unit_index(id).unwrap()];
        assert!(s.unit_keywords(u).has(Keywords::AUTOMATON));
        assert_eq!(
            (u.sq, u.carried_by, s.unit_attack(u), s.unit_defence(u)),
            (9, None, 2, 2)
        );
        assert_eq!((u.owner, u.controller), (conjurer, conjurer));
    }
}

#[test]
fn factory_uses_the_conjurer_even_when_the_owner_carries_the_artifact() {
    use sorcery_engine::ecs::lifecycle::{NewEntity, spawn_batch};

    let (mut s, _) = setup();
    let bearer = summon_token_at(&mut s, "Tooth Faeries", 1, 6, Region::Surface).unwrap();
    let mut item = s.artifacts.remove(0);
    item.id = 0;
    item.card = card("Ether Core");
    item.controller = 0;
    item.carried_by = Some(bearer);
    spawn_batch(&mut s, &[NewEntity::Artifact(item)]).unwrap();
    let id = s.artifacts[0].id;
    assert_eq!(s.realm.controller(id.try_into().unwrap()), Some(1));
    s.sites[5] = Some(Site::played(card("Infusion Factory"), 1, 5));
    check_state_based(&mut s);
    let u = &s.units[s.unit_index(id).unwrap()];
    assert_eq!((u.owner, u.controller, u.carried_by), (1, 0, None));
}

#[test]
fn possession_after_pickup_expires_to_the_conjurer_at_a_factory() {
    let (mut s, id) = setup();
    let bearer = summon_token_at(&mut s, "Tooth Faeries", 0, 6, Region::Surface).unwrap();
    let ghost = summon_token_at(&mut s, "Grösse Poltergeist", 0, 7, Region::Surface).unwrap();
    let slot = s.unit_index(ghost).unwrap();
    s.units[slot].entered_turn = 1;
    let pickup = Action::PickUp {
        unit_id: bearer,
        artifact_id: id,
    };
    apply_action_without_hooks(&mut s, 0, pickup).unwrap();
    let possess = Action::activate(
        ghost,
        Activation::Printed {
            slot: 0,
            target_sq: None,
            target_unit: Some(id),
        },
    );
    apply_action_without_hooks(&mut s, 0, possess).unwrap();
    s.sites[5] = Some(Site::played(card("Infusion Factory"), 0, 5));
    check_state_based(&mut s);
    assert_eq!(s.units[s.unit_index(id).unwrap()].controller, 0);
    banish_minion(&mut s, ghost, false);
    check_state_based(&mut s);
    assert_eq!(s.units[s.unit_index(id).unwrap()].controller, 1);
    move_unit_to(&mut s, id, 16, Region::Surface);
    check_state_based(&mut s);
    assert_eq!(s.realm.controller(id.try_into().unwrap()), None);
    let next = summon_token_at(&mut s, "Tooth Faeries", 0, 16, Region::Surface).unwrap();
    let pickup = Action::PickUp {
        unit_id: next,
        artifact_id: id,
    };
    apply_action_without_hooks(&mut s, 0, pickup).unwrap();
    s.sites[15] = Some(Site::played(card("Infusion Factory"), 0, 15));
    check_state_based(&mut s);
    assert_eq!(s.units[s.unit_index(id).unwrap()].controller, 1);
}

#[test]
fn possession_keeps_control_when_tabula_rasa_gains_its_bearer_ability() {
    for factory_first in [false, true] {
        let (mut state, id) = setup();
        state.artifacts[0].card = card("Tabula Rasa");
        if factory_first {
            state.sites[5] = Some(Site::played(card("Infusion Factory"), 1, 5));
            check_state_based(&mut state);
        }
        let ghost =
            summon_token_at(&mut state, "Grösse Poltergeist", 0, 7, Region::Surface).unwrap();
        let slot = state.unit_index(ghost).unwrap();
        state.units[slot].entered_turn = 1;
        let action = Action::activate(
            ghost,
            Activation::Printed {
                slot: 0,
                target_sq: None,
                target_unit: Some(id),
            },
        );
        apply_action_without_hooks(&mut state, 0, action).unwrap();
        assert_eq!(state.units[state.unit_index(id).unwrap()].controller, 0);
        state.sites[5] = Some(Site::played(card("Infusion Factory"), 1, 5));
        banish_minion(&mut state, ghost, false);
        check_state_based(&mut state);
        assert_eq!(state.units[state.unit_index(id).unwrap()].controller, 1);
    }
}
