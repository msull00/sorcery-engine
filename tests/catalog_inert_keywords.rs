use sorcery_engine::engine::{CastSource, CastTarget, MovementTarget};
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, CardType, Keywords, Thresholds, card_by_name};
use sorcery_engine::effects::{HookKind, summon_token_at};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format};
use sorcery_engine::grid::{CardinalDirection, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![card("Valley"); 8],
        spellbook: vec![card("Zap!"); 8],
        collection: vec![],
    });
    let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    // Avalon provides (A)(E)(F)(W) and mana for everyone.
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.sites[3] = Some(Site::played(card("Valley"), 0, 3));
    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    state
}

fn spawn_carried_artifact(state: &mut GameState, name: &str, player: u8, sq: u8, carrier: u16) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: player,
        controller: player,
        sq,
        region: Region::Surface,
        carried_by: Some(carrier),
        tapped: false,
        facing: 0,
    });
    id
}

#[test]
fn keywords_only_card_defs_and_waterbound_match_printed_text() {
    let expected: &[(&str, u32, u8, u8)] = &[
        ("Band of Thieves", Keywords::STEALTH, 0, 0),
        ("Barging Barghest", Keywords::VOIDWALK | Keywords::EVIL, 1, 0),
        ("Blue Knight", Keywords::LANCE, 0, 0),
        ("Broomstick Witch", Keywords::AIRBORNE | Keywords::SPELLCASTER, 0, 0),
        ("Cemetery Rats", Keywords::BURROWING, 0, 0),
        ("Deep-Sea Mermaids", Keywords::SUBMERGE, 0, 0),
        ("Diluvian Kraken", Keywords::SUBMERGE | Keywords::EVIL, 0, 0),
        ("Gneissgnath Gnomes", Keywords::BURROWING, 0, 0),
        ("Cloud Spirit", Keywords::AIRBORNE, 2, 0),
        ("Croll Morlocks", Keywords::BURROWING | Keywords::VOIDWALK, 0, 0),
        ("Dead of Night Demon", Keywords::STEALTH | Keywords::EVIL, 0, 0),
        ("Dirium Fomorians", Keywords::BURROWING | Keywords::SUBMERGE, 0, 0),
        ("Frog", Keywords::SUBMERGE, 0, 0),
        ("Frog (Blue)", Keywords::SUBMERGE, 0, 0),
        ("Frog (Green)", Keywords::SUBMERGE, 0, 0),
        ("Frog (Red)", Keywords::SUBMERGE, 0, 0),
        ("Gibbous Nightgaunts", Keywords::AIRBORNE | Keywords::VOIDWALK | Keywords::EVIL, 0, 0),
        ("Gyre Hippogriffs", Keywords::AIRBORNE | Keywords::CHARGE, 0, 0),
        ("Lake Afanc", Keywords::LETHAL | Keywords::SUBMERGE, 0, 0),
        ("Midnight Rogue", Keywords::STEALTH, 0, 1),
        ("Muck Lampreys", Keywords::BURROWING | Keywords::SUBMERGE, 0, 0),
        ("Muirid Fomorians", Keywords::BURROWING | Keywords::SUBMERGE, 0, 0),
        ("Nommo Monitor", Keywords::SUBMERGE | Keywords::VOIDWALK | Keywords::EVIL, 0, 0),
        ("Palliburrie Bats", Keywords::AIRBORNE | Keywords::BURROWING, 0, 0),
        ("Pit Vipers", Keywords::BURROWING | Keywords::LETHAL, 0, 0),
        ("Porcupine Pufferfish", Keywords::LETHAL | Keywords::SUBMERGE, 0, 0),
        ("Purple Knight", Keywords::LANCE, 0, 0),
        ("Ravenous Werewolf", Keywords::CHARGE | Keywords::EVIL, 1, 0),
        ("Reckless Squire", Keywords::CHARGE | Keywords::LANCE, 0, 0),
        ("Sea Witch", Keywords::SPELLCASTER | Keywords::SUBMERGE, 0, 0),
        ("Shoggoth", Keywords::SUBMERGE | Keywords::VOIDWALK | Keywords::EVIL, 0, 0),
        ("Snallygaster", 0, 1, 0),
        ("Snapjaw Raptor", Keywords::CHARGE | Keywords::STEALTH, 0, 0),
        ("Swan Maidens", Keywords::AIRBORNE | Keywords::SUBMERGE, 0, 0),
        ("Thankless Squire", Keywords::LANCE | Keywords::IMMOBILE, 0, 0),
        ("Verdant Knight", Keywords::LANCE, 0, 0),
        ("Weightless Squire", Keywords::AIRBORNE | Keywords::LANCE, 0, 0),
        ("Yellow Knight", Keywords::LANCE, 0, 0),
    ];

    for &(name, kw, mov, rng) in expected {
        let def = card(name).def();
        assert_eq!(def.card_type, CardType::Minion, "{name} card_type");
        assert_eq!(def.keywords.0, kw, "{name} keywords");
        assert_eq!(def.movement, mov, "{name} movement");
        assert_eq!(def.ranged, rng, "{name} ranged");
    }

    // Verify Waterbound disables Salmon of Knowledge when not atop a water site.
    let mut state = realm();
    let salmon = summon_token_at(&mut state, "Salmon of Knowledge", 0, 3, Region::Surface).unwrap();
    let idx = state.unit_index(salmon).unwrap();
    assert!(state.units[idx].is_disabled());
}

#[test]
fn talamh_dreig_is_immune_to_forced_movement() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let dreig = summon_token_at(&mut state, "Talamh Dreig", 1, 7, Region::Surface).unwrap();
    let caster = summon_token_at(&mut state, "Apprentice Wizard", 0, 2, Region::Surface).unwrap();
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Windblast")];

    let cast = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: caster,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
    };
    apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
    let idx = state.unit_index(dreig).unwrap();
    assert_eq!(state.units[idx].sq, 7);
}

#[test]
fn ir_abundance_provides_extra_mana() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    // Use 4 Valleys in a 2x2 around anchor 2 (squares 2, 3, 7, 8) for predictable +1 each.
    state.sites[2] = Some(Site::played(card("Avalon"), 0, 2));
    state.sites[8] = Some(Site::played(card("Valley"), 0, 8));
    // Give P0 extra Avalon on 0 & 1 so water threshold >= 2.
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.gain_mana(0, 10);
    state.players[0].hand = vec![card("Abundance")];

    let before_cast = state.available_mana(0);
    let cast = Action::CastAura {
        hand_idx: 0,
        anchor_sq: 2,
    };
    apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
    // Cost 5, then Abundance adds +1 mana per affected controlled site (2, 3, 7, 8 -> +4).
    assert!(state.available_mana(0) > before_cast - 5);
}

#[test]
fn ir_elemental_cores_provide_mana_and_threshold() {
    for (name, expected_th) in [
        ("Amethyst Core", Thresholds { air: 1, earth: 0, fire: 0, water: 0 }),
        ("Aquamarine Core", Thresholds { air: 0, earth: 0, fire: 0, water: 1 }),
        ("Onyx Core", Thresholds { air: 0, earth: 1, fire: 0, water: 0 }),
        ("Ruby Core", Thresholds { air: 0, earth: 0, fire: 1, water: 0 }),
    ] {
        let mut state = realm();
        state.sites[2] = Some(Site::played(card("Steppe"), 0, 2));
        let base_mana = state.source_mana(0);
        let base_th = state.thresholds_of(0);
        let av = state.players[0].avatar_unit_id;
        spawn_carried_artifact(&mut state, name, 0, 2, av);
        assert_eq!(state.source_mana(0), base_mana + 1, "{name} mana");
        let th = state.thresholds_of(0);
        assert_eq!(th.air, base_th.air + expected_th.air, "{name} air");
        assert_eq!(th.earth, base_th.earth + expected_th.earth, "{name} earth");
        assert_eq!(th.fire, base_th.fire + expected_th.fire, "{name} fire");
        assert_eq!(th.water, base_th.water + expected_th.water, "{name} water");
    }
}

#[test]
fn ir_alvalinne_dryads_provide_one_mana() {
    let mut state = realm();
    let base = state.source_mana(0);
    summon_token_at(&mut state, "Älvalinne Dryads", 0, 2, Region::Surface).unwrap();
    assert_eq!(state.source_mana(0), base + 1);
}

#[test]
fn ir_begone_banishes_evil_minion_anywhere() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[19] = Some(Site::played(card("Valley"), 1, 19));
    let evil = summon_token_at(&mut state, "Greater Blood Demon", 1, 19, Region::Surface).unwrap();
    let non_evil = summon_token_at(&mut state, "Bosk Troll", 1, 19, Region::Surface).unwrap();
    let caster = state.players[0].avatar_unit_id;
    state.gain_mana(0, 3);
    state.players[0].hand = vec![card("Begone!")];

    let offers = expand_actions_with(&state, 0, &registry);
    let banish_evil = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(evil),
    };
    let banish_non_evil = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(non_evil),
    };
    assert!(offers.contains(&banish_evil));
    assert!(!offers.contains(&banish_non_evil));

    apply_action_with::<false, _>(&mut state, 0, banish_evil, &registry, &mut Vec::new()).unwrap();
    assert!(state.unit_index(evil).is_none());
    assert_eq!(state.players[1].banished, vec![card("Greater Blood Demon")]);
}

#[test]
fn begone_banishes_evil_that_cannot_be_targeted() {
    let registry = StaticScriptRegistry::build();
    for (name, stealth) in [("Failed Mutation", false), ("Greater Blood Demon", true)] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
        state.sites[19] = Some(Site::played(card("Valley"), 1, 19));
        let evil = summon_token_at(&mut state, name, 1, 19, Region::Surface).unwrap();
        let slot = state.unit_index(evil).unwrap();
        state.units[slot].stealth = stealth;
        let caster_id = state.players[0].avatar_unit_id;
        state.gain_mana(0, 3);
        state.players[0].hand = vec![card("Begone!")];
        let banish = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(evil) };
        assert!(expand_actions_with(&state, 0, &registry).contains(&banish), "{name}");
        apply_action_with::<false, _>(&mut state, 0, banish, &registry, &mut Vec::new()).unwrap();
        assert_eq!(state.players[1].banished, vec![card(name)]);
    }
}

#[test]
fn ir_chart_tithe_and_research_draw_cards() {
    let registry = StaticScriptRegistry::build();
    for (spell, is_atlas, count) in [
        ("Chart", true, 2),
        ("Tithe", true, 3),
        ("Research", false, 2),
    ] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
        let caster = state.players[0].avatar_unit_id;
        state.gain_mana(0, 5);
        state.players[0].hand = vec![card(spell)];
        let before_atlas = state.players[0].atlas.len();
        let before_spellbook = state.players[0].spellbook.len();

        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: None,
            target_unit: None,
        };
        apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
        assert_eq!(state.players[0].hand.len(), count, "{spell} hand len");
        if is_atlas {
            assert_eq!(state.players[0].atlas.len(), before_atlas - count, "{spell} atlas len");
        } else {
            assert_eq!(state.players[0].spellbook.len(), before_spellbook - count, "{spell} spellbook len");
        }
    }
}

#[test]
fn ir_grain_sparrow_airborne_and_genesis_life() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let av_idx = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av_idx].life = 15;
    state.gain_mana(0, 2);
    state.players[0].hand = vec![card("Grain Sparrow")];

    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 2,
        region: Region::Surface,
    };
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &registry, &mut trace).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, 17);
    assert!(card("Grain Sparrow").def().keywords.has(Keywords::AIRBORNE));
    assert!(trace.iter().any(|h| h.card == card("Grain Sparrow") && matches!(h.hook_kind, HookKind::Genesis)));
}

#[test]
fn ir_grandmaster_wizard_spellcaster_and_genesis_draw() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.gain_mana(0, 6);
    state.players[0].hand = vec![card("Grandmaster Wizard")];
    let before_sb = state.players[0].spellbook.len();

    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 2,
        region: Region::Surface,
    };
    apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.players[0].hand.len(), 3);
    assert_eq!(state.players[0].spellbook.len(), before_sb - 3);
    assert!(card("Grandmaster Wizard").def().keywords.has(Keywords::SPELLCASTER));
}

#[test]
fn ir_great_old_one_submerge_and_realm_flood() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
    state.sites[1] = Some(Site::played(card("Avalon"), 0, 1));
    state.gain_mana(0, 8);
    state.players[0].hand = vec![card("Great Old One")];

    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 2,
        region: Region::Surface,
    };
    apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.terrain_masks().water, 1 | 2 | 4 | 8 | 128);
    assert!(card("Great Old One").def().keywords.has(Keywords::SUBMERGE));
}

#[test]
fn ir_blood_demons_genesis_life_loss() {
    let registry = StaticScriptRegistry::build();
    for (name, cost, loss) in [
        ("Greater Blood Demon", 4, 4),
        ("Lesser Blood Demon", 3, 2),
    ] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Avalon"), 0, 0));
        let before = state.avatar_of(0).unwrap().life;
        state.gain_mana(0, cost);
        state.players[0].hand = vec![card(name)];

        let cast = Action::CastMinion {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        };
        apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();
        assert_eq!(state.avatar_of(0).unwrap().life, before - loss, "{name}");
    }
}

#[test]
fn ir_muddy_pigs_deathrite_heals_three() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let av_idx = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av_idx].life = 14;
    let pigs = summon_token_at(&mut state, "Muddy Pigs", 0, 2, Region::Surface).unwrap();
    state.sites[18] = Some(Site::played(card("Avalon"), 1, 18));
    state.sites[19] = Some(Site::played(card("Avalon"), 1, 19));
    let caster = summon_token_at(&mut state, "Apprentice Wizard", 1, 2, Region::Surface).unwrap();
    state.active_player = 1;
    state.gain_mana(1, 5);
    state.players[1].hand = vec![card("Arc Lightning")];

    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(pigs),
    };
    apply_action_with::<false, _>(&mut state, 1, cast, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, 17);
}

#[test]
fn ir_mazuj_ifrit_airborne_and_start_turn_life_loss() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    summon_token_at(&mut state, "Màzuj Ifrit", 1, 7, Region::Surface).unwrap();
    let before = state.avatar_of(1).unwrap().life;

    apply_action_with::<false, _>(&mut state, 0, Action::EndTurn, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.avatar_of(1).unwrap().life, before - 2);
    assert!(card("Màzuj Ifrit").def().keywords.has(Keywords::AIRBORNE));
}

#[test]
fn ir_orm_infestor_keywords_and_end_turn_site_damage_and_heal() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let av_idx = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av_idx].life = 18;
    let p1_before = state.avatar_of(1).unwrap().life;
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
    summon_token_at(&mut state, "Orm Infestor", 0, 7, Region::Surface).unwrap();

    apply_action_with::<false, _>(&mut state, 0, Action::EndTurn, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, 19);
    assert_eq!(state.avatar_of(1).unwrap().life, p1_before - 1);
    let kw = card("Orm Infestor").def().keywords;
    assert!(kw.has(Keywords::BURROWING) && kw.has(Keywords::SUBMERGE));
}
