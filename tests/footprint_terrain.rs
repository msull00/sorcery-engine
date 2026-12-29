use sorcery_engine::engine::SiteTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{
    geometry::locations,
    query::{View, validate_world},
};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn loc(sq: u8, region: Region) -> Loc {
    Loc { sq, region }
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

#[track_caller]
fn act(state: &mut GameState, action: Action) -> Vec<TraceHit> {
    let registry = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, 0, &registry).contains(&action),
        "{action:?}"
    );
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, 0, action, &registry, &mut trace).unwrap();
    assert!(validate_world(View::new(state)).is_ok());
    trace
}

fn equip(state: &mut GameState, name: &str, unit_id: u16, sq: u8) -> u16 {
    state.players[0].hand.push(card(name));
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Equip {
                unit_id,
                at: loc(sq, Region::Surface),
            },
        },
    );
    state.artifacts.last().expect("cast artifact").id
}

fn magic(state: &mut GameState, name: &str, target_unit: Option<u16>) -> Vec<TraceHit> {
    state.players[0].hand.push(card(name));
    let caster_id = state.players[0].avatar_unit_id;
    act(
        state,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit,
        },
    )
}

struct Cohort {
    state: GameState,
    doomed: u16,
    survivor: u16,
    surface: u16,
    lost: [u16; 2],
    kept: [u16; 2],
}

fn cohort() -> Cohort {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        1,
        0,
        GameFormat::Constructed,
    );
    state.turn = 3;
    state.phase = Phase::Main;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let owner = u8::from(matches!(sq, 2 | 12 | 17));
        *site = Some(Site::played(card("Valley"), owner, sq as u8));
    }
    state.sites[0] = Some(Site::played(card("Kingdom of Agartha"), 0, 0));
    state.sites[8] = Some(Site::played(card("Floodplain"), 0, 8));
    state.gain_mana(0, 24);
    let caster = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[caster].sq = 7;
    let doomed = summon_token_at(&mut state, "Mountain Giant", 0, 6, Region::Surface).unwrap();
    let survivor = summon_token_at(&mut state, "Mountain Giant", 0, 6, Region::Surface).unwrap();
    let surface = summon_token_at(&mut state, "Field Laborers", 1, 7, Region::Surface).unwrap();
    let lost = [
        equip(&mut state, "Bull Whip", doomed, 7),
        equip(&mut state, "Fail-not Bow", doomed, 11),
    ];
    let kept = [
        equip(&mut state, "All-terrain Vestments", survivor, 7),
        equip(&mut state, "Poisonous Dagger", survivor, 11),
    ];
    for giant in [doomed, survivor] {
        magic(&mut state, "Bury", Some(giant));
        assert_eq!(unit(&state, giant).region, Region::Underground);
    }
    assert!(
        !state
            .unit_keywords(unit(&state, doomed))
            .has(Keywords::SUBMERGE)
    );
    assert!(
        state
            .unit_keywords(unit(&state, survivor))
            .has(Keywords::SUBMERGE)
    );
    Cohort {
        state,
        doomed,
        survivor,
        surface,
        lost,
        kept,
    }
}

fn verify_flooded(cohort: &Cohort) {
    let Cohort {
        state,
        doomed,
        survivor,
        surface,
        lost,
        kept,
    } = cohort;
    assert!(state.unit_index(*doomed).is_none());
    assert_eq!(
        state.players[0]
            .cemetery
            .iter()
            .filter(|&&id| id == card("Mountain Giant"))
            .count(),
        1
    );
    assert!(!state.players[0].banished.contains(&card("Mountain Giant")));
    assert_eq!(
        (unit(state, *survivor).sq, unit(state, *survivor).region),
        (6, Region::Underground)
    );
    assert_eq!(
        locations(state, unit(state, *survivor)).collect::<Vec<_>>(),
        [
            loc(6, Region::Underground),
            loc(7, Region::Underwater),
            loc(11, Region::Underground),
            loc(12, Region::Underground)
        ],
    );
    assert_eq!(
        (unit(state, *surface).sq, unit(state, *surface).region),
        (7, Region::Surface)
    );
    for (pair, bearer) in [(lost, None), (kept, Some(*survivor))] {
        for (id, expected) in pair
            .iter()
            .zip([loc(7, Region::Underwater), loc(11, Region::Underground)])
        {
            let gear = state.artifacts.iter().find(|gear| gear.id == *id).unwrap();
            assert_eq!(
                (loc(gear.sq, gear.region), gear.carried_by),
                (expected, bearer)
            );
        }
    }
    assert!(validate_world(View::new(state)).is_ok());
}

#[test]
fn terraform_checks_subsurface_survival_at_a_non_anchor_portion_and_keeps_cargo_local() {
    let mut cohort = cohort();
    cohort.state.players[0].atlas.push(card("Pond"));
    let trace = magic(&mut cohort.state, "Terraform", None);
    assert_eq!(cohort.state.sites[7].unwrap().card, card("Pond"));
    assert_eq!(cohort.state.sites[6].unwrap().card, card("Valley"));
    assert!(cohort.state.players[0].banished.contains(&card("Valley")));
    assert!(
        cohort.state.players[0]
            .cemetery
            .contains(&card("Terraform"))
    );
    assert!(!trace.iter().any(|hit| matches!(
        hit.hook_kind,
        HookKind::MovementStep { .. } | HookKind::SiteEntry | HookKind::SiteMovement
    )));
    verify_flooded(&cohort);
}

#[test]
fn floodplain_checks_the_entire_buried_footprint_before_the_water_expires() {
    let mut cohort = cohort();
    act(
        &mut cohort.state,
        Action::ActivateSite { sq: 8, target: SiteTarget::Site(7) },
    );
    verify_flooded(&cohort);
    assert_eq!(cohort.state.sites[7].unwrap().card, card("Valley"));
    cohort.state.players[1].atlas.push(card("Valley"));
    act(&mut cohort.state, Action::EndTurn);
    assert!(cohort.state.unit_index(cohort.doomed).is_none());
    assert!(
        locations(&cohort.state, unit(&cohort.state, cohort.survivor))
            .all(|at| at.region == Region::Underground)
    );
    for item in &cohort.state.artifacts {
        assert_eq!(item.region, Region::Underground);
    }
}

// The Empyrean's text asks for a "nearby Angel or Ward". Kingdom of Agartha asks for its controller's affinity while
// the engine works out the terrain, so finding the Ward can't need the terrain.
#[test]
fn an_oversized_ward_near_the_empyrean_counts_for_kingdom_of_agartha() {
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(), deck()], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    for (sq, name) in [(0, "Kingdom of Agartha"), (1, "Valley"), (2, "Valley"), (8, "The Empyrean")] {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    let giant = summon_token_at(&mut state, "Mountain Giant", 0, 12, Region::Surface).unwrap();
    let slot = state.unit_index(giant).unwrap();
    let earth = state.thresholds_of(0).earth;
    state.units[slot].ward = true;
    assert_eq!(state.thresholds_of(0).earth, earth + 1);
    assert_eq!(state.terrain_masks().all_minions_burrow, earth + 1 >= 3);
    // Only parts in the void are near The Empyrean.
    for sq in [2, 3, 4, 7, 9, 12, 13, 14] {
        state.sites[sq] = None;
    }
    let without = state.thresholds_of(0);
    state.units[slot].ward = false;
    assert_eq!(state.thresholds_of(0).air, without.air);
}
