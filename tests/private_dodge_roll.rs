use sorcery_engine::engine::CastSource;
use sorcery_engine::engine::ResponseTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::{observation::observe_for_policy};
use sorcery_engine::effects::{NoopRegistry, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};

const DRAW: Action = Action::DrawChoice {
    deck: DeckChoice::Spellbook,
};
const ROLL_AWAY: Action = Action::Evade {
    dest: Some(Loc {
        sq: 3,
        region: Region::Surface,
    }),
};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(first: u8) -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: Vec::new(),
        spellbook: Vec::new(),
        collection: Vec::new(),
    });
    let mut state =
        create_game_in_format(decks, 1, first, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let (name, player) = match sq {
            0 | 1 => ("Stream", 1),
            2 | 3 | 7 => ("Valley", 1),
            4..=6 => ("Active Volcano", 0),
            _ => ("Valley", 0),
        };
        *site = Some(Site::played(card(name), player, sq as u8));
    }
    state
}

fn act(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<true, _>(state, player, action, &NoopRegistry, &mut Vec::new())
}

fn attack(state: &mut GameState) -> u16 {
    let attacker = summon_token_at(state, "Captain Baldassare", 0, 2, Region::Surface).unwrap();
    let index = state.unit_index(attacker).unwrap();
    state.units[index].entered_turn = 1;
    let target = summon_token_at(state, "Foot Soldier", 1, 2, Region::Surface).unwrap();
    act(
        state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: target,
        },
    )
    .unwrap();
    target
}

fn response(caster_id: u16, slot: usize) -> Action {
    Action::CastResponse { source: CastSource::Private(slot), caster_id, target: ResponseTarget::AttackedAlly }
}

fn cast_omphalos(state: &mut GameState, player: u8, name: &str, sq: u8) -> u16 {
    state.players[player as usize].hand.push(card(name));
    act(
        state,
        player,
        Action::CastArtifact {
            hand_idx: 0,
            sq,
            region: Region::Surface,
        },
    )
    .unwrap();
    state.artifacts.last().unwrap().id
}

#[test]
fn morgana_uses_her_local_slot_under_new_control_and_the_spell_returns_to_its_owner() {
    let mut state = realm(0);
    let roll = card("Dodge Roll");
    let toolbox = card("Toolbox");
    let omphalos = cast_omphalos(&mut state, 0, "Algor Omphalos", 9);
    state.players[0].spellbook.push(roll);
    state.players[1].spellbook.extend([toolbox, toolbox]);
    act(&mut state, 0, Action::EndTurn).unwrap();
    act(&mut state, 1, DRAW).unwrap();
    act(&mut state, 1, Action::EndTurn).unwrap();
    state.players[0].spellbook.push(toolbox);
    act(&mut state, 0, DRAW).unwrap();
    state.players[0].hand.push(card("Morgana le Fay"));
    state.players[0]
        .spellbook
        .extend([toolbox, toolbox, toolbox, roll, toolbox]);
    act(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 1,
            sq: 8,
            region: Region::Surface,
        },
    )
    .unwrap();
    let morgana = state
        .units
        .iter()
        .find(|unit| unit.card == card("Morgana le Fay"))
        .unwrap()
        .id;
    let morgana_index = state.unit_index(morgana).unwrap();
    act(&mut state, 0, Action::OrderGenesis { unit_id: morgana }).unwrap();
    state.units[morgana_index].controller = 1;
    act(&mut state, 0, Action::EndTurn).unwrap();
    act(&mut state, 1, DRAW).unwrap();
    act(&mut state, 1, Action::EndTurn).unwrap();

    let private_roll = response(morgana, 1);
    assert!(act(&mut state, 0, private_roll).is_err());
    assert_eq!(state.phase, Phase::Start);
    act(&mut state, 0, DRAW).unwrap();
    let target = attack(&mut state);

    assert_eq!(state.private_spell_at(morgana, 1, 0), None);
    assert_eq!(state.private_spell_at(morgana, 1, 1), Some(roll));
    let defender = observe_for_policy(&state, 1u8.try_into().unwrap(), &NoopRegistry);
    assert!(defender.visible_choices.contains(&private_roll));
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 1, private_roll), Some(roll));
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 0, private_roll), None);
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 1, response(morgana, 99)), None);
    assert!(
        !observe_for_policy(&state, 0u8.try_into().unwrap(), &NoopRegistry)
            .visible_choices
            .contains(&private_roll)
    );
    assert!(act(&mut state, 1, response(morgana, 0)).is_err());
    assert_eq!(state.private_spell_at(omphalos, 0, 0), Some(roll));
    assert_eq!(
        act(&mut state, 1, response(omphalos, 0)),
        act(&mut state, 1, response(omphalos, 99)),
    );

    act(&mut state, 1, private_roll).unwrap();
    assert!(!state.players[0].cemetery.contains(&roll));
    assert_eq!(state.private_spell_at(morgana, 1, 1), Some(toolbox));
    assert_eq!(state.private_spell_at(morgana, 2, 1), None);
    act(&mut state, 1, ROLL_AWAY).unwrap();
    assert_eq!(state.units[state.unit_index(target).unwrap()].sq, 3);
    assert_eq!(state.players[0].cemetery.as_slice(), &[roll]);
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.players[1].hand.as_slice(), &[toolbox, toolbox]);
}

#[test]
fn only_water_omphaloi_offer_their_held_dodge_roll_and_threshold_still_applies() {
    for (name, water) in [
        ("Algor Omphalos", true),
        ("Dank Omphalos", true),
        ("Char Omphalos", false),
        ("Torrid Omphalos", false),
    ] {
        for enough_threshold in [true, false] {
            let mut state = realm(1);
            let roll = card("Dodge Roll");
            let caster = cast_omphalos(&mut state, 1, name, 1);
            state.players[1].spellbook.push(roll);
            state.players[0].spellbook.push(card("Toolbox"));
            act(&mut state, 1, Action::EndTurn).unwrap();
            act(&mut state, 0, DRAW).unwrap();
            assert_eq!(state.private_spell_at(caster, 0, 1), Some(roll));
            if !enough_threshold {
                state.sites[0] = Some(Site::played(card("Valley"), 1, 0));
            }
            let target = attack(&mut state);
            let cast = response(caster, 0);
            assert_eq!(
                expand_actions_with(&state, 1, &NoopRegistry).contains(&cast),
                water && enough_threshold
            );
            if water && enough_threshold {
                let geist =
                    summon_token_at(&mut state, "Sturmgeist", 0, 2, Region::Surface).unwrap();
                act(&mut state, 1, cast).unwrap();
                assert_eq!(state.units[state.unit_index(geist).unwrap()].sq, 2);
                act(&mut state, 1, ROLL_AWAY).unwrap();
                assert_eq!(state.units[state.unit_index(target).unwrap()].sq, 3);
                assert_eq!(state.private_spell_at(caster, 0, 1), None);
                assert_eq!(state.players[1].cemetery.as_slice(), &[roll]);
            } else {
                assert!(act(&mut state, 1, cast).is_err());
                assert_eq!(state.private_spell_at(caster, 0, 1), Some(roll));
                assert!(!state.players[1].cemetery.contains(&roll));
            }
        }
    }
}
