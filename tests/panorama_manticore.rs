use sorcery_engine::engine::ResponseTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{HookKind, TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> (GameState, u16) {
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
        let controller = u8::from(matches!(sq, 12 | 13 | 14 | 19));
        let name = match sq {
            0 | 1 => "Spire",
            2 | 3 => "Forge",
            _ => "Valley",
        };
        *site = Some(Site::played(card(name), controller, sq as u8));
    }
    for (p, sq) in [(0, 6), (1, 14)] {
        let slot = state.unit_index(state.players[p].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
        state.units[slot].region = Region::Surface;
    }
    for seat in &mut state.players {
        seat.spellbook.extend([card("Toolbox"); 4]);
    }
    let manticore = unit(&mut state, "Panorama Manticore", 0, 6);
    let slot = state.unit_index(manticore).unwrap();
    state.units[slot].tapped = true;
    (state, manticore)
}

fn unit(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

#[track_caller]
fn play(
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

fn end_trigger(trace: &[TraceHit]) -> bool {
    trace
        .iter()
        .any(|hit| hit.card == card("Panorama Manticore") && hit.hook_kind == HookKind::EndOfTurn)
}

fn tapped(state: &GameState, id: u16) -> bool {
    state.units[state.unit_index(id).unwrap()].tapped
}

#[test]
fn mixed_fire_spells_site_play_and_refused_casts_do_not_untap_panorama_manticore() {
    let registry = StaticScriptRegistry::build();
    let (mut state, manticore) = realm();
    state.sites[4] = None;
    state.players[0].hand.extend([
        card("Spire"),
        card("Purple Knight"),
        card("Common Cottagers"),
    ]);
    play(
        &mut state,
        0,
        Action::AvatarPlaySite { hand_idx: 0, sq: 4 },
        &registry,
    );
    let refused = Action::CastMinion {
        hand_idx: 1,
        sq: 19,
        region: Region::Surface,
    };
    assert!(
        apply_action_with::<false, _>(&mut state, 0, refused, &registry, &mut Vec::new())
            .is_err()
    );
    play(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 7,
            region: Region::Surface,
        },
        &registry,
    );
    let trace = play(&mut state, 0, Action::EndTurn, &registry);
    assert!(!end_trigger(&trace));
    assert!(tapped(&state, manticore));
}

#[test]
fn another_units_non_fire_cast_survives_later_fire_casts_but_expires_each_turn() {
    let registry = StaticScriptRegistry::build();
    let (mut state, manticore) = realm();
    let mage = unit(&mut state, "Apprentice Wizard", 0, 6);
    state.players[0]
        .hand
        .extend([card("Common Cottagers"), card("Purple Knight")]);
    play(
        &mut state,
        0,
        Action::CastMinionWithCaster {
            hand_idx: 0,
            caster_id: mage,
            sq: 7,
            region: Region::Surface,
        },
        &registry,
    );
    play(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 7,
            region: Region::Surface,
        },
        &registry,
    );
    let trace = play(&mut state, 0, Action::EndTurn, &registry);
    assert!(end_trigger(&trace));
    assert!(!tapped(&state, manticore));

    let draw = Action::DrawChoice {
        deck: DeckChoice::Spellbook,
    };
    play(&mut state, 1, draw, &registry);
    play(&mut state, 1, Action::EndTurn, &registry);
    play(&mut state, 0, draw, &registry);
    play(
        &mut state,
        0,
        Action::MoveUnit {
            unit_id: manticore,
            dest: Loc {
                sq: 5,
                region: Region::Surface,
            },
        },
        &registry,
    );
    let trace = play(&mut state, 0, Action::EndTurn, &registry);
    assert!(!end_trigger(&trace));
    assert!(tapped(&state, manticore));
}

#[test]
fn non_fire_casts_from_an_omphalos_count_for_its_controller() {
    let registry = StaticScriptRegistry::build();
    let (mut state, manticore) = realm();
    let omphalos = state.alloc_id();
    state.artifacts.push(Artifact {
        id: omphalos,
        card: card("Char Omphalos"),
        owner: 0,
        controller: 0,
        sq: 7,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });
    state.players[0].hand.push(card("Fine Courser"));
    play(
        &mut state,
        0,
        Action::CastMinionWithCaster {
            hand_idx: 0,
            caster_id: omphalos,
            sq: 7,
            region: Region::Surface,
        },
        &registry,
    );
    play(&mut state, 0, Action::EndTurn, &registry);
    let trace = play(
        &mut state,
        0,
        Action::OrderEndTrigger {
            source_id: manticore,
        },
        &registry,
    );
    assert!(end_trigger(&trace));
    assert!(!tapped(&state, manticore));
}

#[test]
fn the_opponents_non_fire_combat_cast_does_not_untap_your_manticore() {
    let registry = StaticScriptRegistry::build();
    let (mut state, manticore) = realm();
    let attacker = unit(&mut state, "Hellhounds", 0, 12);
    let defender = unit(&mut state, "Common Cottagers", 1, 12);
    let caster = state.players[1].avatar_unit_id;
    state.players[1].hand.push(card("Valor"));
    play(
        &mut state,
        0,
        Action::AttackSite {
            attacker_id: attacker,
            sq: 12,
        },
        &registry,
    );
    let defense = Action::Defend {
        units: 1 << state.unit_index(defender).unwrap(),
    };
    play(&mut state, 1, defense, &registry);
    play(
        &mut state,
        1,
        Action::CastResponse { source: CastSource::Hand(0), caster_id: caster, target: ResponseTarget::Defender(defender) },
        &registry,
    );
    let trace = play(&mut state, 0, Action::EndTurn, &registry);
    assert!(!end_trigger(&trace));
    assert!(tapped(&state, manticore));
}

#[test]
fn rhitta_gawr_stops_panorama_manticore_and_lash_from_untapping_a_minion() {
    let registry = StaticScriptRegistry::build();
    for rhitta in [false, true] {
        let (mut state, manticore) = realm();
        if rhitta {
            unit(&mut state, "Rhitta Gawr of Snowdonia", 0, 8);
        }
        state.players[0].hand = vec![card("Common Cottagers")];
        let cottagers = Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface };
        play(&mut state, 0, cottagers, &registry);
        play(&mut state, 0, Action::EndTurn, &registry);
        assert_eq!(tapped(&state, manticore), rhitta, "end of turn, Rhitta Gawr: {rhitta}");

        let (mut state, manticore) = realm();
        if rhitta {
            unit(&mut state, "Rhitta Gawr of Snowdonia", 0, 8);
        }
        state.gain_mana(0, 3);
        state.players[0].hand = vec![card("Lash")];
        let caster_id = state.players[0].avatar_unit_id;
        play(
            &mut state,
            0,
            Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(manticore) },
            &registry,
        );
        assert_eq!(tapped(&state, manticore), rhitta, "Lash, Rhitta Gawr: {rhitta}");
    }
}
