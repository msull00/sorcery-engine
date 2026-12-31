use sorcery_engine::session::Player;
use sorcery_engine::engine::HandChoice;
use sorcery_engine::engine::{ChoicePurpose, SacrificeKind};
use sorcery_engine::engine::Restraint;
use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe;
use sorcery_engine::effects::{conjure_artifact_for, summon_token_at};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, CemeteryCard, SiteTarget, Activation};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

/// Squares 0-3 are water, 4-6 air, 7-9 fire and the rest earth, with every threshold met.
fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card("Elementalist"),
        spellbook: vec![card("Zap!"); 10],
        atlas: vec![card("Valley"); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card(spell));
    state.gain_mana(0, 15);
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let name = match square {
            0..=3 => "Pond",
            4..=6 => "Observatory",
            7..=9 => "Active Volcano",
            _ => "Valley",
        };
        *slot = Some(Site::played(card(name), 0, square as u8));
    }
    place(&mut state, 0, 0);
    place(&mut state, 1, 19);
    state
}

fn place(state: &mut GameState, player: u8, sq: u8) {
    let id = state.players[usize::from(player)].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].sq = sq;
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
}

fn legal(state: &GameState, player: u8, action: Action) -> bool {
    expand_actions_without_hooks(state, player).contains(&action)
}

fn choose(state: &mut GameState, player: u8, action: Action) {
    assert!(legal(state, player, action), "expected {action:?} to be offered");
    apply(state, player, action).unwrap();
}

fn cast(state: &mut GameState) {
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
    choose(state, 0, action);
}

fn set_spellbook(state: &mut GameState, player: u8, names_bottom_to_top: &[&str]) {
    let book = &mut state.players[usize::from(player)].spellbook;
    book.clear();
    book.extend(names_bottom_to_top.iter().map(|name| card(name)));
}

fn spellbook(state: &GameState, player: u8) -> Vec<String> {
    state.players[usize::from(player)].spellbook.iter().map(|c| c.def().name.to_string()).collect()
}

fn names(cards: &[CardId]) -> Vec<String> {
    cards.iter().map(|c| c.def().name.to_string()).collect()
}

fn slot(slot: u8) -> Action {
    Action::ChooseLookedDeckCard { slot }
}

fn in_cemetery(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card(name))
}

fn spawn(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    summon_token_at(state, name, owner, sq, Region::Surface).unwrap()
}

/// A minion that entered on an earlier turn, so it may move.
fn veteran(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = spawn(state, name, owner, sq);
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 0;
    id
}

fn offered(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_without_hooks(state, player)
}

/// The names `viewer` has seen in `owner`'s hand.
fn revealed(state: &GameState, viewer: u8, owner: u8) -> Vec<String> {
    let viewer = viewer.try_into().unwrap();
    let seen = observe(state, viewer, &StaticScriptRegistry::build()).players[usize::from(owner)].revealed_hand.clone();
    names(&seen)
}

// ---------------------------------------------------------------------------
// Browse
// ---------------------------------------------------------------------------

const EIGHT: [&str; 8] =
    ["Zap!", "Arc Lightning", "Blink", "Common Sense", "Burning Hands", "Rescue", "Firebolts", "Dodge Roll"];

#[test]
fn browse_puts_one_of_the_top_seven_in_hand_and_the_rest_on_the_bottom_in_any_order() {
    let mut state = realm("Browse");
    set_spellbook(&mut state, 0, &EIGHT);
    cast(&mut state);
    // Seven distinct slots from the top are offered; the eighth card is not looked at.
    let offers = offered(&state, 0);
    assert_eq!(offers.iter().filter(|a| matches!(a, Action::ChooseLookedDeckCard { .. })).count(), 7);
    assert!(!legal(&state, 0, slot(7)));
    assert!(offered(&state, 1).is_empty());
    // Slot 2 is Burning Hands counting from the top: Dodge Roll, Firebolts, Rescue.
    choose(&mut state, 0, slot(2));
    assert_eq!(names(&state.players[0].hand), ["Rescue"]);
    assert!(!in_cemetery(&state, 0, "Browse"), "the spell resolves after the ordering");
    // Six remain to order; the last is placed automatically.
    for _ in 0..5 {
        choose(&mut state, 0, slot(0));
    }
    assert!(in_cemetery(&state, 0, "Browse"));
    // Dodge Roll, Firebolts, Burning Hands, Common Sense, Blink and Arc Lightning went to the
    // bottom in that order; the unseen Zap! is now on top.
    assert_eq!(
        spellbook(&state, 0),
        ["Arc Lightning", "Blink", "Common Sense", "Burning Hands", "Firebolts", "Dodge Roll", "Zap!"]
    );
}

#[test]
fn browse_with_identical_spells_asks_only_for_the_card_to_take() {
    let mut state = realm("Browse");
    set_spellbook(&mut state, 0, &["Zap!"; 9]);
    cast(&mut state);
    assert_eq!(offered(&state, 0), [slot(0)]);
    choose(&mut state, 0, slot(0));
    assert!(in_cemetery(&state, 0, "Browse"));
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(state.players[0].spellbook.len(), 8);
}

#[test]
fn browse_with_a_short_spellbook_looks_at_what_remains() {
    let mut state = realm("Browse");
    set_spellbook(&mut state, 0, &["Zap!", "Blink"]);
    cast(&mut state);
    assert_eq!(offered(&state, 0), [slot(0), slot(1)]);
    choose(&mut state, 0, slot(1));
    assert_eq!(names(&state.players[0].hand), ["Zap!"]);
    assert_eq!(spellbook(&state, 0), ["Blink"]);
    assert!(in_cemetery(&state, 0, "Browse"));
}

#[test]
fn browse_with_an_empty_spellbook_just_resolves() {
    let mut state = realm("Browse");
    state.players[0].spellbook.clear();
    cast(&mut state);
    assert!(in_cemetery(&state, 0, "Browse"));
    assert!(state.players[0].hand.is_empty());
}

// ---------------------------------------------------------------------------
// Black Mass
// ---------------------------------------------------------------------------

const MASS: [&str; 10] = [
    "Zap!", "Barrow Wight", "Zap!", "Ghoul", "Barrow Wight", "Bone Rabble", "Zap!", "Arc Lightning", "Blink", "Rescue",
];

fn pick(name: &str) -> Action {
    Action::ChooseCard { card: Some(card(name)) }
}

const NO_MORE: Action = Action::ChooseCard { card: None };

#[test]
fn black_mass_draws_three_different_evil_minions_from_the_top_seven_and_bottoms_the_rest() {
    let mut state = realm("Black Mass");
    set_spellbook(&mut state, 0, &MASS);
    cast(&mut state);
    // Each different Evil minion in the top seven is offered once; the Barrow Wight under
    // the top seven is out of reach and Zap! is not Evil.
    let offers = offered(&state, 0);
    assert_eq!(offers.len(), 4);
    for name in ["Ghoul", "Barrow Wight", "Bone Rabble"] {
        assert!(offers.contains(&pick(name)));
    }
    assert!(offers.contains(&NO_MORE));
    assert!(offered(&state, 1).is_empty());
    let look = |s: &GameState, seat: u8| {
        observe(s, seat.try_into().unwrap(), &StaticScriptRegistry::build()).looked_deck
    };
    assert!(look(&state, 0).is_none(), "search choices do not expose pile order");
    choose(&mut state, 0, pick("Ghoul"));
    choose(&mut state, 0, pick("Barrow Wight"));
    assert!(!legal(&state, 0, pick("Barrow Wight")), "the minions must be different");
    choose(&mut state, 0, pick("Bone Rabble"));
    // Four cards remain to order: Rescue, Blink, Arc Lightning, Zap!.
    assert!(state.players[0].hand.is_empty());
    let rest = ["Rescue", "Blink", "Arc Lightning", "Zap!"];
    for i in 0..3 {
        let own = look(&state, 0).expect("chooser orders the remaining spells");
        assert_eq!(names(&own.cards), rest[i..]);
        assert!(look(&state, 1).is_none());
        choose(&mut state, 0, slot(0));
    }
    assert!(look(&state, 0).is_none());
    assert!(in_cemetery(&state, 0, "Black Mass"));
    let mut hand = names(&state.players[0].hand);
    hand.sort();
    assert_eq!(hand, ["Barrow Wight", "Bone Rabble", "Ghoul"]);
    assert_eq!(spellbook(&state, 0), ["Zap!", "Arc Lightning", "Blink", "Rescue", "Zap!", "Barrow Wight", "Zap!"]);
}

// "Search your top seven spells." The spells searched stay the same as the chosen ones leave.
#[test]
fn black_mass_takes_its_minions_from_a_spellbook_of_seven() {
    let mut state = realm("Black Mass");
    set_spellbook(&mut state, 0, &["Ghoul", "Zap!", "Barrow Wight", "Zap!", "Blink", "Bone Rabble", "Zap!"]);
    cast(&mut state);
    for name in ["Ghoul", "Barrow Wight", "Bone Rabble"] {
        choose(&mut state, 0, pick(name));
    }
    while legal(&state, 0, slot(0)) {
        choose(&mut state, 0, slot(0));
    }
    let mut hand = names(&state.players[0].hand);
    hand.sort();
    assert_eq!(hand, ["Barrow Wight", "Bone Rabble", "Ghoul"]);
    let mut rest = spellbook(&state, 0);
    rest.sort();
    assert_eq!(rest, ["Blink", "Zap!", "Zap!", "Zap!"], "a drawn minion leaves the spellbook");
}

#[test]
fn black_mass_may_take_fewer_than_three() {
    let mut state = realm("Black Mass");
    set_spellbook(&mut state, 0, &MASS);
    cast(&mut state);
    choose(&mut state, 0, pick("Ghoul"));
    choose(&mut state, 0, NO_MORE);
    for _ in 0..5 {
        choose(&mut state, 0, slot(0));
    }
    assert_eq!(names(&state.players[0].hand), ["Ghoul"]);
    assert_eq!(state.players[0].spellbook.len(), 9);
    assert!(in_cemetery(&state, 0, "Black Mass"));
}

#[test]
fn black_mass_without_evil_minions_only_bottoms_the_top_seven() {
    let mut state = realm("Black Mass");
    set_spellbook(&mut state, 0, &EIGHT);
    cast(&mut state);
    assert!(legal(&state, 0, slot(0)));
    assert!(!offered(&state, 0).iter().any(|a| matches!(a, Action::ChooseCard { .. })));
    for _ in 0..6 {
        choose(&mut state, 0, slot(0));
    }
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.players[0].spellbook.len(), 8);
    assert_eq!(spellbook(&state, 0)[7], "Zap!", "the unseen card is now on top");
    assert!(in_cemetery(&state, 0, "Black Mass"));
}

#[test]
fn black_mass_draws_through_the_draw_pipeline() {
    use sorcery_engine::state::Artifact;
    let mut state = realm("Black Mass");
    set_spellbook(&mut state, 0, &MASS);
    let soldier = spawn(&mut state, "Bosk Troll", 0, 14);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Chains of Prometheus"),
        owner: 1,
        controller: 1,
        sq: 8,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    cast(&mut state);
    choose(&mut state, 0, pick("Ghoul"));
    choose(&mut state, 0, NO_MORE);
    for _ in 0..5 {
        choose(&mut state, 0, slot(0));
    }
    assert_eq!(names(&state.players[0].hand), ["Ghoul"]);
    assert_eq!(revealed(&state, 1, 0), ["Ghoul"], "the drawn minion was revealed");
    assert!(state.units[state.unit_index(soldier).unwrap()].tapped, "Chains of Prometheus sees the draw");
}

// ---------------------------------------------------------------------------
// Pendragon Legacy
// ---------------------------------------------------------------------------

fn cemetery_idx(index: usize) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) }
}

const DONE: Action = Action::ChooseCemeteryCard { card: None };

#[test]
fn pendragon_legacy_shuffles_chosen_unique_cards_into_their_decks_then_draws() {
    let mut state = realm("Pendragon Legacy");
    state.players[0].cemetery.extend([
        card("Zap!"),
        card("Sir Lancelot"),
        card("Altar of Malachai"),
        card("King Arthur"),
    ]);
    let spells = state.players[0].spellbook.len();
    let sites = state.players[0].atlas.len();
    cast(&mut state);
    // Only Unique cards are offered, and the opponent's cemetery is never involved.
    let offers = offered(&state, 0);
    assert_eq!(offers, [cemetery_idx(1), cemetery_idx(2), cemetery_idx(3), DONE]);
    choose(&mut state, 0, cemetery_idx(1));
    choose(&mut state, 0, cemetery_idx(2));
    assert!(!legal(&state, 0, cemetery_idx(1)));
    choose(&mut state, 0, DONE);
    // The draw may come from either deck.
    let offers = offered(&state, 0);
    assert!(offers.contains(&Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }));
    assert!(offers.contains(&Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas }));
    assert!(!in_cemetery(&state, 0, "Pendragon Legacy"));
    choose(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas });
    assert!(in_cemetery(&state, 0, "Pendragon Legacy"));
    assert_eq!(names(&state.players[0].cemetery.iter().copied().filter(|c| c.def().name != "Pendragon Legacy").collect::<Vec<_>>()), ["Zap!", "King Arthur"]);
    assert_eq!(state.players[0].spellbook.len(), spells + 1);
    assert!(state.players[0].spellbook.contains(&card("Sir Lancelot")));
    assert_eq!(state.players[0].atlas.len(), sites, "the Altar went in and one site was drawn");
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn pendragon_legacy_may_choose_nothing_and_still_draws() {
    let mut state = realm("Pendragon Legacy");
    state.players[0].cemetery.push(card("Sir Lancelot"));
    cast(&mut state);
    choose(&mut state, 0, DONE);
    choose(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), 1);
    assert!(in_cemetery(&state, 0, "Sir Lancelot"));
    assert!(in_cemetery(&state, 0, "Pendragon Legacy"));
}

#[test]
fn pendragon_legacy_offers_identical_cards_once() {
    let mut state = realm("Pendragon Legacy");
    state.players[0].cemetery.extend([card("Sir Lancelot"), card("Sir Lancelot")]);
    cast(&mut state);
    assert_eq!(offered(&state, 0), [cemetery_idx(0), DONE]);
    choose(&mut state, 0, cemetery_idx(0));
    assert_eq!(offered(&state, 0), [cemetery_idx(1), DONE]);
}

// ---------------------------------------------------------------------------
// Scorched Earth
// ---------------------------------------------------------------------------

fn site(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

const NO_SITE: Action = Action::ChooseSquare { sq: None };

fn is_rubble(state: &GameState, sq: u8) -> bool {
    state.sites[usize::from(sq)].is_some_and(|site| site.is_rubble)
}

#[test]
fn scorched_earth_destroys_chosen_allied_sites_and_everything_there() {
    let mut state = realm("Scorched Earth");
    // An enemy site cannot be chosen.
    let enemy = state.sites[12].as_mut().unwrap();
    enemy.owner = 1;
    enemy.controller = 1;
    let minion = spawn(&mut state, "Foot Soldier", 1, 11);
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 11, Region::Underground).unwrap();
    let bystander = spawn(&mut state, "Foot Soldier", 1, 13);
    conjure_artifact_for(&mut state, "Lance", 1, 11, Region::Surface, None);
    conjure_artifact_for(&mut state, "Lance", 1, 13, Region::Surface, None);
    place(&mut state, 1, 11);
    cast(&mut state);
    assert!(legal(&state, 0, site(11)));
    assert!(!legal(&state, 0, site(12)), "enemy sites are not offered");
    choose(&mut state, 0, site(11));
    assert!(legal(&state, 0, site(10)));
    choose(&mut state, 0, NO_SITE);
    assert!(is_rubble(&state, 11));
    assert!(!is_rubble(&state, 13));
    assert!(state.unit_index(minion).is_none());
    assert!(state.unit_index(burrowed).is_none(), "units below the site go too");
    assert!(state.unit_index(bystander).is_some());
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].sq, 13);
    assert!(state.unit_index(state.players[1].avatar_unit_id).is_some(), "Avatars cannot be destroyed");
    assert!(in_cemetery(&state, 0, "Scorched Earth"));
    assert!(in_cemetery(&state, 0, "Valley"));
}

/// The sites go at once, so Kor Crematory banishes all the cards alike.
#[test]
fn scorched_earth_on_kor_crematory_banishes_everything_destroyed() {
    let mut state = realm("Scorched Earth");
    state.sites[11] = Some(Site::played(card("Kor Crematory"), 0, 11));
    for fire in 0..3 {
        state.sites[fire] = Some(Site::played(card("Arid Desert"), 0, fire as u8));
    }
    for sq in [10, 11, 12] {
        spawn(&mut state, "Bosk Troll", 1, sq);
    }
    cast(&mut state);
    for sq in [10, 11, 12] {
        choose(&mut state, 0, site(sq));
    }
    choose(&mut state, 0, NO_SITE);
    assert_eq!(names(&state.players[0].banished).iter().filter(|name| *name == "Valley").count(), 2);
    assert!(state.players[0].banished.contains(&card("Kor Crematory")));
    // The spell gets there after resolving, when the Crematory has gone.
    assert_eq!(names(&state.players[0].cemetery), ["Scorched Earth"]);
    assert_eq!(names(&state.players[1].banished), ["Bosk Troll"; 3]);
    assert!(state.players[1].cemetery.is_empty());
}

#[test]
fn scorched_earth_may_choose_no_sites() {
    let mut state = realm("Scorched Earth");
    let minion = spawn(&mut state, "Foot Soldier", 0, 11);
    cast(&mut state);
    choose(&mut state, 0, NO_SITE);
    assert!(state.unit_index(minion).is_some());
    assert!(!is_rubble(&state, 11));
    assert!(in_cemetery(&state, 0, "Scorched Earth"));
}

#[test]
fn scorched_earth_cannot_destroy_bedrock_but_everything_there_still_goes() {
    let mut state = realm("Scorched Earth");
    state.sites[11] = Some(Site::played(card("Bedrock"), 0, 11));
    let minion = spawn(&mut state, "Foot Soldier", 1, 11);
    cast(&mut state);
    choose(&mut state, 0, site(11));
    choose(&mut state, 0, NO_SITE);
    assert!(!is_rubble(&state, 11));
    assert!(state.unit_index(minion).is_none());
}

#[test]
fn scorched_earth_lets_a_gilded_aegis_try_to_save_its_bearer() {
    let mut state = realm("Scorched Earth");
    let minion = spawn(&mut state, "Foot Soldier", 1, 11);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Gilded Aegis"),
        owner: 1,
        controller: 1,
        sq: 11,
        region: Region::Surface,
        carried_by: Some(minion),
        tapped: false,
        facing: 0,
    });
    cast(&mut state);
    choose(&mut state, 0, site(11));
    choose(&mut state, 0, NO_SITE);
    assert!(is_rubble(&state, 11));
    assert!(state.unit_index(minion).is_some(), "the Aegis saves the minion");
    assert!(state.artifacts.is_empty());
    assert!(state.players[1].banished.contains(&card("Gilded Aegis")));
}

#[test]
fn scorched_earth_dispels_auras_over_the_site() {
    let mut state = realm("Scorched Earth");
    let id = state.alloc_id();
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner: 1,
        id,
        card: card("Blizzard"),
        controller: 1,
        sq_mask: (1 << 11) | (1 << 12) | (1 << 16) | (1 << 17),
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });
    cast(&mut state);
    choose(&mut state, 0, site(16));
    choose(&mut state, 0, NO_SITE);
    assert!(state.auras.is_empty());
    assert!(in_cemetery(&state, 1, "Blizzard"));
}

// ---------------------------------------------------------------------------
// Accusation
// ---------------------------------------------------------------------------

fn banish(hand_idx: usize) -> Action {
    Action::ChooseHandCard { choice: HandChoice::Banish { owner: 1, hand_idx } }
}

#[test]
fn accusation_lets_the_caster_choose_when_the_opponent_holds_an_evil_card() {
    let mut state = realm("Accusation");
    state.players[1].hand = vec![card("Zap!"), card("Barrow Wight"), card("Zap!")];
    assert!(revealed(&state, 0, 1).is_empty());
    cast(&mut state);
    assert_eq!(revealed(&state, 0, 1), ["Zap!", "Barrow Wight", "Zap!"], "the whole hand is revealed");
    assert_eq!(offered(&state, 0), [banish(0), banish(1)], "identical cards are offered once");
    assert!(offered(&state, 1).is_empty());
    choose(&mut state, 0, banish(1));
    assert_eq!(names(&state.players[1].hand), ["Zap!", "Zap!"]);
    assert_eq!(names(&state.players[1].banished), ["Barrow Wight"]);
    assert_eq!(revealed(&state, 0, 1), ["Zap!", "Zap!"]);
    assert!(in_cemetery(&state, 0, "Accusation"));
}

#[test]
fn accusation_lets_the_caster_choose_when_the_opponent_controls_an_evil_ally() {
    let mut state = realm("Accusation");
    state.players[1].hand = vec![card("Zap!"), card("Blink")];
    spawn(&mut state, "Barrow Wight", 1, 14);
    cast(&mut state);
    assert_eq!(offered(&state, 0), [banish(0), banish(1)]);
    choose(&mut state, 0, banish(0));
    assert_eq!(names(&state.players[1].banished), ["Zap!"]);
}

#[test]
fn accusation_without_evil_lets_the_opponent_choose() {
    let mut state = realm("Accusation");
    state.players[1].hand = vec![card("Zap!"), card("Blink")];
    // An Evil minion of the caster does not count.
    spawn(&mut state, "Barrow Wight", 0, 14);
    cast(&mut state);
    assert!(offered(&state, 0).is_empty());
    assert_eq!(offered(&state, 1), [banish(0), banish(1)]);
    assert!(apply(&mut state, 0, banish(0)).is_err());
    choose(&mut state, 1, banish(1));
    assert_eq!(names(&state.players[1].banished), ["Blink"]);
    assert_eq!(names(&state.players[1].hand), ["Zap!"]);
    assert!(in_cemetery(&state, 0, "Accusation"));
}

/// Codex, Protected from X: it shields the bearer. The player, not the Avatar, reveals and banishes.
#[test]
fn accusation_works_on_a_player_whose_avatar_bears_the_amulet_of_niniane() {
    let mut state = realm("Accusation");
    state.players[1].hand = vec![card("Zap!"), card("Barrow Wight")];
    let avatar = state.players[1].avatar_unit_id;
    let sq = state.units[state.unit_index(avatar).unwrap()].sq;
    conjure_artifact_for(&mut state, "Amulet of Niniane", 1, sq, Region::Surface, Some(avatar));
    cast(&mut state);
    choose(&mut state, 0, banish(1));
    assert_eq!(names(&state.players[1].banished), ["Barrow Wight"]);
}

#[test]
fn accusation_against_an_empty_hand_does_nothing() {
    let mut state = realm("Accusation");
    state.players[1].hand.clear();
    cast(&mut state);
    assert!(in_cemetery(&state, 0, "Accusation"));
    assert!(state.players[1].banished.is_empty());
}

// ---------------------------------------------------------------------------
// Feast for Crows
// ---------------------------------------------------------------------------

#[test]
fn feast_for_crows_banishes_the_named_spell_from_hand_spellbook_and_cemetery() {
    let mut state = realm("Feast for Crows");
    state.players[1].hand = vec![card("Zap!"), card("Blink"), card("Zap!")];
    state.players[1].cemetery.extend([card("Zap!"), card("Rescue")]);
    set_spellbook(&mut state, 1, &["Zap!", "Arc Lightning", "Zap!", "Blink"]);
    state.players[0].cemetery.push(card("Zap!"));
    cast(&mut state);
    let offers = offered(&state, 0);
    assert!(offers.contains(&pick("Zap!")));
    assert!(offers.contains(&pick("Sir Lancelot")));
    assert!(!offers.contains(&pick("Valley")), "sites are not spells");
    assert!(!offers.contains(&pick("Skeleton")), "tokens are not spells");
    assert!(!offers.contains(&pick("Elementalist")), "Avatars are not spells");
    assert!(offered(&state, 1).is_empty());
    choose(&mut state, 0, pick("Zap!"));
    assert_eq!(names(&state.players[1].hand), ["Blink"]);
    assert_eq!(names(&state.players[1].cemetery), ["Rescue"]);
    let mut book = spellbook(&state, 1);
    book.sort();
    assert_eq!(book, ["Arc Lightning", "Blink"]);
    assert_eq!(state.players[1].banished.iter().filter(|c| **c == card("Zap!")).count(), 5);
    assert!(state.players[0].cemetery.contains(&card("Zap!")), "only the opponent's cards are searched");
    assert!(in_cemetery(&state, 0, "Feast for Crows"));
}

#[test]
fn feast_for_crows_banishes_each_physical_map_in_the_search_window() {
    let mut state = realm("Feast for Crows");
    state.players[1].hand.clear();
    state.sites[19] = Some(Site::played(card("Haystack"), 1, 19));
    set_spellbook(&mut state, 1, &[
        "Treasure Map [X=A1]", "Treasure Map [X=B2]", "Blink", "Treasure Map [X=E4]",
    ]);
    cast(&mut state);
    choose(&mut state, 0, pick("Treasure Map"));
    let player = &state.players[1];
    assert_eq!(player.banished.iter().filter_map(|c| c.marked_square()).collect::<Vec<_>>(), [6, 19]);
    assert_eq!(player.spellbook.iter().filter_map(|c| c.marked_square()).collect::<Vec<_>>(), [0]);
    assert!(player.spellbook.contains(&card("Blink")));
}

#[test]
fn feast_for_crows_naming_a_spell_the_opponent_lacks_changes_nothing_but_the_spellbook_order() {
    let mut state = realm("Feast for Crows");
    state.players[1].hand = vec![card("Blink")];
    let spells = state.players[1].spellbook.len();
    cast(&mut state);
    choose(&mut state, 0, pick("Sir Lancelot"));
    assert_eq!(names(&state.players[1].hand), ["Blink"]);
    assert!(state.players[1].banished.is_empty());
    assert_eq!(state.players[1].spellbook.len(), spells);
    assert!(in_cemetery(&state, 0, "Feast for Crows"));
}

// ---------------------------------------------------------------------------
// Waypoint Portal, Marine Voyage and Minecart Madness
// ---------------------------------------------------------------------------

fn move_to(unit_id: u16, sq: u8) -> Action {
    Action::MoveUnit { unit_id, dest: Loc { sq, region: Region::Surface } }
}

#[test]
fn waypoint_portal_links_two_chosen_sites_for_the_turn() {
    let mut state = realm("Waypoint Portal");
    let avatar = state.players[0].avatar_unit_id;
    assert!(!legal(&state, 0, move_to(avatar, 18)));
    cast(&mut state);
    choose(&mut state, 0, site(0));
    assert!(!legal(&state, 0, site(0)), "the sites must be different");
    choose(&mut state, 0, site(18));
    assert!(in_cemetery(&state, 0, "Waypoint Portal"));
    assert!(legal(&state, 0, move_to(avatar, 18)));
    assert!(!legal(&state, 0, move_to(avatar, 17)), "only the two chosen sites are linked");
    apply(&mut state, 0, move_to(avatar, 18)).unwrap();
    assert_eq!(state.units[state.unit_index(avatar).unwrap()].sq, 18);
    // The link works both ways.
    assert!(legal(&state, 0, move_to(avatar, 0)) || state.units[state.unit_index(avatar).unwrap()].tapped);
}

#[test]
fn waypoint_portal_changes_a_followers_distance_to_its_avatar() {
    let mut state = realm("Waypoint Portal");
    let dog = veteran(&mut state, "Cerberus in Chains", 0, 0);
    sorcery_engine::effects::move_unit_to(&mut state, dog, 17, Region::Surface);
    // The avatar is on 0. Moving to 18 initially increases the separation.
    assert!(!legal(&state, 0, move_to(dog, 18)));
    cast(&mut state);
    choose(&mut state, 0, site(0));
    choose(&mut state, 0, site(18));
    // The shortest route home now runs through 18. A step to 12 is farther.
    assert!(legal(&state, 0, move_to(dog, 18)));
    assert!(!legal(&state, 0, move_to(dog, 12)));
    choose(&mut state, 0, move_to(dog, 18));
    assert_eq!(state.units[state.unit_index(dog).unwrap()].sq, 18);
}

// Sphere of Animosity FAQ: avatars under it "can't enter locations not occupied by the Sphere".
#[test]
fn waypoint_portal_cannot_take_an_avatar_out_of_a_sphere_of_animosity() {
    let mut state = realm("Waypoint Portal");
    let avatar = state.players[0].avatar_unit_id;
    cast(&mut state);
    choose(&mut state, 0, site(0));
    choose(&mut state, 0, site(18));
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner: 1,
        id: 900,
        card: card("Sphere of Animosity"),
        controller: 1,
        sq_mask: 1 | 1 << 1 | 1 << 5 | 1 << 6,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });
    assert!(legal(&state, 0, move_to(avatar, 1)));
    assert!(!legal(&state, 0, move_to(avatar, 18)));
}

#[test]
fn waypoint_portal_serves_units_of_either_player_and_counts_a_step() {
    let mut state = realm("Waypoint Portal");
    let enemy = spawn(&mut state, "Foot Soldier", 1, 18);
    cast(&mut state);
    choose(&mut state, 0, site(0));
    choose(&mut state, 0, site(18));
    let terrain = state.terrain_masks();
    let unit = state.units[state.unit_index(enemy).unwrap()];
    let reach = state.reachable_by(&unit, terrain, 1);
    assert_ne!(reach[Region::Surface as usize] & 1, 0, "the opponent's unit can use the link too");
    // A unit with two steps reaches a site next to the far end.
    let walker = spawn(&mut state, "Foot Soldier", 0, 19);
    let unit = state.units[state.unit_index(walker).unwrap()];
    let reach = state.reachable_by(&unit, terrain, 2);
    assert_ne!(reach[Region::Surface as usize] & (1 << 18), 0);
    assert_ne!(reach[Region::Surface as usize] & 1, 0, "one step to 18, one through the link");
    assert_eq!(reach[Region::Surface as usize] & (1 << 1), 0, "beyond the link needs a third step");
}

#[test]
fn waypoint_portal_ends_with_the_turn() {
    let mut state = realm("Waypoint Portal");
    cast(&mut state);
    choose(&mut state, 0, site(0));
    choose(&mut state, 0, site(19));
    let avatar = state.players[1].avatar_unit_id;
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(!legal(&state, 1, move_to(avatar, 0)));
}

#[test]
fn marine_voyage_links_every_site_of_the_chosen_body_of_water_for_the_casters_units() {
    let mut state = realm("Marine Voyage");
    let swimmer = veteran(&mut state, "Foot Soldier", 0, 0);
    let landlubber = veteran(&mut state, "Foot Soldier", 0, 11);
    let enemy = spawn(&mut state, "Foot Soldier", 1, 1);
    assert!(!legal(&state, 0, move_to(swimmer, 3)));
    cast(&mut state);
    // Only water sites are offered.
    assert!(legal(&state, 0, site(2)));
    assert!(!legal(&state, 0, site(5)));
    choose(&mut state, 0, site(2));
    assert!(in_cemetery(&state, 0, "Marine Voyage"));
    assert!(legal(&state, 0, move_to(swimmer, 3)));
    assert!(legal(&state, 0, move_to(swimmer, 1)), "also to a site that is already adjacent");
    assert!(!legal(&state, 0, move_to(landlubber, 3)));
    // The link only serves the caster's units.
    let terrain = state.terrain_masks();
    let unit = state.units[state.unit_index(enemy).unwrap()];
    assert_eq!(state.reachable_by(&unit, terrain, 1)[Region::Surface as usize] & (1 << 3), 0);
}

#[test]
fn marine_voyage_covers_a_body_of_water_split_into_two() {
    let mut state = realm("Marine Voyage");
    // Dry square 2 so water is split into {0, 1} and {3}.
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    let swimmer = veteran(&mut state, "Foot Soldier", 0, 0);
    cast(&mut state);
    choose(&mut state, 0, site(0));
    assert!(legal(&state, 0, move_to(swimmer, 1)));
    assert!(!legal(&state, 0, move_to(swimmer, 3)), "the other body of water is not linked");
}

fn check_hollows_link(spell: &str, water: bool, chosen: u8) {
    let mut state = realm(spell);
    for (sq, slot) in state.sites.iter_mut().enumerate() {
        let name = if (10..=14).contains(&sq) == water {
            "Pond"
        } else {
            "Valley"
        };
        *slot = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[12] = Some(Site::played(card("Gnome Hollows"), 1, 12));
    if water {
        state.flood_site(12, 1);
    }
    let hero = veteran(&mut state, "Intrepid Hero", 0, 14);
    let soldier = veteran(&mut state, "Foot Soldier", 0, 14);
    cast(&mut state);
    choose(&mut state, 0, site(chosen));

    assert!(legal(&state, 0, move_to(soldier, 12)));
    assert!(legal(&state, 0, move_to(soldier, 10)));
    assert!(!legal(&state, 0, move_to(hero, 12)));
    assert!(legal(&state, 0, move_to(hero, 10)));

    let index = state.unit_index(hero).unwrap();
    let two = state.reachable_by(&state.units[index], state.terrain_masks(), 2);
    assert_ne!(two[Region::Surface as usize] & (1 << 5), 0);
    assert_eq!(two[Region::Surface as usize] & (1 << 12), 0);
    let mut moved = state.clone();
    choose(&mut moved, 0, move_to(hero, 10));
    assert_eq!(moved.units[index].sq, 10);

    // A change of terrain really does break the link.
    let other = if water { "Valley" } else { "Pond" };
    state.sites[11] = Some(Site::played(card(other), 0, 11));
    assert!(!legal(&state, 0, move_to(hero, 10)));
    assert!(!legal(&state, 0, move_to(soldier, 10)));
}

#[test]
fn gnome_hollows_keeps_minecart_madness_connected() {
    check_hollows_link("Minecart Madness", false, 10);
}

#[test]
fn flooded_gnome_hollows_keeps_marine_voyage_connected() {
    check_hollows_link("Marine Voyage", true, 10);
}

#[test]
fn gnome_hollows_can_be_the_chosen_site_for_a_link() {
    check_hollows_link("Minecart Madness", false, 12);
    check_hollows_link("Marine Voyage", true, 12);
}

fn puffins_link(spell: &str, equipped: bool) -> (GameState, u16) {
    let mut state = realm(spell);
    let water = spell == "Marine Voyage";
    for (sq, slot) in state.sites.iter_mut().enumerate() {
        let name = if matches!(sq, 10 | 11 | 13 | 14) == water {
            "Pond"
        } else {
            "Valley"
        };
        *slot = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[13] = Some(Site::played(card("Gnome Hollows"), 1, 13));
    if water {
        state.flood_site(13, 1);
    }
    let id = veteran(&mut state, "Jussi Puffins", 0, 11);
    if equipped {
        conjure_artifact_for(
            &mut state,
            "Sword and Shield",
            0,
            11,
            Region::Surface,
            Some(id),
        );
    }
    let unit = &state.units[state.unit_index(id).unwrap()];
    assert_eq!(state.unit_power(unit), if equipped { 4 } else { 2 });
    cast(&mut state);
    choose(&mut state, 0, site(13));
    (state, id)
}

#[test]
fn jussi_puffins_do_not_join_separate_spans_or_bodies() {
    for spell in ["Minecart Madness", "Marine Voyage"] {
        let (state, id) = puffins_link(spell, false);
        assert!(!legal(&state, 0, move_to(id, 14)), "{spell}");
    }
}

#[test]
fn equipped_jussi_puffins_cannot_link_across_separate_edges_at_gnome_hollows() {
    for spell in ["Minecart Madness", "Marine Voyage"] {
        let (state, id) = puffins_link(spell, true);
        assert!(!legal(&state, 0, move_to(id, 14)), "{spell}");
    }
}

#[test]
fn magellan_globe_joins_the_chosen_group_until_flat_realm_society_blocks_it() {
    for spell in ["Minecart Madness", "Marine Voyage"] {
        let (mut state, id) = puffins_link(spell, true);
        conjure_artifact_for(&mut state, "Magellan Globe", 0, 6, Region::Surface, None);
        assert!(legal(&state, 0, move_to(id, 14)), "{spell}");
        assert!(!legal(&state, 0, move_to(id, 13)), "{spell}");
        veteran(&mut state, "Flat Realm Society", 1, 7);
        assert!(!legal(&state, 0, move_to(id, 14)), "{spell}");
    }
}

#[test]
fn minecart_madness_links_every_site_of_the_chosen_span_of_land() {
    let mut state = realm("Minecart Madness");
    let rider = veteran(&mut state, "Foot Soldier", 0, 6);
    let swimmer = veteran(&mut state, "Foot Soldier", 0, 1);
    cast(&mut state);
    assert!(legal(&state, 0, site(12)));
    assert!(!legal(&state, 0, site(1)), "water is not land");
    choose(&mut state, 0, site(12));
    assert!(in_cemetery(&state, 0, "Minecart Madness"));
    assert!(legal(&state, 0, move_to(rider, 19)));
    assert!(legal(&state, 0, move_to(rider, 8)));
    assert!(!legal(&state, 0, move_to(swimmer, 19)), "the water site is outside the span");
}

// ---------------------------------------------------------------------------
// Riptide
// ---------------------------------------------------------------------------

fn cast_at(state: &mut GameState, sq: u8) -> Result<(), &'static str> {
    let caster_id = state.players[0].avatar_unit_id;
    apply(state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: None })
}

fn pull(id: u16) -> Action {
    Action::ChooseGenesisTarget { id: Some(id), at: None }
}

fn draw_spellbook() -> Action {
    Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }
}

fn at(state: &GameState, id: u16) -> (u8, Region) {
    let unit = &state.units[state.unit_index(id).unwrap()];
    (unit.sq, unit.region)
}

#[test]
fn riptide_pulls_a_chosen_adjacent_aboveground_unit_into_the_target_water_site_then_draws() {
    let mut state = realm("Riptide");
    let below = spawn(&mut state, "Foot Soldier", 1, 6);
    let beside = spawn(&mut state, "Foot Soldier", 1, 2);
    let far = spawn(&mut state, "Foot Soldier", 1, 11);
    let hand_before = state.players[0].hand.len();
    cast_at(&mut state, 1).unwrap();
    // The avatar on square 0 is adjacent too; the unit on square 11 is not.
    assert!(legal(&state, 0, pull(below)));
    assert!(legal(&state, 0, pull(beside)));
    assert!(legal(&state, 0, pull(state.players[0].avatar_unit_id)));
    assert!(!legal(&state, 0, pull(far)));
    assert!(offered(&state, 1).is_empty());
    choose(&mut state, 0, pull(below));
    assert_eq!(at(&state, below), (1, Region::Surface));
    assert_eq!(at(&state, beside), (2, Region::Surface), "only the chosen unit is pulled");
    assert!(!in_cemetery(&state, 0, "Riptide"), "the draw is still to come");
    choose(&mut state, 0, draw_spellbook());
    assert!(in_cemetery(&state, 0, "Riptide"));
    assert_eq!(state.players[0].hand.len(), hand_before, "the spell left the hand and a card was drawn");
    assert_eq!(state.players[0].hand.last(), Some(&card("Zap!")));
}

#[test]
fn riptide_ignores_units_that_are_not_aboveground() {
    let mut state = realm("Riptide");
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    let above = spawn(&mut state, "Foot Soldier", 1, 6);
    cast_at(&mut state, 1).unwrap();
    assert!(!legal(&state, 0, pull(burrowed)));
    assert!(legal(&state, 0, pull(above)));
}

#[test]
fn riptide_without_a_unit_in_reach_still_draws() {
    let mut state = realm("Riptide");
    state.sites[12] = Some(Site::played(card("Pond"), 0, 12));
    cast_at(&mut state, 12).unwrap();
    assert!(legal(&state, 0, draw_spellbook()));
    choose(&mut state, 0, draw_spellbook());
    assert!(in_cemetery(&state, 0, "Riptide"));
}

#[test]
fn mandatory_draws_after_movement_or_recycling_cannot_skip_deck_out() {
    use sorcery_engine::engine::DeckChoice;
    for spell in ["Riptide", "Pendragon Legacy"] {
        for atlas in [false, true] {
            let mut state = realm(spell);
            state.players[0].spellbook.clear();
            state.players[0].atlas.clear();
            if atlas {
                state.players[0].atlas.push(card("Valley"));
            }
            if spell == "Riptide" {
                state.sites[12] = Some(Site::played(card("Pond"), 0, 12));
                cast_at(&mut state, 12).unwrap();
            } else {
                cast(&mut state);
                choose(&mut state, 0, DONE);
            }
            let draw = Action::DrawChoice { deck: if atlas { DeckChoice::Atlas } else { DeckChoice::Spellbook } };
            assert_eq!(offered(&state, 0), [draw], "{spell}");
            assert!(!in_cemetery(&state, 0, spell));
            choose(&mut state, 0, draw);
            assert_eq!(state.phase == Phase::Over, !atlas);
            assert_eq!(state.winner, (!atlas).then_some(1));
            assert_eq!(state.players[0].hand.len(), usize::from(atlas));
            assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == card(spell)).count(), 1);
            assert!(!state.has_pending_response());
        }
    }
}

#[test]
fn riptide_only_targets_water_sites() {
    let mut state = realm("Riptide");
    // A Ward can remove a declared target at resolution, but the caster
    // cannot omit the water site to get an independent draw.
    let caster_id = state.players[0].avatar_unit_id;
    let untargeted = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
    assert!(!legal(&state, 0, untargeted));
    assert!(apply(&mut state, 0, untargeted).is_err());
    assert!(!state.has_pending_response());
    assert!(cast_at(&mut state, 12).is_err());
    assert!(state.players[0].hand.contains(&card("Riptide")));
}

// ---------------------------------------------------------------------------
// Gilman House and Sinister Pond
// ---------------------------------------------------------------------------

fn ability(sq: u8, hand_idx: Option<u8>, unit: u16) -> Action {
    Action::ActivateSite { sq, target: match hand_idx {
        Some(index) => SiteTarget::Transform { unit_id: unit, hand_idx: usize::from(index) },
        None => SiteTarget::Unit(unit),
    } }
}

#[test]
fn gilman_house_transforms_a_minion_here_into_a_horrible_hybrids_from_the_collection() {
    let mut state = realm("Zap!");
    state.sites[12] = Some(Site::played(card("Gilman House"), 0, 12));
    state.players[0].collection.extend([card("Horrible Hybrids"), card("Horrible Hybrids")]);
    let victim = spawn(&mut state, "Foot Soldier", 1, 12);
    let elsewhere = spawn(&mut state, "Foot Soldier", 1, 11);
    let avatar = state.players[0].avatar_unit_id;
    assert!(legal(&state, 0, ability(12, None, victim)));
    assert!(!legal(&state, 0, ability(12, None, elsewhere)), "only minions here");
    assert!(!legal(&state, 0, ability(12, None, avatar)), "avatars are not minions");
    choose(&mut state, 0, ability(12, None, victim));
    let unit = &state.units[state.unit_index(victim).unwrap()];
    assert_eq!(unit.card, card("Horrible Hybrids"));
    assert_eq!(unit.controller, 1, "control does not change");
    assert_eq!(unit.owner, 0, "the new card belongs to the player who transformed it");
    assert_eq!(state.players[0].collection, [card("Horrible Hybrids")]);
    // No limit per turn while the collection lasts.
    let second = spawn(&mut state, "Foot Soldier", 0, 12);
    choose(&mut state, 0, ability(12, None, second));
    assert!(state.players[0].collection.is_empty());
    let third = spawn(&mut state, "Foot Soldier", 0, 12);
    assert!(!legal(&state, 0, ability(12, None, third)), "the collection has no more Horrible Hybrids");
}

#[test]
fn a_new_physical_form_keeps_its_owner_when_the_location_choice_resumes() {
    let mut state = realm("Zap!");
    state.sites[6] = Some(Site::played(card("Gilman House"), 0, 6));
    state.players[0].collection.push(card("Horrible Hybrids"));
    let id = spawn(&mut state, "Mountain Giant", 1, 6);
    choose(&mut state, 0, ability(6, None, id));
    let destination = |sq| Action::ChooseDestination { dest: Loc { sq, region: Region::Surface } };
    assert!(!legal(&state, 0, destination(8)));
    assert!(!legal(&state, 1, destination(7)));
    assert_eq!(state.units[state.unit_index(id).unwrap()].owner, 1);
    assert!(state.players[1].banished.is_empty());
    choose(&mut state, 0, destination(7));
    let unit = &state.units[state.unit_index(id).unwrap()];
    assert_eq!((unit.card, unit.sq), (card("Horrible Hybrids"), 7));
    assert_eq!((unit.owner, unit.controller), (0, 1));
    assert_eq!(state.players[1].banished.as_slice(), [card("Mountain Giant")]);
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn gilman_house_needs_four_water_threshold_and_belongs_to_its_controller() {
    let mut state = realm("Zap!");
    state.sites[12] = Some(Site::played(card("Gilman House"), 0, 12));
    state.players[0].collection.push(card("Horrible Hybrids"));
    let victim = spawn(&mut state, "Foot Soldier", 1, 12);
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    assert!(state.thresholds_of(0).water < 4);
    assert!(!legal(&state, 0, ability(12, None, victim)), "not enough water threshold");
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    assert!(legal(&state, 0, ability(12, None, victim)));
    state.sites[12] = Some(Site::played(card("Gilman House"), 1, 12));
    assert!(!legal(&state, 0, ability(12, None, victim)), "the opponent's site is not usable");
}

#[test]
fn sinister_pond_transforms_a_mortal_into_an_evil_minion_from_hand_for_the_cost_difference() {
    let mut state = realm("Mesmer Demon");
    state.sites[12] = Some(Site::played(card("Sinister Pond"), 1, 12));
    let mortal = spawn(&mut state, "Sawbones", 1, 12);
    let before = state.available_mana(0);
    assert!(legal(&state, 0, ability(12, Some(0), mortal)));
    choose(&mut state, 0, ability(12, Some(0), mortal));
    // Mesmer Demon costs 3 and Sawbones 1.
    assert_eq!(before - state.available_mana(0), 2);
    let unit = &state.units[state.unit_index(mortal).unwrap()];
    assert_eq!(unit.card, card("Mesmer Demon"));
    assert_eq!(unit.controller, 1, "the transformed minion keeps its controller");
    assert_eq!(unit.owner, 0);
    assert!(state.players[0].hand.is_empty());
}

// Jormungand "Occupies all outer locations safely". Codex, Transform: the new form "will be carrying that artifact".
// Codex, Carrying Artifacts: "If they ever share no locations, the carried artifact is automatically dropped."
#[test]
fn a_minion_that_becomes_jormungand_drops_what_is_not_on_an_outer_square() {
    for (sq, kept) in [(12u8, false), (10, true)] {
        let mut state = realm("Jormungand");
        state.gain_mana(0, 10);
        state.sites[usize::from(sq)] = Some(Site::played(card("Sinister Pond"), 1, sq));
        let mortal = spawn(&mut state, "Sawbones", 1, sq);
        sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 1, sq, Region::Surface, Some(mortal));
        let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[avatar].sq = sq;
        choose(&mut state, 0, ability(sq, Some(0), mortal));
        let unit = &state.units[state.unit_index(mortal).unwrap()];
        assert_eq!((unit.card, unit.sq), (card("Jormungand"), 0));
        let whip = &state.artifacts[0];
        assert_eq!((whip.sq, whip.carried_by), (sq, kept.then_some(mortal)));
    }
}

// "It occupies all locations it has ever occupied." The Giant becomes the Megamoeba, so it was there already.
#[test]
fn a_giant_that_becomes_megamoeba_keeps_its_locations() {
    let mut state = realm("Shapeshift");
    let giant = spawn(&mut state, "Mountain Giant", 0, 12);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Bull Whip", 0, 18, Region::Surface, Some(giant));
    set_spellbook(&mut state, 0, &["Mesmer Demon", "Megamoeba", "Browse", "Zap!", "Blink", "Zap!"]);
    cast(&mut state);
    choose(&mut state, 0, pull(giant));
    choose(&mut state, 0, name("Megamoeba"));
    let unit = &state.units[state.unit_index(giant).unwrap()];
    assert_eq!(unit.card, card("Megamoeba"));
    let mut squares: Vec<u8> = sorcery_engine::ecs::geometry::locations(&state, unit).map(|at| at.sq).collect();
    squares.sort_unstable();
    assert_eq!(squares, [12, 13, 17, 18]);
    assert_eq!(state.unit_power(unit), 4);
    assert_eq!((state.artifacts[0].sq, state.artifacts[0].carried_by), (18, Some(giant)));
}

#[test]
fn sinister_pond_only_offers_mortals_and_affordable_evil_minions() {
    let mut state = realm("Mesmer Demon");
    state.players[0].hand.push(card("Zap!"));
    state.players[0].hand.push(card("Mesmer Demon"));
    state.sites[12] = Some(Site::played(card("Sinister Pond"), 0, 12));
    let mortal = spawn(&mut state, "Sawbones", 0, 12);
    let beast = spawn(&mut state, "Bosk Troll", 0, 12);
    assert!(!legal(&state, 0, ability(12, Some(1), mortal)), "Zap! is not a minion");
    assert!(!legal(&state, 0, ability(12, Some(2), mortal)), "identical cards are offered once");
    assert!(!legal(&state, 0, ability(12, Some(0), beast)), "a Bosk Troll is not Mortal");
    let spend = state.available_mana(0) - 1;
    assert!(state.pay_mana(0, spend as u8));
    assert!(!legal(&state, 0, ability(12, Some(0), mortal)), "two mana are needed");
}

// ---------------------------------------------------------------------------
// Shapeshift
// ---------------------------------------------------------------------------

fn name(card: &str) -> Action {
    Action::ChooseCard { card: Some(self::card(card)) }
}

#[test]
fn shapeshift_transforms_an_allied_minion_into_a_minion_among_the_next_five_spells() {
    let mut state = realm("Shapeshift");
    let ally = spawn(&mut state, "Foot Soldier", 0, 12);
    let enemy = spawn(&mut state, "Foot Soldier", 1, 13);
    set_spellbook(&mut state, 0, &["Mesmer Demon", "Browse", "Sawbones", "Blink", "Hellhounds", "Zap!"]);
    cast(&mut state);
    assert!(legal(&state, 0, pull(ally)));
    assert!(!legal(&state, 0, pull(enemy)), "allied minions only");
    assert!(!legal(&state, 0, pull(state.players[0].avatar_unit_id)));
    choose(&mut state, 0, pull(ally));
    let look = |s: &GameState, seat: u8| {
        observe(s, seat.try_into().unwrap(), &StaticScriptRegistry::build()).looked_deck
    };
    let own = look(&state, 0).expect("caster sees all five spells");
    assert_eq!(own.source, card("Shapeshift"));
    assert!(!own.bottom_first);
    assert_eq!(names(&own.cards), ["Zap!", "Hellhounds", "Blink", "Sawbones", "Browse"]);
    assert!(look(&state, 1).is_none());
    assert!(legal(&state, 0, name("Hellhounds")));
    assert!(legal(&state, 0, name("Sawbones")));
    assert!(!legal(&state, 0, name("Blink")), "only minions");
    assert!(!legal(&state, 0, name("Mesmer Demon")), "the sixth spell is not looked at");
    choose(&mut state, 0, name("Hellhounds"));
    assert!(look(&state, 0).is_none());
    let unit = &state.units[state.unit_index(ally).unwrap()];
    assert_eq!(unit.card, card("Hellhounds"));
    assert_eq!(unit.owner, 0);
    assert!(in_cemetery(&state, 0, "Shapeshift"));
    // The other four went to the bottom in some order; the sixth spell is on top.
    let book = spellbook(&state, 0);
    assert_eq!(book.len(), 5);
    assert_eq!(book.last().unwrap(), "Mesmer Demon");
    let mut bottom: Vec<_> = book[..4].to_vec();
    bottom.sort();
    assert_eq!(bottom, ["Blink", "Browse", "Sawbones", "Zap!"]);
}

#[test]
fn shapeshift_may_keep_the_minion_as_it_is() {
    let mut state = realm("Shapeshift");
    let ally = spawn(&mut state, "Foot Soldier", 0, 12);
    set_spellbook(&mut state, 0, &["Mesmer Demon", "Browse", "Sawbones", "Blink", "Hellhounds", "Zap!"]);
    cast(&mut state);
    choose(&mut state, 0, pull(ally));
    choose(&mut state, 0, Action::ChooseCard { card: None });
    assert_eq!(state.units[state.unit_index(ally).unwrap()].card, card("Foot Soldier"));
    assert_eq!(spellbook(&state, 0).len(), 6);
    assert_eq!(spellbook(&state, 0).last().unwrap(), "Mesmer Demon");
}

#[test]
fn shapeshift_still_looks_at_the_spells_without_an_allied_minion() {
    let mut state = realm("Shapeshift");
    set_spellbook(&mut state, 0, &["Mesmer Demon", "Hellhounds", "Zap!"]);
    cast(&mut state);
    assert!(!legal(&state, 0, name("Hellhounds")), "there is no minion to transform");
    choose(&mut state, 0, Action::ChooseCard { card: None });
    assert!(in_cemetery(&state, 0, "Shapeshift"));
    assert_eq!(spellbook(&state, 0).len(), 3);
}

// ---------------------------------------------------------------------------
// Symmetric Suffering
// ---------------------------------------------------------------------------

fn carried(state: &mut GameState, name: &str, owner: u8, bearer: u16, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    id
}

fn aura_over(state: &mut GameState, owner: u8, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.auras.push(Aura {
        animation: None,
        copied_from: None,
        mesmerism: None,
        owner,
        id,
        card: card("Blizzard"),
        controller: owner,
        sq_mask: 1 << sq,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });
    id
}

fn sacrifice(id: u16) -> Action {
    Action::ChooseEntity { entity_id: Some(id) }
}

fn match_as(entity_id: u16, kind: SacrificeKind) -> Action {
    Action::ChooseSacrificeType { entity_id, kind }
}

fn aura_alive(state: &GameState, id: u16) -> bool {
    state.auras.iter().any(|aura| aura.id == id)
}

fn artifact_alive(state: &GameState, id: u16) -> bool {
    state.artifacts.iter().any(|artifact| artifact.id == id)
}

#[test]
fn symmetric_suffering_makes_the_opponent_sacrifice_a_matching_minion_artifact_and_aura() {
    let mut state = realm("Symmetric Suffering");
    let mine = spawn(&mut state, "Foot Soldier", 0, 11);
    let spare = spawn(&mut state, "Bosk Troll", 0, 12);
    let my_lance = carried(&mut state, "Lance", 0, spare, 12);
    let my_aura = aura_over(&mut state, 0, 13);
    let theirs = spawn(&mut state, "Foot Soldier", 1, 16);
    let their_other = spawn(&mut state, "Bosk Troll", 1, 17);
    let their_lance = carried(&mut state, "Lance", 1, their_other, 17);
    let their_aura = aura_over(&mut state, 1, 18);
    sorcery_engine::effects::grant_ward(&mut state, mine);
    sorcery_engine::effects::grant_ward(&mut state, their_other);
    cast(&mut state);
    // Minion, then artifact, then aura.
    assert!(legal(&state, 0, sacrifice(mine)));
    assert!(!legal(&state, 0, sacrifice(theirs)), "only your own minions");
    assert!(!legal(&state, 0, sacrifice(state.players[0].avatar_unit_id)));
    choose(&mut state, 0, sacrifice(mine));
    assert!(legal(&state, 0, sacrifice(my_lance)));
    assert!(!legal(&state, 0, sacrifice(their_lance)));
    choose(&mut state, 0, sacrifice(my_lance));
    assert!(legal(&state, 0, sacrifice(my_aura)));
    choose(&mut state, 0, sacrifice(my_aura));
    // The opponent now sacrifices one of each type.
    assert!(offered(&state, 0).is_empty());
    assert!(legal(&state, 1, sacrifice(theirs)));
    assert!(legal(&state, 1, sacrifice(their_other)));
    assert!(!legal(&state, 1, sacrifice(state.players[1].avatar_unit_id)));
    choose(&mut state, 1, sacrifice(their_other));
    choose(&mut state, 1, sacrifice(their_lance));
    choose(&mut state, 1, sacrifice(their_aura));
    assert!(in_cemetery(&state, 0, "Symmetric Suffering"));
    assert!(state.unit_index(mine).is_none());
    assert!(state.unit_index(their_other).is_none());
    assert!(state.unit_index(spare).is_some() && state.unit_index(theirs).is_some());
    assert!(!artifact_alive(&state, my_lance) && !artifact_alive(&state, their_lance));
    assert!(!aura_alive(&state, my_aura) && !aura_alive(&state, their_aura));
}

#[test]
fn symmetric_suffering_sacrifices_nothing_for_types_the_caster_skips() {
    let mut state = realm("Symmetric Suffering");
    let mine = spawn(&mut state, "Foot Soldier", 0, 11);
    let theirs = spawn(&mut state, "Foot Soldier", 1, 16);
    let their_aura = aura_over(&mut state, 1, 18);
    let my_aura = aura_over(&mut state, 0, 13);
    cast(&mut state);
    // The caster has no artifact, so only the minion and the aura are asked about.
    choose(&mut state, 0, Action::ChooseEntity { entity_id: None });
    // Only the aura is sacrificed, so the opponent's minion survives.
    choose(&mut state, 0, sacrifice(my_aura));
    assert!(offered(&state, 0).is_empty());
    choose(&mut state, 1, sacrifice(their_aura));
    assert!(in_cemetery(&state, 0, "Symmetric Suffering"));
    assert!(state.unit_index(mine).is_some() && state.unit_index(theirs).is_some());
    assert!(!aura_alive(&state, my_aura) && !aura_alive(&state, their_aura));
}

#[test]
fn symmetric_suffering_opponent_without_the_type_sacrifices_nothing_for_it() {
    let mut state = realm("Symmetric Suffering");
    let mine = spawn(&mut state, "Foot Soldier", 0, 11);
    let bearer = spawn(&mut state, "Foot Soldier", 0, 12);
    let my_lance = carried(&mut state, "Lance", 0, bearer, 12);
    let theirs = spawn(&mut state, "Foot Soldier", 1, 16);
    cast(&mut state);
    choose(&mut state, 0, sacrifice(mine));
    choose(&mut state, 0, sacrifice(my_lance));
    // No auras to offer, so the caster is not asked about them. The opponent has no artifact.
    choose(&mut state, 1, sacrifice(theirs));
    assert!(in_cemetery(&state, 0, "Symmetric Suffering"));
    assert!(state.unit_index(theirs).is_none());
    assert!(!artifact_alive(&state, my_lance));
}

#[test]
fn symmetric_suffering_lets_the_caster_pick_which_type_of_an_automaton_is_matched() {
    let mut state = realm("Symmetric Suffering");
    let golem = summon_token_at(&mut state, "Tombstone Wardens", 0, 11, Region::Surface).unwrap();
    let theirs = spawn(&mut state, "Foot Soldier", 1, 16);
    let their_bearer = spawn(&mut state, "Bosk Troll", 1, 17);
    let their_lance = carried(&mut state, "Lance", 1, their_bearer, 17);
    cast(&mut state);
    assert_eq!(
        state.choice_purpose(sacrifice(golem)),
        Some(ChoicePurpose::OfferSacrifice { kind: SacrificeKind::Minion })
    );
    choose(&mut state, 0, sacrifice(golem));
    assert!(legal(&state, 0, match_as(golem, SacrificeKind::Minion)));
    let requested = match_as(golem, SacrificeKind::Artifact);
    assert!(legal(&state, 0, requested));
    assert!(!legal(&state, 0, slot(1)));
    assert!(!legal(&state, 0, match_as(golem, SacrificeKind::Aura)));
    assert_eq!(state.pending_choice_source(Player::P0, requested), Some(card("Symmetric Suffering")));
    assert_eq!(state.pending_choice_source(Player::P1, requested), None);
    choose(&mut state, 0, requested);
    assert_eq!(
        state.choice_purpose(sacrifice(their_lance)),
        Some(ChoicePurpose::MatchSacrifice { kind: SacrificeKind::Artifact })
    );
    assert!(legal(&state, 1, sacrifice(their_lance)));
    assert!(!legal(&state, 1, sacrifice(theirs)), "an artifact was asked for, not a minion");
    choose(&mut state, 1, sacrifice(their_lance));
    assert!(state.unit_index(golem).is_none());
    assert!(!artifact_alive(&state, their_lance));
    assert!(state.unit_index(theirs).is_some() && state.unit_index(their_bearer).is_some());
}

#[test]
fn symmetric_suffering_lets_the_caster_pick_which_type_of_an_animated_aura_is_matched() {
    let mut state = realm("Symmetric Suffering");
    let animated = spawn(&mut state, "Foot Soldier", 0, 11);
    state.auras.push(Aura {
        animation: Some(0),
        copied_from: None,
        mesmerism: None,
        owner: 0,
        id: animated,
        card: card("Blizzard"),
        controller: 0,
        sq_mask: 1 << 11,
        entered_turn: 1,
        entered_at: 1,
        border: None,
    });
    let theirs = spawn(&mut state, "Foot Soldier", 1, 16);
    let their_aura = aura_over(&mut state, 1, 18);
    cast(&mut state);
    choose(&mut state, 0, sacrifice(animated));
    assert!(offered(&state, 0).iter().all(|a| !matches!(a, Action::ChooseGenesisTarget { id: Some(id), .. } if *id == animated)),
        "the same card is not offered again for the aura slot");
    assert!(legal(&state, 0, match_as(animated, SacrificeKind::Minion)));
    let requested = match_as(animated, SacrificeKind::Aura);
    assert!(legal(&state, 0, requested));
    assert!(!legal(&state, 0, slot(1)));
    assert!(!legal(&state, 0, match_as(animated, SacrificeKind::Artifact)));
    assert_eq!(state.pending_choice_source(Player::P0, requested), Some(card("Symmetric Suffering")));
    assert_eq!(state.pending_choice_source(Player::P1, requested), None);
    choose(&mut state, 0, requested);
    assert!(legal(&state, 1, sacrifice(their_aura)));
    assert!(!legal(&state, 1, sacrifice(theirs)), "an aura was asked for, not a minion");
    choose(&mut state, 1, sacrifice(their_aura));
    assert!(state.unit_index(animated).is_none());
    assert!(!aura_alive(&state, animated) && !aura_alive(&state, their_aura));
    assert!(state.unit_index(theirs).is_some());
}

// ---------------------------------------------------------------------------
// Bind Evil
// ---------------------------------------------------------------------------

fn cast_on(state: &mut GameState, unit: u16) -> Result<(), &'static str> {
    let caster_id = state.players[0].avatar_unit_id;
    apply(state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(unit) })
}

fn release(spellcaster: u16, bound: u16) -> Action {
    Action::ActivateAbility {
        source_id: spellcaster,
        ability: Activation::FreeCaptive { unit_id: bound, restraint: Restraint::Binding },
    }
}

fn disabled(state: &GameState, id: u16) -> bool {
    state.units[state.unit_index(id).unwrap()].is_disabled()
}

#[test]
fn bind_evil_disables_a_nearby_evil_minion_until_an_adjacent_spellcaster_taps_to_release_it() {
    let mut state = realm("Bind Evil");
    // Diagonal to the avatar on square 0: nearby but not adjacent.
    let imp = spawn(&mut state, "Vile Imp", 1, 6);
    let wizard = veteran(&mut state, "Apprentice Wizard", 0, 1);
    let bystander = veteran(&mut state, "Foot Soldier", 0, 5);
    cast_on(&mut state, imp).unwrap();
    assert!(disabled(&state, imp));
    assert!(in_cemetery(&state, 0, "Bind Evil"));
    // The avatar is a Spellcaster but is not adjacent; the Wizard on square 1 is.
    assert!(!legal(&state, 0, release(state.players[0].avatar_unit_id, imp)));
    assert!(!legal(&state, 0, release(bystander, imp)), "a Foot Soldier is not a Spellcaster");
    assert!(legal(&state, 0, release(wizard, imp)));
    let wrong = Action::activate(wizard, Activation::FreeCaptive { unit_id: imp, restraint: Restraint::Cocoon });
    assert!(!legal(&state, 0, wrong));
    assert!(apply(&mut state, 0, wrong).is_err());
    assert!(disabled(&state, imp));
    assert!(legal(&state, 0, release(wizard, imp)));
    choose(&mut state, 0, release(wizard, imp));
    assert!(!disabled(&state, imp));
    assert!(state.units[state.unit_index(wizard).unwrap()].tapped);
    assert!(!legal(&state, 0, release(wizard, imp)), "nothing is left to release");
}

#[test]
fn bind_evil_lasts_until_released_even_across_turns() {
    let mut state = realm("Bind Evil");
    let imp = spawn(&mut state, "Vile Imp", 1, 1);
    cast_on(&mut state, imp).unwrap();
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert!(disabled(&state, imp));
}

#[test]
fn bind_evil_only_targets_nearby_evil_minions() {
    let mut state = realm("Bind Evil");
    let far_imp = spawn(&mut state, "Vile Imp", 1, 12);
    let near_soldier = spawn(&mut state, "Foot Soldier", 1, 1);
    assert!(cast_on(&mut state, far_imp).is_err(), "too far away");
    assert!(cast_on(&mut state, near_soldier).is_err(), "not Evil");
    assert!(state.players[0].hand.contains(&card("Bind Evil")));
}

// ---------------------------------------------------------------------------
// Dream-Quest

fn wake(unit_id: u16, wake: bool) -> Action {
    Action::ChooseWake { unit_id, wake }
}
// ---------------------------------------------------------------------------

/// End the turn of each player in turn and answer anything that is asked of player 0.
fn next_turn_of_player_zero(state: &mut GameState) {
    apply(state, 0, Action::EndTurn).unwrap();
    apply(state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(state, 1, Action::EndTurn).unwrap();
}

#[test]
fn dream_quest_puts_an_allied_spellcaster_to_sleep_and_wakes_it_to_search_the_spellbook() {
    let mut state = realm("Dream-Quest");
    let wizard = veteran(&mut state, "Apprentice Wizard", 0, 1);
    let soldier = veteran(&mut state, "Foot Soldier", 0, 5);
    set_spellbook(&mut state, 0, &["Firebolts", "Blink", "Zap!", "Browse"]);
    cast(&mut state);
    assert!(legal(&state, 0, pull(wizard)));
    assert!(!legal(&state, 0, pull(soldier)), "a Foot Soldier is not a Spellcaster");
    choose(&mut state, 0, pull(wizard));
    assert!(state.units[state.unit_index(wizard).unwrap()].is_asleep());
    assert!(disabled(&state, wizard));
    next_turn_of_player_zero(&mut state);
    // At the start of the next turn the caster may wake the sleeper.
    assert!(legal(&state, 0, wake(wizard, false)) && legal(&state, 0, wake(wizard, true)));
    choose(&mut state, 0, wake(wizard, true));
    assert!(!state.units[state.unit_index(wizard).unwrap()].is_asleep());
    for name in ["Firebolts", "Blink", "Zap!", "Browse"] {
        assert!(legal(&state, 0, Action::ChooseCard { card: Some(card(name)) }), "{name}");
    }
    let before = state.players[0].hand.len();
    choose(&mut state, 0, Action::ChooseCard { card: Some(card("Firebolts")) });
    assert_eq!(state.players[0].hand.len(), before + 1);
    assert!(state.players[0].hand.contains(&card("Firebolts")));
    assert_eq!(state.players[0].spellbook.len(), 3, "one card left the spellbook");
}

#[test]
fn dream_quest_sleeper_that_is_left_alone_stays_asleep() {
    let mut state = realm("Dream-Quest");
    let wizard = veteran(&mut state, "Apprentice Wizard", 0, 1);
    cast(&mut state);
    choose(&mut state, 0, pull(wizard));
    next_turn_of_player_zero(&mut state);
    choose(&mut state, 0, wake(wizard, false));
    assert!(state.units[state.unit_index(wizard).unwrap()].is_asleep());
    assert!(disabled(&state, wizard));
}

#[test]
fn dream_quest_does_not_offer_to_wake_a_unit_that_is_no_longer_asleep() {
    let mut state = realm("Dream-Quest");
    let wizard = veteran(&mut state, "Apprentice Wizard", 0, 1);
    cast(&mut state);
    choose(&mut state, 0, pull(wizard));
    let index = state.unit_index(wizard).unwrap();
    state.units[index].wake();
    next_turn_of_player_zero(&mut state);
    assert!(!legal(&state, 0, wake(wizard, true)));
}

#[test]
fn a_later_sleep_cannot_reactivate_the_dream_quest_search() {
    let mut state = realm("Dream-Quest");
    let wizard = veteran(&mut state, "Merlin", 0, 1);
    cast(&mut state);
    choose(&mut state, 0, pull(wizard));
    let i = state.unit_index(wizard).unwrap();
    assert!(state.units[i].is_asleep());
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, wizard, 1);
    assert!(!state.units[i].is_asleep());

    let caster_id = state.players[0].avatar_unit_id;
    state.players[0].hand.push(card("Sleep"));
    choose(&mut state, 0, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: Some(wizard),
    });
    assert!(state.units[i].is_asleep());
    next_turn_of_player_zero(&mut state);
    assert!(!legal(&state, 0, wake(wizard, true)));
    assert!(!legal(&state, 0, wake(wizard, false)));
    assert!(state.units[state.unit_index(wizard).unwrap()].is_asleep());
}

#[test]
fn dream_quest_has_no_effect_on_an_avatar() {
    let mut state = realm("Dream-Quest");
    let avatar = state.players[0].avatar_unit_id;
    cast(&mut state);
    choose(&mut state, 0, pull(avatar));
    assert!(!state.units[state.unit_index(avatar).unwrap()].is_asleep());
    next_turn_of_player_zero(&mut state);
    assert!(!legal(&state, 0, wake(avatar, true)));
}

// ---------------------------------------------------------------------------
// Monstermorphosis
// ---------------------------------------------------------------------------

#[test]
fn monstermorphosis_disables_a_nearby_minion_and_transforms_it_into_a_monster_from_hand_next_turn() {
    let mut state = realm("Monstermorphosis");
    state.players[0].hand.push(card("Aethermoeba"));
    state.players[0].hand.push(card("Zap!"));
    let victim = spawn(&mut state, "Foot Soldier", 1, 1);
    cast_on(&mut state, victim).unwrap();
    assert!(disabled(&state, victim));
    next_turn_of_player_zero(&mut state);
    // Only the Monster in hand is offered, and Horrible Hybrids if the collection has one.
    let monster_idx = state.players[0].hand.iter().position(|&c| c == card("Aethermoeba")).unwrap();
    let zap_idx = state.players[0].hand.iter().position(|&c| c == card("Zap!")).unwrap();
    assert!(legal(&state, 0, Action::ChooseHandCard { choice: HandChoice::Transform { unit_id: victim, hand_idx: monster_idx } }));
    assert!(!legal(&state, 0, Action::ChooseHandCard { choice: HandChoice::Transform { unit_id: victim, hand_idx: zap_idx } }), "Zap! is not a Monster");
    assert!(legal(&state, 0, Action::ChooseCard { card: None }));
    assert!(!legal(&state, 0, Action::ChooseCard { card: Some(card("Horrible Hybrids")) }));
    choose(&mut state, 0, Action::ChooseHandCard { choice: HandChoice::Transform { unit_id: victim, hand_idx: monster_idx } });
    let unit = &state.units[state.unit_index(victim).unwrap()];
    assert_eq!(unit.card, card("Aethermoeba"));
    assert_eq!(unit.controller, 1, "control does not change");
    assert_eq!(unit.owner, 0);
    assert!(!state.players[0].hand.contains(&card("Aethermoeba")));
}

#[test]
fn monstermorphosis_may_use_horrible_hybrids_from_the_collection_or_decline() {
    let mut state = realm("Monstermorphosis");
    state.players[0].collection.push(card("Horrible Hybrids"));
    let victim = spawn(&mut state, "Foot Soldier", 1, 1);
    let other = spawn(&mut state, "Foot Soldier", 1, 5);
    cast_on(&mut state, victim).unwrap();
    assert!(!disabled(&state, other));
    next_turn_of_player_zero(&mut state);
    assert!(!disabled(&state, victim), "the disable ended as the turn began");
    choose(&mut state, 0, Action::ChooseCard { card: Some(card("Horrible Hybrids")) });
    assert_eq!(state.units[state.unit_index(victim).unwrap()].card, card("Horrible Hybrids"));
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn monstermorphosis_declined_leaves_the_minion_as_it_is() {
    let mut state = realm("Monstermorphosis");
    state.players[0].collection.push(card("Horrible Hybrids"));
    let victim = spawn(&mut state, "Foot Soldier", 1, 1);
    cast_on(&mut state, victim).unwrap();
    next_turn_of_player_zero(&mut state);
    choose(&mut state, 0, Action::ChooseCard { card: None });
    assert_eq!(state.units[state.unit_index(victim).unwrap()].card, card("Foot Soldier"));
    assert_eq!(state.players[0].collection, [card("Horrible Hybrids")]);
    assert!(legal(&state, 0, draw_spellbook()), "the turn carries on to the draw");
}

#[cfg(feature = "serde")]
fn refuse_unchanged(state: &mut GameState, seat: u8, action: Action) {
    use sorcery_engine::ecs::snapshot::{attempt, capture};
    let registry = StaticScriptRegistry::build();
    let view = |s: &GameState| (capture(s), [0, 1].map(|p| observe(s, p.try_into().unwrap(), &registry)));
    let before = view(state);
    let result = attempt(state, 0, seat, action, &registry);
    assert_eq!(result["result"]["variant"], "Refused");
    assert!(result["random"].as_array().unwrap().is_empty());
    assert_eq!(view(state), before);
}

#[cfg(feature = "serde")]
#[test]
fn browse_duplicate_slots_reject_stale_choices_and_replay_in_order() {
    use sorcery_engine::ecs::snapshot::capture;
    let mut s = realm("Browse");
    set_spellbook(&mut s, 0, &["Zap!", "Blink", "Zap!"]);
    let mut replay = s.clone();
    cast(&mut s);
    assert_eq!(offered(&s, 0), [slot(0), slot(1)]);
    assert!(offered(&s, 1).is_empty());
    let view = |s: &GameState, seat: u8| observe(s, seat.try_into().unwrap(), &StaticScriptRegistry::build());
    let own = view(&s, 0).looked_deck.unwrap();
    assert_eq!(own.source, card("Browse"));
    assert_eq!(names(&own.cards), ["Zap!", "Blink", "Zap!"]);
    let mut other = replay.clone();
    set_spellbook(&mut other, 0, &["Blink", "Zap!", "Zap!"]);
    cast(&mut other);
    assert_ne!(view(&s, 0), view(&other, 0));
    assert_eq!(view(&s, 1), view(&other, 1));
    assert!(view(&s, 1).looked_deck.is_none());
    refuse_unchanged(&mut s, 1, slot(0));
    refuse_unchanged(&mut s, 0, slot(2));
    let mut stale = s.clone();
    stale.players[0].spellbook.pop();
    refuse_unchanged(&mut stale, 0, slot(1));
    let mut copy = s.clone();
    cast(&mut replay);
    for branch in [&mut s, &mut copy, &mut replay] {
        choose(branch, 0, slot(0));
        assert_eq!(names(&view(branch, 0).looked_deck.unwrap().cards), ["Blink", "Zap!"]);
        assert!(view(branch, 1).looked_deck.is_none());
        choose(branch, 0, slot(1));
        assert!(view(branch, 0).looked_deck.is_none());
        assert_eq!(spellbook(branch, 0), ["Blink", "Zap!"]);
    }
    assert_eq!(capture(&s), capture(&copy));
    assert_eq!(capture(&s), capture(&replay));
}

#[cfg(feature = "serde")]
#[test]
fn dream_quest_validates_sleep_and_search_before_consuming_the_prompt() {
    use sorcery_engine::ecs::snapshot::capture;
    let mut s = realm("Dream-Quest");
    let id = veteran(&mut s, "Apprentice Wizard", 0, 1);
    set_spellbook(&mut s, 0, &["Browse", "Zap!", "Blink", "Zap!"]);
    cast(&mut s);
    choose(&mut s, 0, pull(id));
    let mut replay = s.clone();
    next_turn_of_player_zero(&mut s);
    let mut stale = s.clone();
    let index = stale.unit_index(id).unwrap();
    stale.units[index].wake();
    refuse_unchanged(&mut stale, 0, wake(id, true));
    assert_eq!(offered(&s, 0), [wake(id, false), wake(id, true)]);
    refuse_unchanged(&mut s, 0, slot(1));
    refuse_unchanged(&mut s, 0, wake(id + 1, true));
    refuse_unchanged(&mut s, 1, wake(id, true));
    choose(&mut s, 0, wake(id, true));
    let take = |name| Action::ChooseCard { card: Some(card(name)) };
    assert_eq!(offered(&s, 0), [take("Browse"), take("Zap!"), take("Blink")]);
    assert!(offered(&s, 1).is_empty());
    let view = |s: &GameState, seat: u8| observe(s, seat.try_into().unwrap(), &StaticScriptRegistry::build());
    let mut shuffled = replay.clone();
    set_spellbook(&mut shuffled, 0, &["Blink", "Zap!", "Browse", "Zap!"]);
    next_turn_of_player_zero(&mut shuffled);
    choose(&mut shuffled, 0, wake(id, true));
    assert!(view(&s, 0).looked_deck.is_none());
    assert!(view(&s, 1).visible_choices.is_empty());
    for player in [0, 1] {
        assert_eq!(view(&s, player), view(&shuffled, player));
    }
    s.sites[19] = Some(Site::played(card("Haystack"), 1, 19));
    refuse_unchanged(&mut s, 0, take("Browse"));
    let mut copy = s.clone();
    next_turn_of_player_zero(&mut replay);
    choose(&mut replay, 0, wake(id, true));
    replay.sites[19] = Some(Site::played(card("Haystack"), 1, 19));
    for branch in [&mut s, &mut copy, &mut replay] {
        choose(branch, 0, take("Zap!"));
        assert_eq!(branch.players[0].spellbook.len(), 3);
    }
    assert_eq!(capture(&s), capture(&copy));
    assert_eq!(capture(&s), capture(&replay));
}

#[cfg(feature = "serde")]
#[test]
fn dream_quest_replays_from_deal_and_removed_targets_cannot_claim_a_wake() {
    use sorcery_engine::ecs::snapshot::capture;
    for remove in [false, true] {
        let replay = || {
            let mut state = realm("Dream-Quest");
            let id = veteran(&mut state, "Merlin", 0, 1);
            cast(&mut state);
            choose(&mut state, 0, pull(id));
            let scheduled = capture(&state);
            if remove {
                sorcery_engine::effects::banish_minion(&mut state, id, false);
                assert!(state.unit_index(id).is_none());
            }
            next_turn_of_player_zero(&mut state);
            let boundary = capture(&state);
            if remove {
                assert!(!legal(&state, 0, wake(id, true)));
                assert!(!legal(&state, 0, wake(id, false)));
            } else {
                refuse_unchanged(&mut state, 1, wake(id, true));
                choose(&mut state, 0, wake(id, false));
                assert!(state.units[state.unit_index(id).unwrap()].is_asleep());
            }
            refuse_unchanged(&mut state, 0, wake(id, true));
            [scheduled, boundary, capture(&state)]
        };
        assert_eq!(replay(), replay());
    }
}

#[test]
fn feast_pays_once_or_searches_only_hand_and_book() {
    for pay in [false, true] {
        let mut state = realm("Feast for Crows");
        state.sites[2] = Some(Site::played(card("Bureau of Occult Control"), 1, 2));
        state.players[1].hand = vec![card("Zap!"), card("Blink")];
        state.players[1].cemetery.extend([card("Zap!"), card("Zap!")]);
        set_spellbook(&mut state, 1, &["Zap!", "Blink"]);
        cast(&mut state);
        let before = state.available_mana(0);
        choose(&mut state, 0, Action::ChoosePayment { pay });
        choose(&mut state, 0, pick("Zap!"));
        assert_eq!(state.available_mana(0), before - 2 * u16::from(pay));
        assert_eq!(state.players[1].cemetery.len(), if pay { 0 } else { 2 });
        assert_eq!(state.players[1].banished.len(), if pay { 4 } else { 2 });
        assert_eq!(state.players[1].hand, [card("Blink")]);
        assert_eq!(state.players[1].spellbook.as_slice(), [card("Blink")]);
    }
}

#[test]
fn feast_respects_swapped_cemetery_protection_and_physical_custody() {
    for protected in [true, false] {
        let mut state = realm("Feast for Crows");
        state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 0, 2));
        if protected {
            for sq in 14..=16 {
                state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
            }
            state.sites[17] = Some(Site::played(card("Wormelow Tump"), 1, 17));
        }
        for player in &mut state.players {
            player.cemetery.push(card("Blink"));
        }
        state.players[1].hand.clear();
        cast(&mut state);
        choose(&mut state, 0, pick("Blink"));
        assert!(in_cemetery(&state, 1, "Blink"));
        assert_eq!(in_cemetery(&state, 0, "Blink"), protected);
        assert_eq!(state.players[0].banished.contains(&card("Blink")), !protected);
    }
}

#[test]
fn legacy_recycles_from_the_controlled_cemetery_into_the_owners_decks() {
    let mut state = realm("Pendragon Legacy");
    state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 0, 2));
    state.players[1].cemetery.extend([card("King Arthur"), card("Altar of Malachai")]);
    state.players[0].cemetery.push(card("Sir Lancelot"));
    cast(&mut state);
    assert!(!legal(&state, 0, cemetery_idx(0)));
    for index in [0, 1] {
        choose(&mut state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index }) });
    }
    choose(&mut state, 0, DONE);
    assert!(state.players[1].spellbook.contains(&card("King Arthur")));
    assert!(state.players[1].atlas.contains(&card("Altar of Malachai")));
    assert!(state.players[1].cemetery.is_empty());
    assert!(in_cemetery(&state, 0, "Sir Lancelot"));
    choose(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn wrong_chooser_and_invalid_reply_have_distinct_errors() {
    use sorcery_engine::game::ActionError;
    let mut state = realm("Riptide");
    let id = state.players[0].avatar_unit_id;
    cast_at(&mut state, 1).unwrap();
    assert!(matches!(state.apply(Player::P1, pull(id)), Err(ActionError::WrongPlayer(_))));
    assert!(matches!(state.apply(Player::P0, Action::KeepHand), Err(ActionError::InvalidChoice(_))));
    state.apply(Player::P0, pull(id)).unwrap();
    assert!(state.actions(Player::P0).contains(&draw_spellbook()));
}
