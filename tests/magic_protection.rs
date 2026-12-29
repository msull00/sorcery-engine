//! "Can't be targeted or damaged by magic" stops only spells that target or damage.
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

/// Our minion stands on 7 beside an enemy on 8, with an Amulet of Niniane on
/// one of them or on the ground far away.
fn duel(spell: &str, bearer: Option<u8>) -> GameState {
    let deck = || DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = ["Valley", "Spire", "Arid Desert", "Stream"][sq % 4];
        *site = Some(Site::played(card(name), u8::from(sq == 17), sq as u8));
    }
    for (player, sq) in [(0, 2), (1, 17)] {
        let index = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[index].sq = sq;
        state.players[player].hand.clear();
    }
    let ally = put(&mut state, "Bosk Troll", 0, 7);
    let enemy = put(&mut state, "Bosk Troll", 1, 8);
    let id = state.alloc_id();
    let carrier = bearer.map(|side| [ally, enemy][usize::from(side)]);
    state.artifacts.push(Artifact {
        id, card: card("Amulet of Niniane"), owner: 0, controller: 0,
        sq: carrier.map_or(15, |unit| if unit == ally { 7 } else { 8 }),
        region: Region::Surface, carried_by: carrier, tapped: false, facing: 0,
    });
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card(spell)];
    state
}

fn actions(state: &GameState) -> Vec<Action> {
    expand_actions_with(state, 0, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, action: Action) {
    let player = 0;
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
        .unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

fn casts(state: &GameState) -> Vec<Action> {
    actions(state).into_iter().filter(|a| matches!(a, Action::CastMagic { .. })).collect()
}

/// Every cast, and every choice right after it.
fn choices(state: &GameState) -> Vec<String> {
    let mut out = Vec::new();
    for cast in casts(state) {
        out.push(format!("{cast:?}"));
        let mut next = state.clone();
        act(&mut next, cast);
        if next.has_pending_response() {
            out.extend(actions(&next).iter().map(|a| format!("{cast:?} {a:?}")));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Each cast played out by always taking the first choice, as the units stand afterwards.
fn outcomes(state: &GameState) -> Vec<String> {
    casts(state).into_iter().map(|cast| {
        let mut next = state.clone();
        act(&mut next, cast);
        while next.has_pending_response() {
            let choice = actions(&next)[0];
            act(&mut next, choice);
        }
        format!("{cast:?} {:?}", next.units)
    }).collect()
}

#[test]
fn a_spell_that_only_chooses_or_affects_an_ally_works_on_one_that_magic_cant_target() {
    for spell in [
        "Blaze", "Charge", "Consecrate", "Gigantism", "Grapple Shot", "Invigorate", "Mad Dash", "Raze", "Spin Attack",
        "Ground Slam", "Slide", "Bless", "Blink", "Blaze of Glory", "Critical Strike", "Overpower", "Leap Attack",
        "Whirling Blades", "Lure", "Tactical Move", "Enduring Faith", "Vanishment", "Fade", "Feign Death",
        "Gift of the Frog", "Gift of the Raven", "Gift of the Serpent", "Gift of the Wolf", "Power of Flight", "Recall",
        "Second Wind", "Warp Spasm", "Teleport",
    ] {
        let plain = duel(spell, None);
        let protected = duel(spell, Some(0));
        assert!(!casts(&plain).is_empty(), "{spell}");
        assert_eq!(choices(&plain), choices(&protected), "{spell}");
        // The magic of these damages the ally too, and the Amulet stops that.
        if !matches!(spell, "Ground Slam") {
            assert_eq!(outcomes(&plain), outcomes(&protected), "{spell}");
        }
    }
}

#[test]
fn an_ally_can_target_an_enemy_that_magic_cant_target_but_a_spell_cannot() {
    for spell in ["Shatter Strike", "Joust!"] {
        assert!(!casts(&duel(spell, Some(1))).is_empty(), "{spell}: the ally does the targeting");
    }
    for spell in ["Duel", "Freeze"] {
        let mine = |state: &GameState| casts(state).len() + choices(state).len();
        assert!(mine(&duel(spell, Some(1))) < mine(&duel(spell, None)), "{spell} targets");
    }
}
