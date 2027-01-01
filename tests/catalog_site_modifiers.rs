use sorcery_engine::session::Player;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::SiteTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{deal_damage_to_unit_id, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, check_state_based, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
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

fn place_aura(state: &mut GameState, registry: &StaticScriptRegistry, name: &str, owner: u8, anchor_sq: u8) -> u16 {
    let prev_active = state.active_player;
    state.active_player = owner;
    state.gain_mana(owner, 20);
    let saved_hand = std::mem::take(&mut state.players[owner as usize].hand);
    state.players[owner as usize].hand = vec![card(name)];
    act(
        state,
        registry,
        owner,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq,
        },
    );
    state.players[owner as usize].hand = saved_hand;
    state.active_player = prev_active;
    state.auras.last().unwrap().id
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
fn temporary_deaths_door_preserves_life_and_expires_only_above_zero() {
    let registry = StaticScriptRegistry::build();
    for amount in [3, 20] {
        let mut state = realm();
        let id = state.players[0].avatar_unit_id;
        play_site(&mut state, &registry, 0, "Orpheus' Crossing", 2);
        let avatar = state.avatar_of(0).unwrap();
        assert_eq!((avatar.deaths_door, avatar.life, avatar.door_turn), (true, 20, state.turn));
        deal_damage_to_unit_id(&mut state, id, amount);
        assert_eq!(state.avatar_of(0).unwrap().life, 20 - amount);
        assert_eq!(state.phase, Phase::Main);
        pass_to_player_main(&mut state, &registry);
        assert!(state.avatar_of(0).unwrap().deaths_door);
        let mut exposed = state.clone();
        deal_damage_to_unit_id(&mut exposed, id, 1);
        assert_eq!(exposed.winner, Some(1));
        pass_to_player_main(&mut state, &registry);
        assert_eq!(state.avatar_of(0).unwrap().deaths_door, amount == 20);
        assert_eq!(state.avatar_of(0).unwrap().life, 20 - amount);
    }
}

#[test]
fn temporary_deaths_door_does_not_refresh_an_earlier_arrival() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let id = state.players[0].avatar_unit_id;
    deal_damage_to_unit_id(&mut state, id, 20);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    play_site(&mut state, &registry, 0, "Orpheus' Crossing", 2);
    deal_damage_to_unit_id(&mut state, id, 1);
    assert_eq!(state.winner, Some(1));
}

#[test]
fn thankless_squire_triple_lance_and_saint_of_redemption_enters_tapped() {
    let mut state = realm();
    let squire = summon_token_at(&mut state, "Thankless Squire", 0, 2, Region::Surface).unwrap();
    let lances = state
        .artifacts
        .iter()
        .filter(|a| a.carried_by == Some(squire) && a.card.def().name == "Lance")
        .count();
    assert_eq!(lances, 3);

    // Saint of Redemption causes minions to enter the realm tapped.
    let saint = summon_token_at(&mut state, "Saint of Redemption", 0, 3, Region::Surface).unwrap();
    let saint_unit = state.units[state.unit_index(saint).unwrap()];
    // FAQ, Saint of Redemption (October 12, 2026): it enters tapped as well.
    assert!(saint_unit.tapped);

    let bear = summon_token_at(&mut state, "Brown Bears", 1, 12, Region::Surface).unwrap();
    let bear_unit = state.units[state.unit_index(bear).unwrap()];
    assert!(bear_unit.tapped);
}

#[test]
fn joyous_garde_postern_gate_and_city_of_glass_souls_traitors() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();

    // Joyous Garde provides mana/threshold only in back row (row 0 for player 0: sq 0..5).
    state.sites[2] = Some(Site::played(card("Joyous Garde"), 0, 2));
    state.sites[7] = Some(Site::played(card("Joyous Garde"), 0, 7));
    assert_eq!(state.thresholds_of(0).air, 1);

    // Postern Gate enters under opponent's control.
    let p1_before = state.source_mana(1);
    play_site(&mut state, &registry, 0, "Postern Gate", 6);
    assert_eq!(state.sites[6].unwrap().controller, 1);
    assert_eq!(state.sites[6].unwrap().owner, 0);
    assert_eq!(state.source_mana(1), p1_before + 1);

    // City of Glass / City of Souls / City of Traitors provide 2 mana when threshold is met.
    state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    state.sites[1] = Some(Site::played(card("Active Volcano"), 0, 1));
    let base_mana = state.source_mana(0);
    state.sites[3] = Some(Site::played(card("City of Glass"), 0, 3));
    state.sites[4] = Some(Site::played(card("City of Souls"), 0, 4));
    state.sites[5] = Some(Site::played(card("City of Traitors"), 0, 5));
    // All 3 sites replaced 1-mana Valleys with 2-mana sites: +3 net mana.
    assert_eq!(state.source_mana(0), base_mana + 3);

    // City of Traitors lets opponent cast minions onto it.
    state.active_player = 1;
    state.gain_mana(1, 10);
    state.players[1].hand = vec![card("Brown Bears")];
    act(
        &mut state,
        &registry,
        1,
        Action::CastMinion {
            hand_idx: 0,
            sq: 5,
            region: Region::Surface,
        },
    );
    // City of Glass is destroyed when damaged (e.g. enemy minion strikes site).
    state.active_player = 1;
    let attacker = summon_token_at(&mut state, "Brown Bears", 1, 3, Region::Surface).unwrap();
    let att_idx = state.unit_index(attacker).unwrap();
    state.units[att_idx].entered_turn = 1;
    state.units[att_idx].tapped = false;
    act(
        &mut state,
        &registry,
        1,
        Action::AttackSite {
            attacker_id: attacker,
            sq: 3,
        },
    );
    assert!(state.sites[3].unwrap().is_rubble);
}

#[test]
fn bower_of_bliss_hellmouth_planar_gate_and_varmint_warrens() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Bower of Bliss"), 0, 2));
    state.sites[3] = Some(Site::played(card("Hellmouth"), 0, 3));
    state.sites[4] = Some(Site::played(card("Planar Gate"), 0, 4));
    state.sites[8] = Some(Site::played(card("Varmint Warrens"), 0, 8));

    let apprentice = summon_token_at(&mut state, "Apprentice Wizard", 0, 1, Region::Surface).unwrap();
    check_state_based(&mut state);
    let app_u = &state.units[state.unit_index(apprentice).unwrap()];
    assert!(app_u.silenced);

    let imp = summon_token_at(&mut state, "Pith Imp", 0, 3, Region::Surface).unwrap();
    assert!(state.unit_keywords(&state.units[state.unit_index(imp).unwrap()]).has(Keywords::BURROWING));

    let troll = summon_token_at(&mut state, "Bosk Troll", 0, 4, Region::Surface).unwrap();
    assert!(state.unit_keywords(&state.units[state.unit_index(troll).unwrap()]).has(Keywords::VOIDWALK));

    // Varmint Warrens prevents enemy targeting of Beasts here (including Mortal turned Beast by Bower of Bliss).
    let bear = summon_token_at(&mut state, "Brown Bears", 0, 8, Region::Surface).unwrap();
    let enemy_caster = summon_token_at(&mut state, "Apprentice Wizard", 1, 13, Region::Surface).unwrap();
    let registry = StaticScriptRegistry::build();
    state.active_player = 1;
    state.gain_mana(1, 10);
    state.sites[10] = Some(Site::played(card("Spire"), 1, 10));
    state.sites[11] = Some(Site::played(card("Spire"), 1, 11));
    state.players[1].hand = vec![card("Arc Lightning")];
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(!offers.iter().any(|a| matches!(a, Action::CastMagic { target_unit: Some(t), .. } if *t == bear)));
    let _ = enemy_caster;
}

#[test]
fn genesis_mana_towers_beacon_and_tadpole_pool() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();

    // Ghost Town: +1 mana (replacing Steppe keeps 1 site mana and adds +1 genesis = +1 net).
    let m0 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Ghost Town", 1);
    assert_eq!(state.available_mana(0), m0 + 1);

    // Dark Tower: +1 if only Dark Tower controlled
    let m1 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Dark Tower", 2);
    assert_eq!(state.available_mana(0), m1 + 1);
    let m2 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Dark Tower", 3);
    assert_eq!(state.available_mana(0), m2); // only site mana, not genesis

    // Gothic Tower & Lone Tower
    let m3 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Gothic Tower", 4);
    assert_eq!(state.available_mana(0), m3 + 1);
    let m4 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Lone Tower", 5);
    assert_eq!(state.available_mana(0), m4 + 1);

    // Beacon: +1 per nearby site with an enemy atop it (sq 6 is nearby sq 1 and sq 7).
    summon_token_at(&mut state, "Brown Bears", 1, 7, Region::Surface).unwrap();
    summon_token_at(&mut state, "Brown Bears", 1, 1, Region::Surface).unwrap();
    let m5 = state.available_mana(0);
    play_site(&mut state, &registry, 0, "Beacon", 6);
    assert_eq!(state.available_mana(0), m5 + 2); // +2 beacon (site mana unchanged)

    // Tadpole Pool: (W)(W)(W) -> summon 3 submerged Frogs
    state.sites[10] = Some(Site::played(card("Pond"), 0, 10));
    state.sites[11] = Some(Site::played(card("Pond"), 0, 11));
    state.sites[12] = Some(Site::played(card("Pond"), 0, 12));
    play_site(&mut state, &registry, 0, "Tadpole Pool", 9);
    let frogs = state
        .units
        .iter()
        .filter(|u| u.card.def().name == "Frog" && u.sq == 9 && u.region == Region::Underwater)
        .count();
    assert_eq!(frogs, 3);
}

#[test]
fn brook_marks_survive_while_onslaught_suppresses_the_held_disable() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 0, 12));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pristine Paradise"), 0, 2));
    let swans = summon_token_at(&mut state, "Swan Maidens", 0, 12, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);

    // Also check an ally whose controller changes after the first disable pass.
    let mut taken = state.clone();
    let avatar = taken.unit_index(taken.players[1].avatar_unit_id).unwrap();
    taken.units[avatar].sq = 13;
    pass_to_player_main(&mut taken, &registry);
    for sq in 14..19 {
        taken.sites[sq] = Some(Site::played(card("Pristine Paradise"), 1, sq as u8));
    }
    for (s, player) in [(&mut state, 0u8), (&mut taken, 1)] {
        s.gain_mana(player, 15);
        let caster_id = s.players[player as usize].avatar_unit_id;
        for (name, target_unit) in [
            ("Mesmerism", Some(swans)),
            ("Onslaught", None),
            ("Fade", Some(swans)),
        ] {
            if player == 0 && name == "Mesmerism" {
                continue;
            }
            s.players[player as usize].hand = vec![card(name)];
            act(
                s,
                &registry,
                player,
                Action::CastMagic {
                    hand_idx: 0,
                    caster_id,
                    target_sq: None,
                    target_unit,
                },
            );
        }
        sorcery_engine::effects::grant_ward(s, swans);
        check_state_based(s);
        let unit = &s.units[s.unit_index(swans).unwrap()];
        assert!(!unit.is_disabled());
        assert_eq!((unit.stealth, unit.ward), (true, true), "player {player}");
    }

    pass_to_player_main(&mut state, &registry);
    let unit = &state.units[state.unit_index(swans).unwrap()];
    assert!(unit.is_disabled());
    assert!(!unit.stealth && !unit.ward);
}

#[test]
fn brook_animated_ice_age_resumes_with_highgate_guide_after_expiry() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    for sq in 15..19 {
        state.sites[sq] = Some(Site::played(card("Pristine Paradise"), 1, sq as u8));
    }
    let aura = place_aura(&mut state, &registry, "Man-made Ice Age", 1, 6);
    let caster_id = state.players[1].avatar_unit_id;
    let index = state.unit_index(caster_id).unwrap();
    state.units[index].card = card("Enchantress");
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);

    state.players[1].hand = vec![card("Highgate Guide")];
    act(
        &mut state,
        &registry,
        1,
        Action::CastMinion {
            hand_idx: 0,
            sq: 13,
            region: Region::Surface,
        },
    );
    act(
        &mut state,
        &registry,
        1,
        Action::AnimateAura {
            aura_id: Some(aura),
        },
    );
    assert!(!state.units[state.unit_index(aura).unwrap()].is_disabled());
    check_state_based(&mut state);
    pass_to_player_main(&mut state, &registry);
    // A fresh arrival off Permafrost can only be disabled by Ice Age.
    let victim = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    check_state_based(&mut state);
    assert!(
        state
            .auras
            .iter()
            .any(|a| a.id == aura && a.animation.is_some())
    );
    assert!(state.units[state.unit_index(victim).unwrap()].is_disabled());
}

#[test]
fn permafrost_keeps_babbling_brook_disable_until_departure() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    let held = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    let free = summon_token_at(&mut state, "Swan Maidens", 1, 7, Region::Surface).unwrap();
    let disabled = |s: &GameState, id| s.units[s.unit_index(id).unwrap()].is_disabled();

    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    assert!(disabled(&state, held) && disabled(&state, free));
    pass_to_player_main(&mut state, &registry);
    assert!(disabled(&state, held) && disabled(&state, free));
    pass_to_player_main(&mut state, &registry);
    assert!(!disabled(&state, free));
    assert!(disabled(&state, held));

    sorcery_engine::effects::move_unit_to(&mut state, held, 13, Region::Surface);
    check_state_based(&mut state);
    assert!(!disabled(&state, held));
}

#[test]
fn tabula_rasa_suppresses_brooks_disable_on_permafrost_until_detached() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    let swans = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    let disabled = |s: &GameState| s.units[s.unit_index(swans).unwrap()].is_disabled();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    assert!(disabled(&state));
    state.gain_mana(0, 2);
    state.players[0].hand = vec![card("Tabula Rasa")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: swans,
        },
    );
    assert!(state.units[state.unit_index(swans).unwrap()].silenced);
    assert!(!disabled(&state));
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(!disabled(&state));
    state.artifacts.clear();
    check_state_based(&mut state);
    assert!(disabled(&state));
}

#[test]
fn key_to_the_city_suppresses_a_held_brook_disable() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    let swans = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    let index = state.unit_index(swans).unwrap();
    assert!(state.units[index].is_disabled());
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Key to the City"),
        owner: 1,
        controller: 1,
        sq: 12,
        region: Region::Surface,
        carried_by: Some(swans),
        tapped: false,
        facing: 0,
    });
    check_state_based(&mut state);
    assert!(!state.units[index].is_disabled());
    state.artifacts.clear();
    check_state_based(&mut state);
    assert!(state.units[index].is_disabled());
}

#[test]
fn shapeshift_rechecks_site_protection_after_brook_expires() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in [1, 2, 3, 4, 5] {
        state.sites[sq] = None;
    }
    state.sites[12] = Some(Site::played(card("Permafrost"), 0, 12));
    let swans = summon_token_at(&mut state, "Swan Maidens", 0, 12, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    for (name, disabled) in [
        ("Yog-Sothoth", false),
        ("Monks of Kobalsa", false),
        ("Arctic Fox", false),
        ("Gossamer Ghost", false),
        ("Bosk Troll", true),
    ] {
        let mut state = state.clone();
        state.gain_mana(0, 4);
        state.players[0].hand = vec![card("Shapeshift")];
        let form = card(name);
        state.players[0].spellbook.push(form);
        let caster_id = state.players[0].avatar_unit_id;
        act(
            &mut state,
            &registry,
            0,
            Action::CastMagic {
                hand_idx: 0,
                caster_id,
                target_sq: None,
                target_unit: None,
            },
        );
        act(
            &mut state,
            &registry,
            0,
            Action::ChooseGenesisTarget {
                id: Some(swans),
                at: None,
            },
        );
        act(
            &mut state,
            &registry,
            0,
            Action::ChooseCard { card: Some(form) },
        );
        let transformed = &state.units[state.unit_index(swans).unwrap()];
        assert_eq!(transformed.card, form);
        assert_eq!(transformed.is_disabled(), disabled, "{name}");
    }
}

#[test]
fn windblast_ends_brooks_disable_only_on_leaving_silenced_permafrost() {
    use sorcery_engine::engine::{CardinalDirection, CastSource, CastTarget, MovementTarget};

    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
    for sq in [12, 14] {
        state.sites[sq] = Some(Site::played(card("Permafrost"), 1, sq as u8));
    }
    let moved = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    let blocked = summon_token_at(&mut state, "Swan Maidens", 1, 14, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 8);
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    play_site(&mut state, &registry, 0, "Leadworks", 8);
    assert!(state.site_is_silenced(12) && state.site_is_silenced(14));
    let disabled = |s: &GameState, id| s.units[s.unit_index(id).unwrap()].is_disabled();
    assert!(disabled(&state, moved) && disabled(&state, blocked));
    let mut independent = state.clone();
    let index = independent.unit_index(moved).unwrap();
    independent.units[index].disabled = true;
    sorcery_engine::effects::move_unit_to(&mut independent, moved, 13, Region::Surface);
    check_state_based(&mut independent);
    assert!(independent.units[index].disabled);
    independent.units[index].disabled = false;
    assert!(!disabled(&independent, moved));

    state.gain_mana(0, 2);
    state.players[0].hand = vec![card("Windblast")];
    let caster_id = state.players[0].avatar_unit_id;
    let index = state.unit_index(caster_id).unwrap();
    state.units[index].tapped = false;
    act(
        &mut state,
        &registry,
        0,
        Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id,
            target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
        },
    );
    assert_eq!(state.units[state.unit_index(moved).unwrap()].sq, 13);
    assert_eq!(state.units[state.unit_index(blocked).unwrap()].sq, 14);
    assert!(!disabled(&state, moved));
    assert!(disabled(&state, blocked));
    sorcery_engine::effects::move_unit_to(&mut state, moved, 12, Region::Surface);
    check_state_based(&mut state);
    assert!(!disabled(&state, moved));
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(!disabled(&state, moved));
    assert!(disabled(&state, blocked));
}

#[test]
fn overlapping_brooks_on_silenced_permafrost_expire_by_controller() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    let swans = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);
    play_site(&mut state, &registry, 1, "Babbling Brook", 18);
    pass_to_player_main(&mut state, &registry);
    play_site(&mut state, &registry, 0, "Leadworks", 8);
    assert!(state.site_is_silenced(12));
    let late = summon_token_at(&mut state, "Swan Maidens", 0, 12, Region::Surface).unwrap();
    sorcery_engine::effects::move_unit_to(&mut state, swans, 13, Region::Surface);
    check_state_based(&mut state);
    let disabled = |s: &GameState, id| s.units[s.unit_index(id).unwrap()].is_disabled();
    assert!(disabled(&state, swans) && disabled(&state, late));
    pass_to_player_main(&mut state, &registry);
    assert!(!disabled(&state, swans) && !disabled(&state, late));
}

#[test]
fn permafrost_keeps_brooks_disable_when_atlas_wanderers_move_the_site() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    state.sites[13] = Some(Site::played(card("Valley"), 0, 13));
    let swans = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    assert!(state.units[state.unit_index(swans).unwrap()].is_disabled());

    state.gain_mana(0, 5);
    state.players[0].hand = vec![card("Atlas Wanderers")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 13,
            region: Region::Surface,
        },
    );
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseSiteGenesisTarget {
            source_sq: 13,
            target_sq: 12,
        },
    );
    assert_eq!(state.sites[13].unwrap().card, card("Permafrost"));
    let moved = &state.units[state.unit_index(swans).unwrap()];
    assert_eq!(moved.sq, 13);
    assert!(moved.is_disabled());
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(state.units[state.unit_index(swans).unwrap()].is_disabled());
    sorcery_engine::effects::move_unit_to(&mut state, swans, 14, Region::Surface);
    check_state_based(&mut state);
    assert!(!state.units[state.unit_index(swans).unwrap()].is_disabled());
}

#[test]
fn permafrost_holds_late_arrivals_but_does_not_extend_babbling_brooks_area() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[12] = Some(Site::played(card("Permafrost"), 1, 12));
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    pass_to_player_main(&mut state, &registry);
    let swans = summon_token_at(&mut state, "Swan Maidens", 1, 12, Region::Surface).unwrap();
    check_state_based(&mut state);
    assert!(state.units[state.unit_index(swans).unwrap()].is_disabled());
    pass_to_player_main(&mut state, &registry);

    let cat = summon_token_at(&mut state, "Lugbog Cat", 0, 12, Region::Surface).unwrap();
    check_state_based(&mut state);
    assert!(!state.units[state.unit_index(cat).unwrap()].is_disabled());
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    act(
        &mut state,
        &registry,
        0,
        Action::AttackUnit {
            attacker_id: cat,
            target_id: swans,
        },
    );
    assert!(state.unit_index(swans).is_none());
    assert_eq!(state.units[state.unit_index(cat).unwrap()].damage, 0);
}

#[test]
fn genesis_auras_brook_hills_leadworks_quagmire_smoldering_spore_orpheus() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();

    let nearby_minion = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Babbling Brook", 6);
    assert!(state.units[state.unit_index(nearby_minion).unwrap()].is_disabled());

    play_site(&mut state, &registry, 0, "Silent Hills", 6);
    assert!(state.units[state.unit_index(nearby_minion).unwrap()].silenced);

    play_site(&mut state, &registry, 0, "Quagmire", 6);
    // Once Babbling Brook expires on p0's next turn, check Smoldering Hollow & Spore Spouts:
    play_site(&mut state, &registry, 0, "Smoldering Hollow", 6);
    deal_damage_to_unit_id(&mut state, nearby_minion, 1);
    assert_eq!(state.units[state.unit_index(nearby_minion).unwrap()].damage, 2); // 1 + 1 Smoldering Hollow

    // Spore Spouts lets p0 cast <=2 power minions to any site (e.g. opponent site 18).
    play_site(&mut state, &registry, 0, "Spore Spouts", 6);
    state.gain_mana(0, 10);
    state.sites[0] = Some(Site::played(card("Pristine Paradise"), 0, 0));
    state.players[0].hand = vec![card("Apprentice Wizard")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 18,
            region: Region::Surface,
        },
    );
    assert!(state.units.iter().any(|u| u.card.def().name == "Apprentice Wizard" && u.sq == 18));

    // Leadworks silences nearby sites until next turn.
    state.sites[7] = Some(Site::played(card("City of Glass"), 1, 7));
    play_site(&mut state, &registry, 0, "Leadworks", 6);
    assert!(state.site_is_silenced(7));

    // Orpheus' Crossing puts controller on Death's Door until next turn (outside Leadworks's nearby mask).
    play_site(&mut state, &registry, 0, "Orpheus' Crossing", 9);
    assert!(state.avatar_of(0).unwrap().deaths_door);

    // Pass full turn back to player 0: until-next-turn effects expire.
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    assert!(!state.site_is_silenced(7));
    assert!(!state.units[state.unit_index(nearby_minion).unwrap()].is_disabled());
}

#[test]
fn dark_alley_only_grants_stealth_to_its_first_entrant_even_after_an_exchange() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.gain_mana(0, 20);
    state.sites[6] = Some(Site::played(card("Dark Alley"), 0, 6));
    state.sites[6].as_mut().unwrap().entered_at = 42;
    state.players[0].hand = vec![
        card("Brown Bears"), card("Atlas Wanderers"), card("Brown Bears"), card("Brown Bears"),
    ];
    let cast = |sq| Action::CastMinion { hand_idx: 0, sq, region: Region::Surface };
    act(&mut state, &registry, 0, cast(6));
    act(&mut state, &registry, 0, cast(7));
    act(&mut state, &registry, 0, Action::ChooseSiteGenesisTarget {
        source_sq: 7, target_sq: 6,
    });
    let moved = state.sites[7].unwrap();
    assert_eq!(moved.card, card("Dark Alley"));
    assert_eq!(moved.entered_at, 42);
    act(&mut state, &registry, 0, cast(7));
    let bears = |sq| {
        state.units.iter().filter(|u| u.card == card("Brown Bears") && u.sq == sq)
            .map(|u| u.stealth).collect::<Vec<_>>()
    };
    assert_eq!(bears(7), [true, false]);

    // A fresh printing on the original square has its own first entry.
    play_site(&mut state, &registry, 0, "Dark Alley", 6);
    act(&mut state, &registry, 0, cast(6));
    assert!(state.units.iter().any(|u| u.card == card("Brown Bears") && u.sq == 6 && u.stealth));
}

#[test]
fn smoldering_hollow_raises_strikes_and_redirected_damage() {
    let registry = StaticScriptRegistry::build();
    let damage = |state: &GameState, id| state.units[state.unit_index(id).unwrap()].damage;
    let fight = |hollows: usize, name: &str| {
        let mut state = realm();
        let mine = summon_token_at(&mut state, name, 0, 7, Region::Surface).unwrap();
        let enemy = summon_token_at(&mut state, "Escyllion Cyclops", 1, 7, Region::Surface).unwrap();
        let index = state.unit_index(mine).unwrap();
        state.units[index].entered_turn = 1;
        for sq in [6, 8].into_iter().take(hollows) {
            play_site(&mut state, &registry, 0, "Smoldering Hollow", sq);
        }
        act(&mut state, &registry, 0, Action::AttackUnit { attacker_id: mine, target_id: enemy });
        damage(&state, enemy)
    };
    // "Damage dealt to nearby units is increased by 1 this turn." A strike deals damage.
    assert_eq!([0, 1, 2].map(|hollows| fight(hollows, "Foot Soldier")), [1, 2, 3]);
    // FAQ: an attack with a 0-power Frog deals 1 damage.
    assert_eq!([0, 1].map(|hollows| fight(hollows, "Frog")), [0, 1]);

    // FAQ: damage is raised before it's redirected, so only the first unit's place matters.
    for (victim_sq, gawain_sq, expected) in [(7, 8, 2), (8, 7, 1)] {
        let mut state = realm();
        let victim = summon_token_at(&mut state, "Bosk Troll", 0, victim_sq, Region::Surface).unwrap();
        let gawain = summon_token_at(&mut state, "Sir Gawain", 0, gawain_sq, Region::Surface).unwrap();
        play_site(&mut state, &registry, 0, "Smoldering Hollow", 6);
        let before = state.clone();
        deal_damage_to_unit_id(&mut state, victim, 1);
        assert_eq!((damage(&state, victim), damage(&state, gawain)), (0, expected), "victim at {victim_sq}");
        // A strike outside a fight, for 1 and for 0.
        for (name, expected) in [("Foot Soldier", expected), ("Frog", expected - 1)] {
            let mut struck = before.clone();
            let striker = summon_token_at(&mut struck, name, 0, victim_sq, Region::Surface).unwrap();
            sorcery_engine::engine::strike_unit(&mut struck, striker, victim);
            assert_eq!((damage(&struck, victim), damage(&struck, gawain)), (0, expected), "{name} at {victim_sq}");
        }
    }
}

/// Codex, Modifying Damage: the active player's changes come first. The Hollow lasts only for
/// its player's turn, so an opponent's artifact changes the raised strike.
#[test]
fn smoldering_hollow_raises_a_strike_before_an_opponents_artifact() {
    let registry = StaticScriptRegistry::build();
    for (striker, artifact, sq, carried, expected) in [
        ("Bosk Troll", "Golden Harp", 7, false, 2),
        ("Foot Soldier", "Mask of Mayhem", 7, false, 4),
        ("Foot Soldier", "Grim Guisarme", 7, true, 4),
        ("Frog", "Panpipes of Pnom", 7, false, 2),
    ] {
        let mut state = realm();
        let mine = summon_token_at(&mut state, striker, 0, 7, Region::Surface).unwrap();
        let enemy = summon_token_at(&mut state, "Escyllion Cyclops", 1, 7, Region::Surface).unwrap();
        play_site(&mut state, &registry, 0, "Smoldering Hollow", 6);
        let id = state.next_id;
        state.next_id += 1;
        state.artifacts.push(sorcery_engine::state::Artifact {
            id, card: card(artifact), owner: 1, controller: 1, sq, region: Region::Surface,
            carried_by: carried.then_some(enemy), tapped: false, facing: 0,
        });
        sorcery_engine::engine::strike_unit(&mut state, mine, enemy);
        assert_eq!(state.units[state.unit_index(enemy).unwrap()].damage, expected, "{artifact}");
    }
}

#[test]
fn roots_of_yggdrasil_dark_alley_and_old_mortimers_den() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();

    // Dark Alley grants Stealth to the first minion entering.
    state.sites[6] = Some(Site::played(card("Dark Alley"), 0, 6));
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Brown Bears")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 6,
            region: Region::Surface,
        },
    );
    assert!(state.units.iter().find(|u| u.sq == 6 && !u.is_avatar).unwrap().stealth);

    // Old Mortimer's Den kills entering minion, returns to hand, leaves Rubble.
    state.sites[7] = Some(Site::played(card("Old Mortimer's Den"), 0, 7));
    state.players[0].hand = vec![card("Brown Bears")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 7,
            region: Region::Surface,
        },
    );
    assert!(!state.units.iter().any(|u| u.sq == 7 && !u.is_avatar));
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(state.players[0].hand.contains(&card("Old Mortimer's Den")));

    // Roots of Yggdrasil destroys everything when destroyed (via Salt the Earth).
    state.sites[8] = Some(Site::played(card("Roots of Yggdrasil"), 0, 8));
    state.sites[9] = Some(Site::played(card("Bedrock"), 0, 9));
    state.active_player = 1;
    state.gain_mana(1, 20);
    state.sites[10] = Some(Site::played(card("Active Volcano"), 1, 10));
    state.sites[11] = Some(Site::played(card("Active Volcano"), 1, 11));
    state.sites[12] = Some(Site::played(card("Active Volcano"), 1, 12));
    state.players[1].hand = vec![card("Salt the Earth")];
    act(
        &mut state,
        &registry,
        1,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 8,
        },
    );
    check_state_based(&mut state);
    assert!(state.units.iter().all(|u| u.is_avatar));
    assert!(state.sites[9].is_some() && !state.sites[9].unwrap().is_rubble);
    assert!(state.sites[2].unwrap().is_rubble);
}

// The Roots answer their own destruction, so a warded minion that was destroyed by the same spell
// has already lost its Ward. A minion the spell passed over still has its Ward.
#[test]
fn roots_of_yggdrasil_follow_the_effect_that_destroyed_them() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Roots of Yggdrasil"), 0, 8));
    let unique = summon_token_at(&mut state, "Archangel Michael", 1, 12, Region::Surface).unwrap();
    let ordinary = summon_token_at(&mut state, "Order of the White Wing", 1, 13, Region::Surface).unwrap();
    while state.has_pending_response() {
        let chooser = state.action_player();
        let next = expand_actions_with(&state, chooser, &registry)[0];
        act(&mut state, &registry, chooser, next);
    }
    for id in [unique, ordinary] {
        let slot = state.unit_index(id).unwrap();
        state.units[slot].ward = true;
    }
    for (sq, name) in [(0, "Active Volcano"), (1, "Active Volcano"), (3, "Active Volcano")] {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Peasant Revolt")];
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, &registry, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    assert!(state.unit_index(unique).is_none());
    let slot = state.unit_index(ordinary).expect("its Ward protected it");
    assert!(!state.units[slot].ward);
}

#[test]
fn garden_of_eden_and_iceberg() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Garden of Eden"), 0, 2));

    // Pass to p1 so p1 draws 1 spell at start of turn, then another draw (Apprentice Wizard Genesis) is blocked.
    pass_to_player_main(&mut state, &registry);
    let hand_after_one = state.players[1].hand.len();
    state.gain_mana(1, 10);
    state.sites[10] = Some(Site::played(card("Spire"), 1, 10));
    state.players[1].hand.push(card("Apprentice Wizard"));
    let app_idx = state.players[1].hand.len() as u8 - 1;
    act(
        &mut state,
        &registry,
        1,
        Action::CastMinion {
            hand_idx: app_idx,
            sq: 10,
            region: Region::Surface,
        },
    );
    assert_eq!(state.players[1].hand.len(), hand_after_one);
}

// FAQ, Garden of Eden: a spell drawn by an Omphalos counts toward the 1 spell a player may draw.
#[test]
fn garden_of_eden_counts_the_spells_an_omphalos_draws() {
    let registry = StaticScriptRegistry::build();
    for (garden, held) in [(true, 0), (false, 1)] {
        let mut state = realm();
        if garden {
            state.sites[2] = Some(Site::played(card("Garden of Eden"), 0, 2));
        }
        let id = state.next_id;
        state.next_id += 1;
        state.artifacts.push(Artifact {
            id, card: card("Char Omphalos"), owner: 1, controller: 1, sq: 10, region: Region::Surface,
            carried_by: None, tapped: false, facing: 0,
        });
        pass_to_player_main(&mut state, &registry);
        let spells = state.players[1].spellbook.len();
        act(&mut state, &registry, 1, Action::EndTurn);
        assert_eq!(spells - state.players[1].spellbook.len(), held, "Garden of Eden: {garden}");
    }
}

#[test]
fn activated_sites_annual_fair_vesuvius_moloch_manor_baba_yaga_and_homecoming() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();

    // Annual Fair: (1) -> Gain (A)
    state.sites[2] = Some(Site::played(card("Annual Fair"), 0, 2));
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 2, target: SiteTarget::Element(sorcery_engine::cards::Element::Air) },
    );
    assert!(state.thresholds_of(0).air >= 1);
    // FAQ, Annual Fair: the player gains water affinity, but this isn't a water site.
    let water = state.thresholds_of(0).water;
    let gain = Action::ActivateSite { sq: 2, target: SiteTarget::Element(sorcery_engine::cards::Element::Water) };
    act(&mut state, &registry, 0, gain);
    assert_eq!(state.thresholds_of(0).water, water + 1);
    assert_eq!(state.terrain_masks().water & (1 << 2), 0);

    // Temple of Moloch: sacrifice minion here to gain (2)
    state.sites[3] = Some(Site::played(card("Temple of Moloch"), 0, 3));
    let bear = summon_token_at(&mut state, "Brown Bears", 0, 3, Region::Surface).unwrap();
    sorcery_engine::effects::grant_ward(&mut state, bear);
    let m_before = state.available_mana(0);
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 3, target: SiteTarget::Offering(bear) },
    );
    assert_eq!(state.available_mana(0), m_before + 2);
    assert!(state.unit_index(bear).is_none());

    // Homecoming: minion here has Tap -> Gain (1)
    place_aura(&mut state, &registry, "Homecoming", 0, 0);
    let bear2 = summon_token_at(&mut state, "Brown Bears", 0, 1, Region::Surface).unwrap();
    let slot = state.unit_index(bear2).unwrap();
    state.units[slot].entered_turn = 1;
    let m_h = state.available_mana(0);
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateAbility { source_id: bear2, ability: Activation::TapForMana },
    );
    assert_eq!(state.available_mana(0), m_h + 1);
    assert!(state.units[state.unit_index(bear2).unwrap()].tapped);

    // Baba Yaga's Hut: swap with empty site in back row
    state.sites[6] = Some(Site::played(card("Baba Yaga's Hut"), 0, 6));
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 6, target: SiteTarget::Site(4) },
    );
    assert_eq!(state.sites[4].unwrap().card.def().name, "Baba Yaga's Hut");

    // Vesuvius: (F)(F)(F), sacrifice -> 3 damage to nearby units
    state.sites[10] = Some(Site::played(card("Active Volcano"), 0, 10));
    state.sites[11] = Some(Site::played(card("Active Volcano"), 0, 11));
    state.sites[12] = Some(Site::played(card("Active Volcano"), 0, 12));
    state.sites[7] = Some(Site::played(card("Vesuvius"), 0, 7));
    let target = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    act(
        &mut state,
        &registry,
        0,
        Action::ActivateSite { sq: 7, target: SiteTarget::None },
    );
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(state.unit_index(target).is_none()); // Bosk Troll has 3 defence, killed by 3 damage
}

#[test]
fn auras_evil_presence_mariners_curse_rest_in_peace_salt_sow_mortal_soil() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pristine Paradise"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pristine Paradise"), 0, 2));
    state.sites[3] = Some(Site::played(card("Pristine Paradise"), 0, 3));

    // Salt the Earth destroys target site and blocks playing sites there.
    place_aura(&mut state, &registry, "Salt the Earth", 0, 8);
    assert!(state.sites[8].unwrap().is_rubble);
    assert_eq!(state.legal_site_mask(0) & (1 << 8), 0);

    // Sow the Earth plays top site to void square and doubles mana/threshold.
    state.sites[9] = None;
    state.players[0].atlas.push(card("Spire"));
    let air_before = state.thresholds_of(0).air;
    place_aura(&mut state, &registry, "Sow the Earth", 0, 9);
    assert_eq!(state.sites[9].unwrap().card.def().name, "Spire");
    assert_eq!(state.thresholds_of(0).air, air_before + 2);

    // Mariner's Curse submerges entering minion on water site and returns to hand.
    state.sites[10] = Some(Site::played(card("Pond"), 0, 10));
    place_aura(&mut state, &registry, "Mariner's Curse", 0, 10);
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Brown Bears")];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 10,
            region: Region::Surface,
        },
    );
    // Evil Presence lets you summon Spirits to affected sites, gives Charge, returns to hand.
    place_aura(&mut state, &registry, "Evil Presence", 0, 10);
    let spirit = card("Cloud Spirit");
    state.active_player = 0;
    state.gain_mana(0, 10);
    state.players[0].hand = vec![spirit];
    act(
        &mut state,
        &registry,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 15,
            region: Region::Surface,
        },
    );
    let spirit_u = state.units.iter().find(|u| u.card == spirit && u.sq == 15).unwrap();
    assert!(state.unit_keywords(spirit_u).has(Keywords::CHARGE));
    assert!(state.players[0].hand.contains(&card("Evil Presence")));

    // Rest in Peace burrows the Spirit. Cloud Spirit cannot survive underground.
    let id = spirit_u.id;
    place_aura(&mut state, &registry, "Rest in Peace", 0, 10);
    assert!(state.unit_index(id).is_none());
    assert!(state.players[0].cemetery.contains(&spirit));
}

#[test]
fn end_of_turn_auras_black_plague_great_famine_sun_and_wildfire() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Pristine Paradise"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pristine Paradise"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pristine Paradise"), 0, 2));
    state.sites[3] = Some(Site::played(card("Pristine Paradise"), 0, 3));

    // The Black Plague kills weakest minion on affected sites at end of turn.
    place_aura(&mut state, &registry, "The Black Plague", 0, 10);
    let weak = summon_token_at(&mut state, "Apprentice Wizard", 1, 10, Region::Surface).unwrap();
    let strong = summon_token_at(&mut state, "Brown Bears", 1, 11, Region::Surface).unwrap();
    act(&mut state, &registry, 0, Action::EndTurn);
    assert!(state.unit_index(weak).is_none());
    assert!(state.unit_index(strong).is_some());

    // The Great Famine kills strongest minion; None Survive the Sun burns & moves West; Wildfire burns & moves.
    act(&mut state, &registry, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    state.sites[13] = Some(Site::played(card("Pristine Paradise"), 1, 13));
    state.sites[14] = Some(Site::played(card("Pristine Paradise"), 1, 14));
    state.sites[17] = Some(Site::played(card("Pristine Paradise"), 1, 17));
    state.sites[18] = Some(Site::played(card("Pristine Paradise"), 1, 18));
    place_aura(&mut state, &registry, "The Great Famine", 1, 10);
    act(&mut state, &registry, 1, Action::EndTurn);
    assert!(state.unit_index(strong).is_none()); // killed by Great Famine

    // None Survive the Sun burns & moves West; Wildfire burns & moves.
    let mut state2 = realm();
    for sq in 10..15u8 {
        state2.sites[sq as usize] = Some(Site::played(card("Pristine Paradise"), 1, sq));
    }
    place_aura(&mut state2, &registry, "None Survive the Sun", 1, 11);
    let other = summon_token_at(&mut state2, "Apprentice Wizard", 0, 4, Region::Surface).unwrap();
    let initial = state2.auras[0].sq_mask;
    state2.active_player = 1;
    act(&mut state2, &registry, 1, Action::EndTurn);
    assert_eq!(state2.auras[0].sq_mask, initial >> 1);
    assert!(state2.unit_index(other).is_none()); // killed by 1 damage from None Survive the Sun

    let mut state3 = realm();
    for sq in 10..15u8 {
        state3.sites[sq as usize] = Some(Site::played(card("Pristine Paradise"), 1, sq));
    }
    let caster = state3.unit_index(state3.players[1].avatar_unit_id).unwrap();
    state3.units[caster].sq = 18;
    place_aura(&mut state3, &registry, "Wildfire", 1, 12);
    let wf_target = summon_token_at(&mut state3, "Apprentice Wizard", 0, 12, Region::Surface).unwrap();
    state3.active_player = 1;
    for player in &mut state3.players {
        player.spellbook.extend([card("Bosk Troll"); 12]);
    }
    // Wildfire can only choose adjacent locations in its current region.
    let mut coast = state3.clone();
    coast.sites[7] = None;
    coast.sites[12] = Some(Site::played(card("Valley"), 1, 12));
    let buried = summon_token_at(&mut coast, "Cave Trolls", 1, 12, Region::Underground).unwrap();
    act(&mut coast, &registry, 1, Action::EndTurn);
    assert_eq!(coast.units[coast.unit_index(buried).unwrap()].damage, 0);
    let expected = [11, 13, 17].map(|sq| Action::ChooseStep {
        dest: Some(sorcery_engine::grid::Loc { sq, region: Region::Surface }),
    });
    assert_eq!(expand_actions_with(&coast, 1, &registry), expected);

    assert_eq!(coast.pending_choice_source(Player::P1, expected[0]), Some(card("Wildfire")));
    assert_eq!(coast.pending_choice_source(Player::P1, Action::ChooseStep { dest: None }), None);
    assert_eq!(coast.pending_choice_source(Player::P0, expected[0]), None);
    let mut expired = coast.clone();
    expired.auras.clear();
    assert_eq!(expired.pending_choice_source(Player::P1, expected[0]), None);
    coast.phase = Phase::Over;
    assert_eq!(coast.pending_choice_source(Player::P1, expected[0]), None);

    let mut visited = 0;
    for _ in 0..20 {
        let current = state3.auras[0].sq_mask;
        assert_eq!(current.count_ones(), 1);
        assert_eq!(current & visited, 0, "Wildfire revisited a square");
        visited |= current;
        let possible = sorcery_engine::grid::adjacent_mask(current.trailing_zeros() as u8, false)
            & !visited;
        let active = state3.active_player;
        act(&mut state3, &registry, active, Action::EndTurn);
        assert!(state3.unit_index(wf_target).is_none());
        if possible == 0 {
            assert!(state3.auras.is_empty());
            assert!(state3.players[1].cemetery.contains(&card("Wildfire")));
            break;
        }
        let offers = expand_actions_with(&state3, 1, &registry);
        assert!(expand_actions_with(&state3, 0, &registry).is_empty());
        let mut offered = 0;
        for action in &offers {
            let Action::ChooseStep { dest: Some(at) } = action else {
                panic!("mandatory step expected, got {action:?}");
            };
            assert_eq!(at.region, Region::Surface);
            offered |= 1 << at.sq;
        }
        assert_eq!(offered, possible);
        let before = format!("{state3:?}");
        for (who, action) in [
            (0, offers[0]),
            (1, Action::ChooseStep { dest: None }),
            (1, Action::ChooseStep { dest: Some(sorcery_engine::grid::Loc {
                sq: 12, region: Region::Surface,
            }) }),
        ] {
            assert!(state3.apply(Player::try_from(who).unwrap(), action).is_err());
            assert_eq!(format!("{state3:?}"), before);
        }
        let chosen = *offers.last().unwrap();
        act(&mut state3, &registry, 1, chosen);
        assert_eq!(state3.auras[0].sq_mask, 1 << (31 - possible.leading_zeros()));
        act(&mut state3, &registry, 1 - active, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
    assert!(state3.auras.is_empty());
}

#[test]
fn bog_targets_one_nearby_site_until_the_casters_next_turn() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Stream"), 1, 7));
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let other = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    play_site(&mut state, &registry, 0, "Bog", 6);
    let choose = |target_sq| Action::ChooseSiteGenesisTarget { source_sq: 6, target_sq };
    let offers = expand_actions_with(&state, 0, &registry);
    assert!(offers.contains(&choose(12)) && offers.contains(&choose(6)));
    assert!(!offers.contains(&choose(19)));
    assert!(apply_action_with::<true, _>(&mut state, 0, choose(19), &registry, &mut vec![]).is_err());
    assert_eq!(offers, expand_actions_with(&state, 0, &registry));
    let mut stale = state.clone();
    stale.sites[7] = None;
    assert!(apply_action_with::<true, _>(&mut stale, 0, choose(7), &registry, &mut vec![]).is_err());
    assert_eq!(offers, expand_actions_with(&stale, 0, &registry));
    act(&mut state, &registry, 0, choose(7));
    let immobile = |s: &GameState, id| s.unit_keywords(&s.units[s.unit_index(id).unwrap()]).has(Keywords::IMMOBILE);
    assert!(immobile(&state, ally) && immobile(&state, enemy));
    assert!(!immobile(&state, other));
    let mut submerged = state.clone();
    let i = submerged.unit_index(enemy).unwrap();
    submerged.units[i].region = Region::Underwater;
    assert!(!immobile(&submerged, enemy));
    pass_to_player_main(&mut state, &registry);
    assert!(immobile(&state, ally));
    pass_to_player_main(&mut state, &registry);
    assert!(!immobile(&state, enemy));
}

#[test]
fn site_activations_reject_malformed_sources_and_targets_before_commitment() {
    use sorcery_engine::cards::Element;
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Annual Fair"), 0, 2));
    state.sites[6] = Some(Site::played(card("Baba Yaga's Hut"), 0, 6));
    let before = state.available_mana(0);
    let gain = Action::ActivateSite { sq: 2, target: SiteTarget::Element(Element::Fire) };
    for invalid in [
        Action::ActivateSite { sq: 2, target: SiteTarget::None },
        Action::ActivateSite { sq: 2, target: SiteTarget::Unit(1) },
        Action::ActivateSite { sq: u8::MAX, target: SiteTarget::Element(Element::Fire) },
        Action::ActivateSite { sq: 6, target: SiteTarget::Site(u8::MAX) },
        Action::ActivateAbility {
            source_id: 1002,
            ability: Activation::Printed { slot: 2, target_sq: None, target_unit: None },
        },
    ] {
        assert!(apply_action_with::<true, _>(&mut state, 0, invalid, &registry, &mut Vec::new()).is_err());
        assert_eq!(state.available_mana(0), before);
        assert!(expand_actions_with(&state, 0, &registry).contains(&gain));
    }
    act(&mut state, &registry, 0, gain);
    assert_eq!(state.available_mana(0), before - 1);
    // Unlike once-per-turn sites, each activation costs one mana.
    assert!(expand_actions_with(&state, 0, &registry).contains(&gain));
    let fire = state.thresholds_of(0).fire;
    act(&mut state, &registry, 0, gain);
    assert_eq!(state.thresholds_of(0).fire, fire + 1);
    assert_eq!(state.available_mana(0), before - 2);
}

#[test]
fn site_damage_demands_a_dead_minion_from_the_auras_controlled_cemetery() {
    use sorcery_engine::engine::CemeteryCard;

    let registry = StaticScriptRegistry::build();
    for swapped in [false, true] {
        let mut state = realm();
        if swapped {
            state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 0, 2));
        }
        let owner = u8::from(!swapped);
        let aura = place_aura(&mut state, &registry, "Mortal Soil", 1, 10);
        let attack = |state: &mut GameState| {
            let id = summon_token_at(state, "Brown Bears", 0, 10, Region::Surface).unwrap();
            let slot = state.unit_index(id).unwrap();
            state.units[slot].entered_turn = 1;
            act(state, &registry, 0, Action::AttackSite { attacker_id: id, sq: 10 });
        };
        state.players[owner as usize].cemetery.extend(["Bosk Troll", "Blink", "Foot Soldier"].map(card));
        state.players[1 - owner as usize].cemetery.push(card("Vile Imp"));
        let life = state.avatar_of(1).unwrap().life;
        attack(&mut state);
        let pick = |owner, index| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index }) };
        let offers = state.actions(Player::P1);
        assert!(offers.contains(&pick(owner, 0)) && offers.contains(&pick(owner, 2)), "{offers:?}");
        assert!(!offers.contains(&pick(owner, 1)) && !offers.contains(&pick(1 - owner, 0)));
        assert!(!offers.contains(&Action::ChooseCemeteryCard { card: None }));
        act(&mut state, &registry, 1, pick(owner, 0));
        assert_eq!(state.players[owner as usize].banished, [card("Bosk Troll")]);
        assert_eq!(state.avatar_of(1).unwrap().life, life);
        attack(&mut state);
        assert_eq!(state.players[owner as usize].banished, ["Bosk Troll", "Foot Soldier"].map(card));
        assert_eq!(state.avatar_of(1).unwrap().life, life);
        assert!(state.auras.iter().any(|a| a.id == aura));
        attack(&mut state);
        assert!(!state.auras.iter().any(|a| a.id == aura));
        assert_eq!(state.avatar_of(1).unwrap().life, life - 4);
        assert!(state.players[1].cemetery.contains(&card("Mortal Soil")));
    }
}

#[test]
fn an_occupied_site_with_empty_only_income_also_loses_its_threshold() {
    let mut s = realm();
    s.sites[7] = Some(Site::played(card("Pristine Paradise"), 0, 7));
    let mana = s.source_mana(0);
    let water = s.thresholds_of(0).water;
    let other = s.thresholds_of(1);
    let id = summon_token_at(&mut s, "Foot Soldier", 1, 7, Region::Surface).unwrap();
    assert_eq!(s.source_mana(0), mana - 1);
    assert_eq!(s.thresholds_of(0).water, water - 1);
    assert_eq!(s.thresholds_of(1), other);
    let index = s.unit_index(id).unwrap();
    s.units[index].sq = 8;
    assert_eq!(s.source_mana(0), mana);
    assert_eq!(s.thresholds_of(0).water, water);
}

#[test]
fn a_hostile_cast_destination_grants_stealth_only_to_cast_minions() {
    for controller in [0, 1] {
        let mut s = realm();
        s.sites[7] = Some(Site::played(card("City of Traitors"), controller, 7));
        s.sites[8] = Some(Site::played(card("Active Volcano"), controller, 8));
        s.players[0].hand = vec![card("Bosk Troll")];
        s.gain_mana(0, 5);
        let token = summon_token_at(&mut s, "Foot Soldier", 0, 7, Region::Surface).unwrap();
        s.apply(Player::P0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface }).unwrap();
        assert!(!s.units[s.unit_index(token).unwrap()].stealth);
        assert_eq!(s.units.iter().find(|u| u.card == card("Bosk Troll")).unwrap().stealth, controller == 1);
    }
}

#[test]
fn nearby_evil_can_be_cast_burrowed_but_ordinary_minions_cannot() {
    let mut s = realm();
    s.sites[7] = Some(Site::played(card("Hellmouth"), 0, 7));
    s.sites[4] = Some(Site::played(card("Windmill"), 0, 4));
    s.players[0].hand = vec![card("Ghoul"), card("Bosk Troll")];
    s.gain_mana(0, 5);
    let summon = |hand_idx, sq| Action::CastMinion { hand_idx, sq, region: Region::Underground };
    let offers = s.actions(Player::P0);
    assert!(offers.contains(&summon(0, 6)));
    assert!(!offers.contains(&summon(1, 6)));
    assert!(!offers.contains(&summon(0, 5)));
    s.apply(Player::P0, summon(0, 6)).unwrap();
    let u = s.units.iter().find(|u| u.card == card("Ghoul")).unwrap();
    assert_eq!(u.region, Region::Underground);
    assert!(s.unit_keywords(u).has(Keywords::BURROWING));
}

#[test]
fn blocked_water_transitions_still_allow_horizontal_steps_and_diving_further_away() {
    use sorcery_engine::grid::Loc;
    for (depth, other) in [(Region::Surface, Region::Underwater), (Region::Underwater, Region::Surface)] {
        let mut s = realm();
        s.sites[7] = Some(Site::played(card("Iceberg"), 1, 7));
        for sq in [5, 6, 11] {
            s.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
        }
        let id = summon_token_at(&mut s, "Shellycoat", 0, 6, depth).unwrap();
        let index = s.unit_index(id).unwrap();
        s.units[index].entered_turn = 0;
        let move_to = |sq, region| Action::MoveUnit { unit_id: id, dest: Loc { sq, region } };
        let offers = s.actions(Player::P0);
        assert!(offers.contains(&move_to(5, depth)));
        assert!(!offers.contains(&move_to(6, other)));
        let two = s.reachable_by(&s.units[index], s.terrain_masks(), 2);
        assert_eq!(two[other as usize] & (1 << 11), 0);
        assert_ne!(two[other as usize] & (1 << 5), 0);
        assert!(s.apply(Player::P0, move_to(6, other)).is_err());
    }
}

#[test]
fn a_hut_uses_its_activation_at_the_new_site_and_requires_a_completely_empty_back_row_site() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let hut = card("Baba Yaga's Hut");
    state.sites[6] = Some(Site::played(hut, 0, 6));
    state.sites[4] = Some(Site::played(card("Pond"), 1, 4));
    state.sites[3] = Some(Site::played(card("Rubble"), 0, 3));
    state.sites[3].as_mut().unwrap().is_rubble = true;
    let rider = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 1, Region::Surface, None);
    let id = state.alloc_id();
    state.auras.push(sorcery_engine::state::Aura {
        id, card: card("Salt the Earth"), owner: 0, controller: 0, sq_mask: 1 << 2,
        entered_turn: 1, entered_at: 1, animation: None, copied_from: None, mesmerism: None, border: None,
    });
    let swap = |sq, dest| Action::ActivateSite { sq, target: SiteTarget::Site(dest) };
    let choices = expand_actions_with(&state, 0, &registry);
    for sq in [0, 1, 2] {
        assert!(!choices.contains(&swap(6, sq)));
    }
    assert!(choices.contains(&swap(6, 3)));
    assert!(choices.contains(&swap(6, 4)));
    act(&mut state, &registry, 0, swap(6, 4));
    assert_eq!(state.sites[4].unwrap().card, hut);
    assert_eq!(state.sites[6].unwrap().controller, 1);
    assert_eq!(state.units[state.unit_index(rider).unwrap()].sq, 4);
    assert!(!expand_actions_with(&state, 0, &registry).contains(&swap(4, 3)));
    assert!(apply_action_with::<false, _>(&mut state, 0, swap(4, 3), &registry, &mut Vec::new()).is_err());
}

#[test]
fn vesuvius_sacrifices_even_a_warded_site_before_erupting() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Active Volcano"), 0, 6));
    state.sites[7] = Some(Site::played(card("Vesuvius"), 0, 7));
    state.sites[7].as_mut().unwrap().ward = true;
    let foe = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    act(&mut state, &registry, 0, Action::ActivateSite { sq: 7, target: SiteTarget::None });
    assert!(state.sites[7].unwrap().is_rubble);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Vesuvius")]);
    assert!(state.unit_index(foe).is_none());
}

#[test]
fn planar_gate_grants_voidwalk_for_the_crossing_until_the_minion_leaves_void() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[6] = Some(Site::played(card("Planar Gate"), 1, 6));
    state.sites[7] = None;
    let unit_id = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let slot = state.unit_index(unit_id).unwrap();
    state.units[slot].entered_turn = 1;
    let step = |sq, region| Action::MoveUnit { unit_id, dest: sorcery_engine::grid::Loc { sq, region } };
    act(&mut state, &registry, 0, step(7, Region::Void));
    let traveler = &state.units[state.unit_index(unit_id).expect("retains Voidwalk while crossing")];
    assert_eq!((traveler.sq, traveler.region), (7, Region::Void));
    assert!(state.unit_keywords(traveler).has(Keywords::VOIDWALK));
    pass_to_player_main(&mut state, &registry);
    pass_to_player_main(&mut state, &registry);
    act(&mut state, &registry, 0, step(8, Region::Surface));
    let traveler = &state.units[state.unit_index(unit_id).unwrap()];
    assert_eq!((traveler.sq, traveler.region), (8, Region::Surface));
    assert!(!state.unit_keywords(traveler).has(Keywords::VOIDWALK));
    assert!(state.players[0].banished.is_empty());
}

#[test]
fn sow_the_earth_doubles_lone_tower_genesis_and_abundance_income() {
    let registry = StaticScriptRegistry::build();
    for abundance in [false, true] {
        let mut state = realm();
        state.sites[7] = None;
        for sq in [1, 2] {
            state.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8));
        }
        if abundance {
            place_aura(&mut state, &registry, "Abundance", 0, 6);
        }
        state.players[0].atlas.push(card("Lone Tower"));
        state.players[0].hand = vec![card("Sow the Earth")];
        let mana = state.available_mana(0);
        let income = state.source_mana(0);
        let air = state.thresholds_of(0).air;
        act(&mut state, &registry, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
        assert_eq!(state.sites[7].unwrap().card, card("Lone Tower"));
        assert_eq!(state.thresholds_of(0).air, air + 2);
        let production = if abundance { 4 } else { 2 };
        assert_eq!(state.source_mana(0), income + production);
        assert_eq!(state.available_mana(0), mana - 4 + production + 2);
    }
}

#[test]
fn rest_in_peace_resolves_burial_and_deaths_before_the_next_action() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let spirit = summon_token_at(&mut state, "Cloud Spirit", 1, 7, Region::Surface).unwrap();
    let undead = summon_token_at(&mut state, "Barrow Wight", 0, 6, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 6, Region::Surface, Some(undead));
    let whip = state.artifacts[0].id;
    place_aura(&mut state, &registry, "Rest in Peace", 0, 6);
    assert!(state.unit_index(spirit).is_none());
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Cloud Spirit")]);
    assert_eq!(state.units[state.unit_index(undead).unwrap()].region, Region::Underground);
    let gear = state.artifacts.iter().find(|artifact| artifact.id == whip).unwrap();
    assert_eq!((gear.region, gear.carried_by), (Region::Underground, Some(undead)));
}

#[test]
fn plague_and_famine_let_the_controller_choose_only_minions_tied_at_the_extreme() {
    let registry = StaticScriptRegistry::build();
    for (name, other) in [("The Black Plague", "Brown Bears"), ("The Great Famine", "Apprentice Wizard")] {
        let mut state = realm();
        for sq in 0..4 {
            state.sites[sq] = Some(Site::played(card("Pristine Paradise"), 0, sq as u8));
        }
        let first = summon_token_at(&mut state, "Field Laborers", 0, 6, Region::Surface).unwrap();
        let second = summon_token_at(&mut state, "Barrow Wight", 1, 7, Region::Underground).unwrap();
        let third = summon_token_at(&mut state, other, 1, 12, Region::Surface).unwrap();
        let outside = summon_token_at(&mut state, "Field Laborers", 0, 8, Region::Surface).unwrap();
        let aura = place_aura(&mut state, &registry, name, 0, 6);
        let choose = |unit_id| Action::ChooseUnit { unit_id };
        act(&mut state, &registry, 0, Action::EndTurn);
        assert_eq!(state.action_player(), 0);
        assert_eq!(expand_actions_with(&state, 0, &registry), [choose(first), choose(second)]);
        assert!(expand_actions_with(&state, 1, &registry).is_empty());
        assert_eq!(state.pending_choice_source(Player::P0, choose(second)), Some(card(name)));
        assert_eq!(state.pending_choice_source(Player::P1, choose(second)), None);
        assert_eq!(state.pending_choice_source(Player::P0, choose(third)), None);
        assert!(apply_action_with::<true, _>(&mut state, 0, choose(outside), &registry, &mut Vec::new()).is_err());
        for selected in [second, first] {
            let mut branch = state.clone();
            act(&mut branch, &registry, 0, choose(selected));
            assert_eq!(branch.active_player, 1);
            for id in [first, second, third, outside] {
                assert_eq!(branch.unit_index(id).is_none(), id == selected);
            }
            assert_eq!(branch.auras[0].id, aura);
            assert_eq!(branch.pending_choice_source(Player::P0, choose(selected)), None);
        }
    }
}

#[test]
fn ward_preventing_a_plague_or_famine_death_dispels_the_aura_even_after_a_tie() {
    let registry = StaticScriptRegistry::build();
    for (name, tie) in [("The Black Plague", false), ("The Great Famine", true)] {
        let mut state = realm();
        for sq in 0..4 {
            state.sites[sq] = Some(Site::played(card("Pristine Paradise"), 0, sq as u8));
        }
        let protected = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
        sorcery_engine::effects::grant_ward(&mut state, protected);
        if tie {
            summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
        }
        place_aura(&mut state, &registry, name, 0, 6);
        act(&mut state, &registry, 0, Action::EndTurn);
        if tie {
            act(&mut state, &registry, 0, Action::ChooseUnit { unit_id: protected });
        }
        assert!(!state.units[state.unit_index(protected).unwrap()].ward);
        assert!(state.auras.is_empty());
        assert_eq!(state.players[0].cemetery.as_slice(), &[card(name)]);
        assert!(state.players[1].cemetery.is_empty());
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn wildfire_conjures_to_a_single_site_near_its_chosen_caster() {
    use sorcery_engine::engine::{CastSource, CastTarget};
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Active Volcano"), 0, 0));
    state.sites[5] = None;
    let wizard = summon_token_at(&mut state, "Apprentice Wizard", 0, 12, Region::Surface).unwrap();
    state.players[0].hand = vec![card("Wildfire")];
    let avatar = |anchor_sq| Action::CastAura { hand_idx: 0, anchor_sq };
    let from_wizard = |anchor_sq| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: wizard,
        target: CastTarget::Aura { anchor_sq },
    };
    let mut wrapped = state.clone();
    sorcery_engine::effects::conjure_artifact_for(&mut wrapped, "Magellan Globe", 0, 1, Region::Surface, None);
    let offers = expand_actions_with(&state, 0, &registry);
    for legal in [avatar(0), avatar(1), avatar(6), from_wizard(6), from_wizard(12), from_wizard(18)] {
        assert!(offers.contains(&legal), "missing {legal:?}");
    }
    for illegal in [avatar(5), avatar(12), avatar(19), from_wizard(0)] {
        assert!(!offers.contains(&illegal), "unexpected {illegal:?}");
        assert!(apply_action_with::<true, _>(&mut state, 0, illegal, &registry, &mut Vec::new()).is_err());
        assert_eq!(state.players[0].hand, [card("Wildfire")]);
        assert!(state.auras.is_empty());
    }
    act(&mut state, &registry, 0, from_wizard(18));
    assert_eq!(state.auras[0].sq_mask, 1 << 18);
    act(&mut wrapped, &registry, 0, avatar(19));
    assert_eq!(wrapped.auras[0].sq_mask, 1 << 19);
}

#[test]
fn sun_and_wildfire_wait_for_damage_prevention_before_moving() {
    use sorcery_engine::engine::DamagePrevention;
    let registry = StaticScriptRegistry::build();
    for name in ["None Survive the Sun", "Wildfire"] {
        let mut state = realm();
        for sq in 0..2 {
            state.sites[sq] = Some(Site::played(card("Active Volcano"), 0, sq as u8));
        }
        let turtle = summon_token_at(&mut state, "Tufted Turtles", 1, 6, Region::Surface).unwrap();
        sorcery_engine::effects::grant_ward(&mut state, turtle);
        let other = summon_token_at(&mut state, "Field Laborers", 0, 6, Region::Surface).unwrap();
        let aura = place_aura(&mut state, &registry, name, 0, 6);
        let mask = state.auras[0].sq_mask;
        act(&mut state, &registry, 0, Action::EndTurn);
        let ward = Action::ChooseDamagePrevention { unit_id: turtle, effect: DamagePrevention::Ward };
        assert!(expand_actions_with(&state, 1, &registry).contains(&ward));
        assert!(expand_actions_with(&state, 0, &registry).is_empty());
        assert_eq!(state.auras[0].sq_mask, mask);
        assert_eq!(state.units[state.unit_index(other).unwrap()].damage, 0);
        act(&mut state, &registry, 1, ward);
        let saved = &state.units[state.unit_index(turtle).unwrap()];
        assert!(!saved.ward);
        assert_eq!(saved.damage, 0);
        assert!(state.unit_index(other).is_none());
        if name == "Wildfire" {
            let dest = Some(sorcery_engine::grid::Loc { sq: 5, region: Region::Surface });
            act(&mut state, &registry, 0, Action::ChooseStep { dest });
        }
        assert_eq!((state.auras[0].id, state.auras[0].sq_mask), (aura, mask >> 1));
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn sun_wraps_westward_across_both_columns_while_magellan_globe_connects_edges() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in 0..2 {
        state.sites[sq] = Some(Site::played(card("Active Volcano"), 0, sq as u8));
    }
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Magellan Globe", 0, 1, Region::Surface, None);
    let id = place_aura(&mut state, &registry, "None Survive the Sun", 0, 5);
    let far = summon_token_at(&mut state, "Brown Bears", 1, 9, Region::Surface).unwrap();
    pass_to_player_main(&mut state, &registry);
    assert_eq!(state.auras.len(), 1);
    assert_eq!(state.auras[0].id, id);
    assert_eq!(state.auras[0].sq_mask, (1 << 9) | (1 << 5) | (1 << 14) | (1 << 10));
    assert!(state.unit_index(far).is_some());
    pass_to_player_main(&mut state, &registry);
    assert_eq!(state.auras[0].sq_mask, (1 << 8) | (1 << 9) | (1 << 13) | (1 << 14));
    assert!(state.unit_index(far).is_none());
}

// Mariner's Curse: "Whenever a minion enters an affected water site, submerge it and return
// Mariner's Curse to its owner's hand." A minion that swims in under water enters the site too.
#[test]
fn mariners_curse_returns_when_a_submerged_minion_enters() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    for sq in [6u8, 7] {
        state.sites[usize::from(sq)] = Some(Site::played(card("Pond"), 0, sq));
    }
    let aura = place_aura(&mut state, &registry, "Mariner's Curse", 0, 7);
    let unit_id = summon_token_at(&mut state, "Shellycoat", 0, 6, Region::Underwater).unwrap();
    let slot = state.unit_index(unit_id).unwrap();
    state.units[slot].entered_turn = 0;
    assert!(state.auras.iter().any(|a| a.id == aura));
    let dest = sorcery_engine::grid::Loc { sq: 7, region: Region::Underwater };
    act(&mut state, &registry, 0, Action::MoveUnit { unit_id, dest });
    let unit = &state.units[state.unit_index(unit_id).unwrap()];
    assert_eq!((unit.sq, unit.region), (7, Region::Underwater));
    assert!(!state.auras.iter().any(|a| a.id == aura));
    assert!(state.players[0].hand.contains(&card("Mariner's Curse")));
}

// "You may pay (1) to summon a Foot Soldier token here." The site Sow the Earth plays has its
// Genesis like any other, so its choice comes up and the game goes on afterwards.
#[test]
fn a_site_played_by_sow_the_earth_finishes_its_genesis() {
    let registry = StaticScriptRegistry::build();
    for pay in [true, false] {
        let mut state = realm();
        state.sites[7] = None;
        for sq in [1, 2] {
            state.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8));
        }
        state.players[0].atlas.push(card("Common Village"));
        state.gain_mana(0, 5);
        state.players[0].hand = vec![card("Sow the Earth")];
        act(&mut state, &registry, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
        let mana = state.available_mana(0);
        let region = pay.then_some(Region::Surface);
        act(&mut state, &registry, 0, Action::ChooseSiteGenesisToken { source_sq: 7, region });
        assert!(!state.has_pending_response());
        assert_eq!(state.available_mana(0), mana - u16::from(pay));
        let soldiers = state.units.iter().filter(|u| u.card == card("Foot Soldier") && u.sq == 7);
        assert_eq!(soldiers.count(), usize::from(pay));
    }
}

// Mirror Realm "enters the realm as a copy of another nearby site", also when Sow the Earth plays it.
#[test]
fn a_mirror_realm_played_by_sow_the_earth_copies_a_nearby_site() {
    let registry = StaticScriptRegistry::build();
    for sources in [vec![], vec![2], vec![2, 6]] {
        let mut state = realm();
        for sq in 0..20 {
            // Only the squares near 7 are void, so nothing else can be copied.
            let near = [1, 2, 3, 6, 7, 8, 11, 12, 13].contains(&sq);
            state.sites[sq] = (!near).then(|| Site::played(card("Valley"), 0, sq as u8));
        }
        for &sq in &sources {
            let name = if sq == 2 { "Common Village" } else { "Red Desert" };
            state.sites[sq as usize] = Some(Site::played(card(name), 1, sq));
        }
        state.players[0].atlas.push(card("Mirror Realm"));
        state.gain_mana(0, 9);
        state.players[0].hand = vec![card("Sow the Earth")];
        act(&mut state, &registry, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
        if sources.len() > 1 {
            let offered = sorcery_engine::actions::expand_actions_with(&state, 0, &registry);
            assert_eq!(offered, [6, 2].map(|sq| Action::ChooseSquare { sq: Some(sq) }).into_iter().rev().collect::<Vec<_>>());
            act(&mut state, &registry, 0, Action::ChooseSquare { sq: Some(2) });
        }
        if !sources.is_empty() {
            // The copy's Genesis happens too.
            act(&mut state, &registry, 0, Action::ChooseSiteGenesisToken { source_sq: 7, region: Some(Region::Surface) });
            assert!(state.units.iter().any(|u| u.card == card("Foot Soldier") && u.sq == 7));
        }
        assert!(!state.has_pending_response());
        let played = state.sites[7].expect("the site is played");
        let expected = if sources.is_empty() { "Mirror Realm" } else { "Common Village" };
        assert_eq!((played.card, played.controller), (card(expected), 0));
        assert!(!state.players[0].atlas.contains(&card("Mirror Realm")));
    }
}

// "Genesis → Gain (1)" and other Genesis abilities without a choice leave nothing pending either.
#[test]
fn sow_the_earth_leaves_nothing_pending_after_any_site() {
    let registry = StaticScriptRegistry::build();
    let mut stuck = vec![];
    for id in 0..sorcery_engine::generated_cards::CARD_COUNT as u16 {
        let def = CardId(id).def();
        if def.card_type != sorcery_engine::cards::CardType::Site {
            continue;
        }
        let mut state = realm();
        state.sites[7] = None;
        for sq in [1, 2] {
            state.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8));
        }
        state.players[0].atlas = vec![card("Stream"); 4].into();
        state.players[0].atlas.push(card(def.name));
        state.gain_mana(0, 5);
        state.players[0].hand = vec![card("Sow the Earth")];
        let cast = Action::CastAura { hand_idx: 0, anchor_sq: 7 };
        if !sorcery_engine::actions::expand_actions_with(&state, 0, &registry).contains(&cast) {
            continue;
        }
        act(&mut state, &registry, 0, cast);
        for _ in 0..12 {
            if !state.has_pending_response() {
                break;
            }
            let player = state.action_player();
            let offers = sorcery_engine::actions::expand_actions_with(&state, player, &registry);
            if offers.is_empty() || offers.contains(&Action::EndTurn) {
                break;
            }
            act(&mut state, &registry, player, *offers.last().unwrap());
        }
        if state.has_pending_response() {
            stuck.push(def.name);
        }
    }
    assert!(stuck.is_empty(), "{} stuck: {stuck:?}", stuck.len());
}

/// Player 1's Brown Bears strike `city`, which player 0 controls beside only `sites`.
fn struck_city(city: &str, sites: &str) -> GameState {
    struck_city_after(city, sites, |_| {})
}

fn struck_city_after(city: &str, sites: &str, prepare: impl Fn(&mut GameState)) -> GameState {
    struck_city_by("Brown Bears", city, sites, prepare)
}

fn struck_city_by(striker: &str, city: &str, sites: &str, prepare: impl Fn(&mut GameState)) -> GameState {
    let mut state = realm();
    let registry = StaticScriptRegistry::build();
    for sq in 0..10u8 {
        state.sites[sq as usize] = Some(Site::played(card(sites), 0, sq));
    }
    state.sites[3] = Some(Site::played(card(city), 0, 3));
    state.active_player = 1;
    let attacker = summon_token_at(&mut state, striker, 1, 3, Region::Surface).unwrap();
    let index = state.unit_index(attacker).unwrap();
    state.units[index].entered_turn = 1;
    state.units[index].tapped = false;
    prepare(&mut state);
    act(&mut state, &registry, 1, Action::AttackSite { attacker_id: attacker, sq: 3 });
    state
}

#[test]
fn city_of_glass_needs_air_to_be_destroyed_when_damaged() {
    assert!(struck_city("City of Glass", "Spire").sites[3].unwrap().is_rubble);
    let state = struck_city("City of Glass", "Valley");
    assert!(!state.sites[3].unwrap().is_rubble);
    assert!(state.avatar_of(0).unwrap().life < 20);
}

#[test]
fn city_of_souls_needs_earth_to_redirect_its_damage() {
    assert_eq!(struck_city("City of Souls", "Valley").avatar_of(0).unwrap().life, 20);
    assert!(struck_city("City of Souls", "Spire").avatar_of(0).unwrap().life < 20);
}

#[test]
fn whoever_damages_city_of_glass_is_responsible_for_its_destruction() {
    let oak = |player| {
        struck_city_after("City of Glass", "Spire", |state| {
            let id = summon_token_at(state, "Order of the Sacred Oak", player, 8, Region::Surface).unwrap();
            let index = state.unit_index(id).unwrap();
            state.units[index].tapped = true;
        })
    };
    // "Your opponent can't destroy nearby sites" stops the enemy's strike only.
    assert!(!oak(0).sites[3].unwrap().is_rubble);
    assert!(oak(1).sites[3].unwrap().is_rubble);

    let state = struck_city_after("City of Glass", "Spire", |state| {
        state.sites[2] = Some(Site::played(card("Vindictive Nation"), 0, 2));
    });
    assert!(state.sites[3].unwrap().is_rubble);
    assert_eq!(state.avatar_of(1).unwrap().life, 13);
}

#[test]
fn city_of_souls_can_redirect_to_a_unit_in_the_void() {
    let mut state = struck_city_after("City of Souls", "Valley", |state| {
        state.sites[12] = None;
        summon_token_at(state, "Hounds of Ondaros", 0, 12, Region::Void).unwrap();
    });
    let hounds = state.units.iter().find(|u| u.region == Region::Void).unwrap().id;
    act(&mut state, &StaticScriptRegistry::build(), 1, Action::ChooseEntity { entity_id: Some(hounds) });
    assert!(state.unit_index(hounds).is_none_or(|i| state.units[i].damage > 0));
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
}

// Codex, Kill Credit: a unit whose damage kills a minion killed it.
#[test]
fn a_kill_with_damage_redirected_by_city_of_souls_is_the_strikers() {
    let kill = |striker: &str| {
        let mut state = struck_city_by(striker, "City of Souls", "Valley", |state| {
            summon_token_at(state, "Raal Dromedary", 0, 8, Region::Surface).unwrap();
        });
        let id = state.units.iter().find(|u| u.card == card("Raal Dromedary")).unwrap().id;
        act(&mut state, &StaticScriptRegistry::build(), 1, Action::ChooseEntity { entity_id: Some(id) });
        assert!(state.unit_index(id).is_none(), "{striker}");
        state
    };
    let state = kill("Blunderbore");
    assert_eq!(state.unit_power(state.units.iter().find(|u| u.card == card("Blunderbore")).unwrap()), 6);
    let state = kill("Stygian Archers");
    assert!(state.units.iter().any(|u| u.card == card("Skeleton") && (u.controller, u.sq) == (1, 8)));
}

// Sea Raider FAQ: "As long as your attacking unit used the Move and Attack ability and then got kill credit,
// this ability is satisfied."
#[test]
fn a_kill_with_damage_redirected_by_city_of_souls_counts_as_attacks_and_kills() {
    for (owner, discards) in [(0, 1), (1, 0)] {
        let mut state = struck_city_by("Sea Raider", "City of Souls", "Valley", |state| {
            summon_token_at(state, "Raal Dromedary", owner, 8, Region::Surface).unwrap();
            state.players[0].spellbook = vec![card("Zap!"); 3].into();
            state.players[1].spellbook = vec![card("Zap!"); 3].into();
        });
        let id = state.units.iter().find(|u| u.card == card("Raal Dromedary")).unwrap().id;
        act(&mut state, &StaticScriptRegistry::build(), 1, Action::ChooseEntity { entity_id: Some(id) });
        assert!(state.unit_index(id).is_none());
        assert_eq!((state.players[0].spellbook.len(), state.players[1].spellbook.len()), (3 - discards, 3), "owner {owner}");
    }
}

// Tvinnax Berserker and Screaming Skull untap the attacker, and Battlemage draws, on the same terms as Sea Raider.
#[test]
fn a_redirected_attack_kill_untaps_or_draws() {
    let registry = StaticScriptRegistry::build();
    let redirect = |state: &mut GameState| {
        let id = state.units.iter().find(|u| u.card == card("Raal Dromedary")).unwrap().id;
        act(state, &registry, 1, Action::ChooseEntity { entity_id: Some(id) });
        id
    };
    for (striker, skull, owner, tapped) in [
        ("Tvinnax Berserker", false, 0, false),
        ("Tvinnax Berserker", false, 1, true),
        ("Amazon Warriors", false, 0, true),
        ("Amazon Warriors", true, 0, false),
        ("Amazon Warriors", true, 1, true),
    ] {
        let mut state = struck_city_by(striker, "City of Souls", "Valley", |state| {
            summon_token_at(state, "Raal Dromedary", owner, 17, Region::Surface).unwrap();
            if skull {
                let bearer = state.units.iter().find(|u| u.card == card(striker)).unwrap().id;
                let id = state.alloc_id();
                state.artifacts.push(Artifact {
                    id, card: card("Screaming Skull"), owner: 1, controller: 1, sq: 3, region: Region::Surface,
                    carried_by: Some(bearer), tapped: false, facing: 0,
                });
            }
        });
        let victim = redirect(&mut state);
        assert!(state.unit_index(victim).is_none());
        let unit = state.units.iter().find(|u| u.card == card(striker)).unwrap();
        assert_eq!(unit.tapped, tapped, "{striker}, skull {skull}, owner {owner}");
    }

    let mut state = realm();
    for sq in 0..10u8 {
        state.sites[sq as usize] = Some(Site::played(card("Valley"), 0, sq));
    }
    state.sites[3] = Some(Site::played(card("City of Souls"), 0, 3));
    state.active_player = 1;
    summon_token_at(&mut state, "Raal Dromedary", 0, 8, Region::Surface).unwrap();
    let mage = state.players[1].avatar_unit_id;
    let index = state.unit_index(mage).unwrap();
    (state.units[index].card, state.units[index].sq, state.units[index].tapped) = (card("Battlemage"), 3, false);
    act(&mut state, &registry, 1, Action::AttackSite { attacker_id: mage, sq: 3 });
    let victim_id = redirect(&mut state);
    let offers = expand_actions_with(&state, 1, &registry);
    let draw = Action::ChooseKillDraw { source_id: mage, victim_id, draw: true };
    assert!(offers.contains(&draw), "{offers:?}");
    act(&mut state, &registry, 1, draw);
    assert!(state.unit_index(victim_id).is_none());
}

#[test]
fn damage_redirected_by_city_of_souls_keeps_its_source() {
    let redirect = |striker: &str, victim: &str| {
        let mut state = struck_city_by(striker, "City of Souls", "Valley", |state| {
            summon_token_at(state, victim, 0, 8, Region::Surface).unwrap();
        });
        let id = state.units.iter().find(|u| u.card == card(victim)).unwrap().id;
        act(&mut state, &StaticScriptRegistry::build(), 1, Action::ChooseEntity { entity_id: Some(id) });
        state.unit_index(id).map(|i| state.units[i].damage)
    };
    // Lethal: 1 damage kills a minion with 5 defence.
    assert_eq!(redirect("Pit Vipers", "Amazon Warriors"), None);
    assert_eq!(redirect("Vile Imp", "Amazon Warriors"), Some(2));
    // "Can't be targeted or damaged by the Ordinary."
    assert_eq!(redirect("Pit Vipers", "Earl of the Ivory Towers"), Some(0));
}
