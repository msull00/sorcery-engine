use sorcery_engine::engine::SlotOrder;
use sorcery_engine::engine::SiteSelection;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state =
        create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state.sites[11] = Some(Site::played(card("Forge"), 0, 11));
    state.sites[12] = Some(Site::played(card("Forge"), 0, 12));
    state.sites[7] = Some(Site::played(card("River of Flame"), 0, 7));
    state.sites[19] = Some(Site::played(card("Valley"), 1, 19));
    state.gain_mana(0, 15);
    for (player, sq) in [(0, 6), (1, 19)] {
        let avatar = state.players[player].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = sq;
        state.units[index].region = Region::Surface;
    }
    state
}

fn court(state: &mut GameState, sq: u8, controller: u8, stamp: u32) {
    let mut site = Site::played(card("Mobbed Court"), controller, sq);
    site.entered_at = stamp;
    state.sites[usize::from(sq)] = Some(site);
}

fn artifact(state: &mut GameState, name: &str, bearer: Option<u16>) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        owner: 0,
        controller: 0,
        card: card(name),
        sq: 6,
        region: Region::Surface,
        carried_by: bearer,
        facing: 0,
        tapped: false,
    });
    id
}

#[track_caller]
fn act(
    state: &mut GameState,
    player: u8,
    action: Action,
    registry: &StaticScriptRegistry,
) -> Vec<TraceHit> {
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, player, action, registry, &mut trace).unwrap();
    trace
}

fn spell(state: &GameState) -> Action {
    Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    }
}

fn losses(trace: &[TraceHit]) -> Vec<u8> {
    trace
        .iter()
        .filter(|hit| hit.card == card("Mobbed Court") && hit.hook_kind == HookKind::SpellCast)
        .map(|hit| hit.controller)
        .collect()
}

#[test]
fn mobbed_court_orders_distinct_sites_with_same_numbered_entity_and_resolves_opponents_first() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    let ring = artifact(&mut state, "Ring of Morrigan", Some(avatar));
    let same_number = u8::try_from(ring).unwrap();
    court(&mut state, same_number, 0, 1);
    court(&mut state, 8, 1, 2);
    court(&mut state, 9, 1, 3);
    state.players[0].hand.push(card("Earthquake"));
    let action = spell(&state);
    let trace = act(&mut state, 0, action, &registry);
    let own = Action::OrderCastSiteReaction { sq: same_number };
    let ring = Action::OrderCastReaction { source_id: ring };
    assert!(losses(&trace).is_empty());
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    let other = [8, 9].map(|sq| Action::OrderCastSiteReaction { sq });
    assert_eq!(expand_actions_with(&state, 1, &registry), other);
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    let early = act(&mut state, 1, other[1], &registry);
    assert!(losses(&early).is_empty());
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    assert_eq!(expand_actions_with(&state, 0, &registry), [ring, own]);

    act(&mut state, 0, own, &registry);
    let trace = act(
        &mut state,
        0,
        Action::ChooseTarget { target_id: None },
        &registry,
    );
    assert_eq!(losses(&trace), [1, 1, 0]);
    assert_eq!(state.avatar_of(0).unwrap().life, 17);
    act(
        &mut state,
        0,
        Action::ChooseSites {
            sites: SiteSelection::Permutation {
                anchor: 6,
                order: SlotOrder::new(&[0, 1, 2, 3]).unwrap(),
            },
        },
        &registry,
    );
    assert!(!state.has_pending_response());
}

#[test]
fn mobbed_court_keeps_a_moved_site_occurrence_through_orbs_earthquake_copy() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let orb = artifact(&mut state, "Orb of Ba'al Berith", None);
    court(&mut state, 6, 0, 1);
    state.players[0].hand.push(card("Earthquake"));
    let action = spell(&state);
    act(&mut state, 0, action, &registry);
    act(
        &mut state,
        0,
        Action::OrderCastReaction { source_id: orb },
        &registry,
    );
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    let trace = act(
        &mut state,
        0,
        Action::ChooseSites {
            sites: SiteSelection::Permutation {
                anchor: 6,
                order: SlotOrder::new(&[1, 0, 2, 3]).unwrap(),
            },
        },
        &registry,
    );
    assert_eq!(losses(&trace), [0]);
    assert_eq!(state.avatar_of(0).unwrap().life, 19);
    assert_eq!(state.sites[7].unwrap().card, card("Mobbed Court"));
    assert_ne!(state.sites[6].unwrap().card, card("Mobbed Court"));
    act(
        &mut state,
        0,
        Action::ChooseSites {
            sites: SiteSelection::Permutation {
                anchor: 6,
                order: SlotOrder::new(&[0, 1, 2, 3]).unwrap(),
            },
        },
        &registry,
    );
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Earthquake")]);
    assert!(!state.has_pending_response());
}

#[test]
fn mobbed_court_reacts_to_a_unique_cast_by_river_of_flame() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    court(&mut state, 16, 1, 1);
    state.players[0].hand.push(card("Warp Spasm"));
    summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let trace = act(
        &mut state,
        0,
        Action::CastSiteMagic {
            hand_idx: 0,
            sq: 7,
            region: Region::Underground,
            target_sq: None,
        },
        &registry,
    );
    assert_eq!(losses(&trace), [1]);
    assert_eq!(state.avatar_of(0).unwrap().life, 18);
}

#[test]
fn an_avatar_bearing_key_to_the_city_loses_no_life_to_mobbed_court() {
    let registry = StaticScriptRegistry::build();
    for (key, life) in [(false, 19), (true, 20)] {
        let mut state = realm();
        let avatar = state.players[0].avatar_unit_id;
        if key {
            artifact(&mut state, "Key to the City", Some(avatar));
        }
        court(&mut state, 8, 1, 2);
        state.players[0].hand.push(card("Earthquake"));
        let action = spell(&state);
        act(&mut state, 0, action, &registry);
        assert_eq!(state.avatar_of(0).unwrap().life, life);
    }
}
