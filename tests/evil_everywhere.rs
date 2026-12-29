//! Corruptor adds Evil types to its player's cards everywhere, and the Saint of Redemption
//! removes Evil from every minion. Each card that asks for Evil has to follow both.
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, Activation, CastSource, CastTarget, DeckSpec, TopCast, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatar: &str) -> GameState {
    let deck = |name| DeckSpec { avatar: card(name), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(avatar), deck("Sorcerer")], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card(["Spire", "Valley", "Arid Desert", "Stream"][sq % 4]), 0, sq as u8));
    }
    state.gain_mana(0, 20);
    state
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    summon_token_at(state, name, player, sq, Region::Surface).unwrap()
}

fn offered(state: &GameState, action: Action) -> bool {
    expand_actions_with(state, 0, &StaticScriptRegistry::build()).contains(&action)
}

fn act(state: &mut GameState, action: Action) {
    apply_action_with::<false, _>(state, 0, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
}

#[test]
fn archangel_samael_counts_the_evil_that_corruptor_and_the_saint_leave() {
    for (avatar, saint, lost) in [("Sorcerer", false, 2), ("Corruptor", false, 4), ("Corruptor", true, 0)] {
        let mut state = realm(avatar);
        put(&mut state, "Skeleton", 0, 12);
        put(&mut state, "Foot Soldier", 0, 13);
        state.players[0].cemetery.extend(["Skeleton Mage", "Foot Soldier"].map(card));
        if saint {
            put(&mut state, "Saint of Redemption", 1, 18);
        }
        let before = state.avatar_of(0).unwrap().life;
        // Corruptor makes Samael himself a Demon too.
        state.players[0].hand.push(card("Archangel Samael"));
        act(&mut state, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
        let own = i16::from(avatar == "Corruptor" && !saint);
        assert_eq!(before - state.avatar_of(0).unwrap().life, lost + own, "{avatar} {saint}");
    }
}

#[test]
fn willing_tribute_untaps_a_corrupted_mortal_but_nothing_beside_the_saint() {
    for (avatar, saint, legal) in [("Sorcerer", false, false), ("Corruptor", false, true), ("Corruptor", true, false)] {
        let mut state = realm(avatar);
        let tribute = put(&mut state, "Willing Tribute", 0, 6);
        let soldier = put(&mut state, "Foot Soldier", 0, 7);
        if saint {
            put(&mut state, "Saint of Redemption", 1, 18);
        }
        let slot = state.unit_index(soldier).unwrap();
        state.units[slot].tapped = true;
        let untap = Action::ActivateAbility {
            source_id: tribute,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(soldier) },
        };
        assert_eq!(offered(&state, untap), legal, "{avatar} {saint}");
    }
}

#[test]
fn doomsday_cult_accepts_a_corrupted_mortal() {
    for (avatar, saint, legal) in [("Sorcerer", false, false), ("Corruptor", false, true), ("Corruptor", true, false)] {
        let mut state = realm(avatar);
        put(&mut state, "Doomsday Cult", 1, 12);
        if saint {
            put(&mut state, "Saint of Redemption", 1, 18);
        }
        state.players[0].spellbook.push(card("Search Party"));
        let cast = Action::CastSpell {
            source: CastSource::SpellbookTop(TopCast::Card(card("Search Party"))),
            caster_id: state.players[0].avatar_unit_id,
            target: CastTarget::minion(Loc { sq: 12, region: Region::Surface }),
        };
        assert_eq!(offered(&state, cast), legal, "{avatar} {saint}");
        if legal {
            act(&mut state, cast);
            assert!(state.players[0].spellbook.is_empty());
            assert!(state.units.iter().any(|unit| unit.card == card("Search Party") && unit.sq == 12));
        }
    }
}

#[test]
fn crucifix_stops_a_corrupted_mortal_from_the_hand() {
    for (avatar, legal) in [("Sorcerer", true), ("Corruptor", false)] {
        let mut state = realm(avatar);
        state.artifacts.push(Artifact {
            id: 900, card: card("Crucifix"), owner: 1, controller: 1, sq: 12, region: Region::Surface,
            carried_by: None, tapped: false, facing: 0,
        });
        state.players[0].hand.push(card("Search Party"));
        assert_eq!(offered(&state, Action::CastMinion { hand_idx: 0, sq: 12, region: Region::Surface }), legal, "{avatar}");
        assert!(offered(&state, Action::CastMinion { hand_idx: 0, sq: 13, region: Region::Surface }));
    }
}
