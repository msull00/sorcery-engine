use sorcery_engine::engine::CostChoice;
use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, CemeteryCard};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

const DONE: Action = Action::ChooseCost { choice: CostChoice::Finish };
const ALTERNATIVE: Action = Action::ChooseCost { choice: CostChoice::DiscardRandom };

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

/// Squares 0-3 are water, 4-6 air, 7-9 fire and the rest earth, with every threshold met.
fn realm(hand: &[&str]) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card("Elementalist"),
        spellbook: vec![card("Zap!"); 10],
        atlas: vec![card("Valley"); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand = hand.iter().map(|name| card(name)).collect();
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

fn offered(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_without_hooks(state, player)
}

fn legal(state: &GameState, player: u8, action: Action) -> bool {
    offered(state, player).contains(&action)
}

fn choose(state: &mut GameState, player: u8, action: Action) {
    assert!(legal(state, player, action), "expected {action:?} to be offered");
    apply(state, player, action).unwrap();
}

fn spend_all_mana(state: &mut GameState) {
    let left = state.available_mana(0);
    assert!(state.pay_mana(0, left as u8));
}

/// Leave the active player exactly `amount` mana to spend.
fn set_mana(state: &mut GameState, amount: u8) {
    spend_all_mana(state);
    state.gain_mana(0, amount);
}

/// The unit-choice replies a declaration currently offers, lowest id first.
fn unit_replies(state: &GameState) -> Vec<u16> {
    let mut ids: Vec<u16> = offered(state, 0)
        .into_iter()
        .filter_map(|action| match action {
            Action::ChooseUnit { unit_id } => Some(unit_id),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn alive(state: &GameState, id: u16) -> bool {
    state.unit_index(id).is_some()
}

fn spawn(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    summon_token_at(state, name, owner, sq, Region::Surface).unwrap()
}

/// The hand-cast of the minion in hand slot 0 onto `sq`, if it is offered.
fn summon_at(state: &GameState, sq: u8) -> Option<Action> {
    offered(state, 0).into_iter().find(|action| match *action {
        Action::CastMinion { hand_idx: 0, sq: at, region: Region::Surface } => at == sq,
        Action::CastMinionWithCaster { hand_idx: 0, sq: at, region: Region::Surface, .. } => at == sq,
        _ => false,
    })
}

fn minion_on(state: &GameState, name: &str) -> Option<u16> {
    state.units.iter().find(|unit| unit.card == card(name) || unit.physical_card() == card(name)).map(|unit| unit.id)
}

// ---------------------------------------------------------------------------
// Aramos Mercenaries: a random discard in place of the mana cost
// ---------------------------------------------------------------------------

#[test]
fn aramos_without_mana_is_offered_only_when_another_card_can_be_discarded() {
    let mut alone = realm(&["Aramos Mercenaries"]);
    spend_all_mana(&mut alone);
    assert!(summon_at(&alone, 0).is_none(), "nothing to discard");

    let mut backed = realm(&["Aramos Mercenaries", "Zap!"]);
    spend_all_mana(&mut backed);
    assert!(summon_at(&backed, 0).is_some());
}

#[test]
fn aramos_reserves_only_the_cast_occurrence_from_two_equal_hand_cards() {
    let mut state = realm(&["Aramos Mercenaries", "Aramos Mercenaries"]);
    spend_all_mana(&mut state);
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(offered(&state, 0), vec![ALTERNATIVE]);
    choose(&mut state, 0, ALTERNATIVE);
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Aramos Mercenaries")]);
    assert!(minion_on(&state, "Aramos Mercenaries").is_some());
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn aramos_alternative_discards_a_random_card_and_pays_no_mana() {
    let mut state = realm(&["Aramos Mercenaries", "Zap!", "Blink"]);
    spend_all_mana(&mut state);
    let cast = summon_at(&state, 0).expect("the alternative cost makes the cast affordable");
    apply(&mut state, 0, cast).unwrap();
    // The declaration is open: only the alternative is offered, since three mana is not available.
    assert_eq!(offered(&state, 0), vec![ALTERNATIVE]);
    assert!(minion_on(&state, "Aramos Mercenaries").is_none(), "nothing is paid before the declaration ends");
    choose(&mut state, 0, ALTERNATIVE);
    assert!(minion_on(&state, "Aramos Mercenaries").is_some());
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(state.players[0].cemetery.len(), 1);
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn aramos_can_still_be_cast_for_mana_with_the_hand_untouched() {
    let mut state = realm(&["Aramos Mercenaries", "Zap!"]);
    let before = state.available_mana(0);
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    let options = offered(&state, 0);
    assert!(options.contains(&DONE) && options.contains(&ALTERNATIVE));
    let registry = StaticScriptRegistry::build();
    let viewer = 0u8.try_into().unwrap();
    let observed = sorcery_engine::ecs::observation::observe_for_policy(&state, viewer, &registry);
    assert_eq!(observed.visible_choices, options);
    assert!(observed.random.is_none());
    assert_eq!(observed.choice_purpose, Some(sorcery_engine::engine::ChoicePurpose::DeclareCost));
    let opponent = sorcery_engine::ecs::observation::observe_for_policy(&state, 1u8.try_into().unwrap(), &registry);
    assert!(opponent.visible_choices.is_empty());
    assert_eq!(opponent.choice_purpose, None);
    assert_eq!(state.pending_choice_source(0, ALTERNATIVE), Some(card("Aramos Mercenaries")));
    assert_eq!(state.pending_choice_source(1, ALTERNATIVE), None);
    let frozen = format!("{state:?}");
    for invalid in [
        Action::ChooseCost { choice: CostChoice::PayLife { amount: 4 } },
        Action::ChooseRandomOutcome { outcome: u16::MAX },
        Action::ChooseRandomOutcome { outcome: u16::MAX - 1 },
    ] {
        assert!(apply(&mut state, 0, invalid).is_err());
        assert_eq!(format!("{state:?}"), frozen);
    }
    let mut alternate = state.clone();
    choose(&mut alternate, 0, ALTERNATIVE);
    assert!(alternate.players[0].hand.is_empty());
    assert_eq!(alternate.available_mana(0), before);
    assert_eq!(offered(&state, 0), options);
    choose(&mut state, 0, DONE);
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(state.available_mana(0), before - 3);
    assert!(minion_on(&state, "Aramos Mercenaries").is_some());
}

#[test]
fn aramos_alternative_still_needs_its_thresholds() {
    let mut state = realm(&["Aramos Mercenaries", "Zap!"]);
    for slot in state.sites.iter_mut() {
        *slot = None;
    }
    spend_all_mana(&mut state);
    assert!(summon_at(&state, 0).is_none());
}

// ---------------------------------------------------------------------------
// Gnarled Wendigo: 2 less for each minion sacrificed at its summoning location
// ---------------------------------------------------------------------------

#[test]
fn wendigo_is_offered_only_where_enough_minions_can_be_sacrificed() {
    let mut state = realm(&["Gnarled Wendigo"]);
    set_mana(&mut state, 2);
    assert!(summon_at(&state, 0).is_none(), "six mana with no sacrifice available");
    spawn(&mut state, "Frog", 0, 0);
    assert!(summon_at(&state, 0).is_none(), "one sacrifice leaves a cost of four");
    spawn(&mut state, "Frog", 0, 0);
    assert!(summon_at(&state, 0).is_some());
}

#[test]
fn wendigo_sacrifices_only_allied_minions_at_its_location_and_pays_the_reduced_cost() {
    let mut state = realm(&["Gnarled Wendigo"]);
    set_mana(&mut state, 2);
    let near = spawn(&mut state, "Frog", 0, 0);
    let far = spawn(&mut state, "Frog", 0, 1);
    let enemy = spawn(&mut state, "Frog", 1, 0);
    let other = spawn(&mut state, "Serava Townsfolk", 0, 0);
    let cast = summon_at(&state, 0).unwrap();
    let mut flexible = state.clone();
    set_mana(&mut flexible, 4);
    apply(&mut flexible, 0, cast).unwrap();
    assert_eq!(unit_replies(&flexible), vec![near, other], "only allied minions at the location, not the Avatar");
    apply(&mut state, 0, cast).unwrap();
    let mut here = [near, other];
    here.sort_unstable();
    assert_eq!(unit_replies(&state), vec![here[0]], "both sacrifices must remain reachable");
    assert!(apply(&mut state, 0, Action::ChooseUnit { unit_id: here[1] }).is_err());
    // Each set is reached in one order, so the second pick is the remaining ally.
    choose(&mut state, 0, Action::ChooseUnit { unit_id: here[0] });
    assert_eq!(unit_replies(&state), vec![here[1]]);
    assert!(!legal(&state, 0, DONE), "a cost of four is not affordable");
    choose(&mut state, 0, Action::ChooseUnit { unit_id: here[1] });
    // Nothing is left to sacrifice and the cost is affordable, so the cast completes.
    assert!(!state.has_pending_response());
    assert!(minion_on(&state, "Gnarled Wendigo").is_some());
    assert!(!alive(&state, near) && !alive(&state, other));
    assert!(alive(&state, far) && alive(&state, enemy));
    assert_eq!(state.available_mana(0), 0);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Serava Townsfolk")], "only the physical minion is buried");
}

#[test]
fn wendigo_costs_the_full_price_when_nothing_is_sacrificed() {
    let mut state = realm(&["Gnarled Wendigo"]);
    let before = state.available_mana(0);
    spawn(&mut state, "Frog", 0, 0);
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    assert!(legal(&state, 0, DONE));
    choose(&mut state, 0, DONE);
    assert_eq!(state.available_mana(0), before - 6);
    assert!(minion_on(&state, "Gnarled Wendigo").is_some());
}

// ---------------------------------------------------------------------------
// I Am Colossus!: banish minions from the realm, hand or cemetery, 1 less each
// ---------------------------------------------------------------------------

fn colossus_at(state: &GameState, sq: u8) -> Option<Action> {
    summon_at(state, sq)
}

/// The Colossus is an Automaton, so it enters as a minion.
fn colossus_in_realm(state: &GameState) -> bool {
    assert!(state.artifacts.iter().all(|artifact| artifact.card != card("I Am Colossus!")));
    minion_on(state, "I Am Colossus!").is_some_and(|id| {
        let unit = &state.units[state.unit_index(id).unwrap()];
        unit.controller == 0 && unit.card.def().attack == Some(10)
    })
}

#[test]
fn colossus_is_offered_when_banished_minions_bridge_the_missing_mana() {
    let mut state = realm(&["I Am Colossus!"]);
    set_mana(&mut state, 8);
    assert!(colossus_at(&state, 0).is_none());
    spawn(&mut state, "Frog", 0, 0);
    assert!(colossus_at(&state, 0).is_none(), "one banish leaves nine");
    state.players[0].cemetery.push(card("Serava Townsfolk"));
    assert!(colossus_at(&state, 0).is_some());
}

#[test]
fn colossus_banishes_from_realm_hand_and_cemetery_and_costs_one_less_for_each() {
    let mut state = realm(&["I Am Colossus!", "Serava Townsfolk"]);
    set_mana(&mut state, 7);
    let frog = spawn(&mut state, "Frog", 0, 0);
    state.players[0].cemetery.push(card("Serava Townsfolk"));
    let enemy = spawn(&mut state, "Frog", 1, 0);
    let cast = colossus_at(&state, 0).unwrap();
    let mut flexible = state.clone();
    set_mana(&mut flexible, 9);
    apply(&mut flexible, 0, cast).unwrap();
    assert!(legal(&flexible, 0, Action::ChooseCost { choice: CostChoice::OfferHand { hand_idx: 1 } }));
    assert!(legal(&flexible, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) }));
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(unit_replies(&state), vec![frog], "only my own minions in the realm");
    // All three are needed, so starting with a later card would strand the player.
    assert!(!legal(&state, 0, Action::ChooseCost { choice: CostChoice::OfferHand { hand_idx: 1 } }));
    assert!(!legal(&state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) }));
    choose(&mut state, 0, Action::ChooseUnit { unit_id: frog });
    choose(&mut state, 0, Action::ChooseCost { choice: CostChoice::OfferHand { hand_idx: 1 } });
    assert!(!legal(&state, 0, DONE), "eight mana is still short");
    choose(&mut state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) });
    assert!(colossus_in_realm(&state));
    assert!(!alive(&state, frog) && alive(&state, enemy));
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty(), "banished, not buried");
    assert_eq!(state.players[0].banished.as_slice(), &[card("Serava Townsfolk"); 2], "the token pays the cost but leaves no card");
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn colossus_tracks_a_spellcaster_after_an_earlier_minion_leaves() {
    let mut state = realm(&["I Am Colossus!"]);
    set_mana(&mut state, 9);
    let frog = spawn(&mut state, "Frog", 0, 0);
    let caster = spawn(&mut state, "Apprentice Wizard", 0, 0);
    let original_slot = state.unit_index(caster).unwrap();
    let cast = offered(&state, 0).into_iter().find(|a| matches!(a,
        Action::CastMinionWithCaster { hand_idx: 0, caster_id, .. } if *caster_id == caster)).unwrap();
    choose(&mut state, 0, cast);
    choose(&mut state, 0, Action::ChooseUnit { unit_id: frog });
    assert!(colossus_in_realm(&state));
    assert!(!alive(&state, frog));
    assert_ne!(state.unit_index(caster).unwrap(), original_slot);
}

#[test]
fn colossus_costs_the_full_price_with_no_banish() {
    let mut state = realm(&["I Am Colossus!"]);
    let before = state.available_mana(0);
    let frog = spawn(&mut state, "Frog", 0, 0);
    let cast = colossus_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    choose(&mut state, 0, DONE);
    assert_eq!(state.available_mana(0), before - 10);
    assert!(colossus_in_realm(&state) && alive(&state, frog));
}

// ---------------------------------------------------------------------------
// Vengeful Heir: banish a dead Knight to enter as a copy of it
// ---------------------------------------------------------------------------

#[test]
fn heir_banishes_a_dead_knight_and_enters_as_a_copy_of_it() {
    let mut state = realm(&["Vengeful Heir"]);
    state.players[0].cemetery.push(card("Serava Townsfolk"));
    state.players[0].cemetery.push(card("Blue Knight"));
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(offered(&state, 0).len(), 2, "the Knight, or no banish");
    assert!(legal(&state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 1 }) }));
    assert!(!legal(&state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 0 }) }), "Serava Townsfolk are not Knights");
    choose(&mut state, 0, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index: 1 }) });
    let id = minion_on(&state, "Blue Knight").expect("the Heir enters as the Knight");
    let unit = &state.units[state.unit_index(id).unwrap()];
    assert_eq!(unit.card, card("Blue Knight"));
    assert_eq!(unit.physical_card(), card("Vengeful Heir"));
    assert_eq!(state.players[0].banished, vec![card("Blue Knight")]);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Serava Townsfolk")]);
}

#[test]
fn heir_without_the_banish_enters_as_itself() {
    let mut state = realm(&["Vengeful Heir"]);
    state.players[0].cemetery.push(card("Blue Knight"));
    let before = state.available_mana(0);
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    choose(&mut state, 0, DONE);
    assert_eq!(state.available_mana(0), before - 3);
    let id = minion_on(&state, "Vengeful Heir").unwrap();
    assert_eq!(state.units[state.unit_index(id).unwrap()].card, card("Vengeful Heir"));
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Blue Knight")]);
}

#[test]
fn heir_with_no_dead_knight_casts_without_a_declaration() {
    let mut state = realm(&["Vengeful Heir"]);
    state.players[0].cemetery.push(card("Serava Townsfolk"));
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    assert!(!state.has_pending_response());
    assert!(minion_on(&state, "Vengeful Heir").is_some());
}

// ---------------------------------------------------------------------------
// Chain Lightning: 2 damage, and 2 mana for each further nearby target
// ---------------------------------------------------------------------------

fn bolt(state: &GameState, target: u16) -> Action {
    let caster_id = state.players[0].avatar_unit_id;
    let sq = state.units[state.unit_index(target).unwrap()].sq;
    Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: Some(target) }
}

/// Cast Chain Lightning from slot 0 at `target` and decline any extra targets.
fn bolt_one(state: &mut GameState, target: u16) {
    let action = bolt(state, target);
    apply(state, 0, action).unwrap();
    if state.has_pending_response() {
        choose(state, 0, DONE);
    }
}

fn damage(state: &GameState, id: u16) -> i16 {
    state.units[state.unit_index(id).unwrap()].damage
}

/// Enemies in a row at squares 1, 2 and 3; the Avatar stands on square 0.
fn chain_row() -> (GameState, [u16; 3]) {
    let mut state = realm(&["Chain Lightning"]);
    let row = [1, 2, 3].map(|sq| spawn(&mut state, "Aramos Mercenaries", 1, sq));
    (state, row)
}

#[test]
fn chain_lightning_only_targets_a_unit_nearby_the_caster_first() {
    let (state, [first, second, _]) = chain_row();
    assert!(legal(&state, 0, bolt(&state, first)));
    assert!(!legal(&state, 0, bolt(&state, second)), "square 2 is two away from the Avatar");
}

#[test]
fn chain_lightning_adds_targets_nearby_the_previous_one_for_two_mana_each() {
    let (mut state, [first, second, third]) = chain_row();
    let far = spawn(&mut state, "Aramos Mercenaries", 1, 15);
    let before = state.available_mana(0);
    let action = bolt(&state, first);
    apply(&mut state, 0, action).unwrap();
    // The caster is nearby the first target too, so it may be chained to.
    assert!(unit_replies(&state).contains(&state.players[0].avatar_unit_id));
    // The next target is nearby the first, in any position but the first target itself.
    let next = unit_replies(&state);
    assert!(next.contains(&second) && !next.contains(&first) && !next.contains(&far));
    assert!(!next.contains(&third), "the third is two away from the first");
    assert!(legal(&state, 0, DONE));
    choose(&mut state, 0, Action::ChooseUnit { unit_id: second });
    let next = unit_replies(&state);
    assert!(next.contains(&third) && !next.contains(&first) && !next.contains(&second));
    choose(&mut state, 0, Action::ChooseUnit { unit_id: third });
    assert!(!state.has_pending_response(), "no further target is nearby the third, so the cast completes");
    for id in [first, second, third] {
        assert_eq!(damage(&state, id), 2);
    }
    assert_eq!(damage(&state, far), 0);
    assert_eq!(state.available_mana(0), before - 6, "two for the spell and two for each extra target");
    assert!(state.players[0].cemetery.contains(&card("Chain Lightning")));
}

#[test]
fn chain_lightning_extra_targets_must_be_affordable_when_declared() {
    let (mut state, [first, second, _]) = chain_row();
    set_mana(&mut state, 5);
    let action = bolt(&state, first);
    apply(&mut state, 0, action).unwrap();
    // Two for the spell leaves three: one extra target at two, but not a second at four.
    choose(&mut state, 0, Action::ChooseUnit { unit_id: second });
    assert!(!state.has_pending_response(), "a third target at two more would need seven mana");
    assert_eq!(damage(&state, first), 2);
    assert_eq!(damage(&state, second), 2);
    assert_eq!(state.available_mana(0), 1);
}

#[test]
fn chain_lightning_without_mana_for_an_extra_target_casts_without_a_declaration() {
    let mut state = realm(&["Chain Lightning"]);
    set_mana(&mut state, 3);
    let only = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let action = bolt(&state, only);
    apply(&mut state, 0, action).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(damage(&state, only), 2);
}

#[test]
fn chain_lightning_extra_targets_stay_in_the_casters_region() {
    let mut state = realm(&["Chain Lightning"]);
    let first = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let below = summon_token_at(&mut state, "Aramos Mercenaries", 1, 2, Region::Underground).unwrap();
    let action = bolt(&state, first);
    apply(&mut state, 0, action).unwrap();
    assert!(!state.has_pending_response() || !unit_replies(&state).contains(&below));
}

// ---------------------------------------------------------------------------
// Blood Mana: the next spell costs life instead of mana
// ---------------------------------------------------------------------------

fn avatar_life(state: &GameState, player: u8) -> i16 {
    state.avatar_of(player).unwrap().life
}

fn set_avatar_life(state: &mut GameState, life: i16) {
    let id = state.players[0].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].life = life;
}

fn cast_slot0_at(state: &GameState, target: u16) -> Action {
    bolt(state, target)
}

#[test]
fn blood_mana_makes_the_next_spell_cost_life() {
    let mut state = realm(&["Blood Mana", "Chain Lightning", "Chain Lightning"]);
    let target = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let caster_id = state.players[0].avatar_unit_id;
    choose(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    let (mana, life) = (state.available_mana(0), avatar_life(&state, 0));
    bolt_one(&mut state, target);
    assert_eq!(state.available_mana(0), mana, "the spell was paid with life");
    assert_eq!(avatar_life(&state, 0), life - 2);
    // Only the next spell: the one after costs mana.
    let (mana, life) = (state.available_mana(0), avatar_life(&state, 0));
    bolt_one(&mut state, target);
    assert_eq!(state.available_mana(0), mana - 2);
    assert_eq!(avatar_life(&state, 0), life);
}

#[test]
fn blood_mana_cannot_pay_more_life_than_the_caster_has() {
    let mut state = realm(&["Blood Mana", "Chain Lightning"]);
    let target = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let caster_id = state.players[0].avatar_unit_id;
    choose(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    set_avatar_life(&mut state, 1);
    assert!(!legal(&state, 0, cast_slot0_at(&state, target)), "two life is more than the one held");
    set_avatar_life(&mut state, 2);
    assert!(legal(&state, 0, cast_slot0_at(&state, target)));
}

#[test]
fn blood_mana_at_deaths_door_pays_no_life() {
    let mut state = realm(&["Blood Mana", "Chain Lightning"]);
    let target = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let caster_id = state.players[0].avatar_unit_id;
    choose(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    let id = state.players[0].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].deaths_door = true;
    assert!(!legal(&state, 0, cast_slot0_at(&state, target)));
}

#[test]
fn blood_mana_lapses_at_end_of_turn() {
    let mut state = realm(&["Blood Mana"]);
    let caster_id = state.players[0].avatar_unit_id;
    choose(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    apply(&mut state, 0, Action::EndTurn).unwrap();
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    choose(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    state.players[0].hand = vec![card("Chain Lightning")];
    let target = spawn(&mut state, "Aramos Mercenaries", 1, 1);
    let life = avatar_life(&state, 0);
    let mana = state.available_mana(0);
    set_avatar_life(&mut state, 1);
    assert!(legal(&state, 0, cast_slot0_at(&state, target)), "paid in mana, so one life is no obstacle");
    set_avatar_life(&mut state, life);
    bolt_one(&mut state, target);
    assert_eq!(avatar_life(&state, 0), life);
    assert_eq!(state.available_mana(0), mana - 2);
}

// ---------------------------------------------------------------------------
// Demonic Contract: 4 life or a sacrifice, then a spell of the Demon's rarity or lower
// ---------------------------------------------------------------------------

const SPELLBOOK: [&str; 4] = ["Valley", "Blood Mana", "Chain Lightning", "Zap!"];

fn contract() -> GameState {
    let mut state = realm(&["Demonic Contract"]);
    state.players[0].spellbook.clear();
    state.players[0].spellbook.extend(SPELLBOOK.map(card));
    state
}

fn contract_cast(state: &GameState) -> Action {
    let caster_id = state.players[0].avatar_unit_id;
    Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None }
}

const PAY_LIFE: Action = Action::ChooseCost { choice: CostChoice::PayLife { amount: 4 } };

#[test]
fn demonic_contract_is_unavailable_without_life_or_something_to_sacrifice() {
    let mut state = contract();
    spawn(&mut state, "Corruptor Freak", 0, 1);
    assert!(legal(&state, 0, contract_cast(&state)));
    set_avatar_life(&mut state, 3);
    assert!(!legal(&state, 0, contract_cast(&state)), "three life is short of four");
    spawn(&mut state, "Frog", 0, 2);
    assert!(legal(&state, 0, contract_cast(&state)), "a frog can be sacrificed instead");
}

#[test]
fn demonic_contract_at_deaths_door_cannot_pay_life() {
    let mut state = contract();
    let id = state.players[0].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].deaths_door = true;
    assert!(!legal(&state, 0, contract_cast(&state)));
}

#[test]
fn demonic_contract_pays_four_life_and_searches_up_to_the_demons_rarity() {
    let mut state = contract();
    spawn(&mut state, "Corruptor Freak", 0, 1);
    let life = avatar_life(&state, 0);
    spawn(&mut state, "Frog", 0, 2);
    let action = contract_cast(&state);
    apply(&mut state, 0, action).unwrap();
    assert!(legal(&state, 0, PAY_LIFE), "life or a sacrifice");
    choose(&mut state, 0, PAY_LIFE);
    assert_eq!(avatar_life(&state, 0), life - 4);
    // An Exceptional Demon allows Exceptional and Ordinary spells, never Unique ones or sites.
    let found = |name: &str| Action::ChooseCard { card: Some(card(name)) };
    assert!(legal(&state, 0, found("Chain Lightning")) && legal(&state, 0, found("Zap!")));
    assert!(!legal(&state, 0, found("Blood Mana")) && !legal(&state, 0, found("Valley")));
    choose(&mut state, 0, found("Chain Lightning"));
    assert!(state.players[0].hand.contains(&card("Chain Lightning")));
    assert!(state.players[0].cemetery.contains(&card("Demonic Contract")));
    assert_eq!(state.players[0].spellbook.len(), SPELLBOOK.len() - 1);
}

#[test]
fn demonic_contract_reveals_the_marked_map_removed_from_the_spellbook() {
    let mut state = contract();
    state.players[0].spellbook.push(card("Treasure Map [X=B2]"));
    spawn(&mut state, "Corruptor Freak", 0, 1);
    spawn(&mut state, "Frog", 0, 2);
    let action = contract_cast(&state);
    apply(&mut state, 0, action).unwrap();
    choose(&mut state, 0, PAY_LIFE);
    // A search reply identifies the printing, not the mark on the selected copy.
    choose(&mut state, 0, Action::ChooseCard { card: Some(card("Treasure Map")) });
    let player = &state.players[0];
    assert_eq!(player.hand.len(), 1);
    assert_eq!(player.hand[0].marked_square(), Some(6));
    assert!(!player.spellbook.contains(&card("Treasure Map")));
}

#[test]
fn demonic_contract_can_sacrifice_a_frog_a_treasure_or_a_mortal_but_not_a_map() {
    let mut state = contract();
    set_avatar_life(&mut state, 3);
    spawn(&mut state, "Corruptor Freak", 0, 1);
    let frog = spawn(&mut state, "Frog", 0, 2);
    let mortal = spawn(&mut state, "Foot Soldier", 0, 3);
    let other = spawn(&mut state, "Dead of Night Demon", 0, 4);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Treasure", 0, 5, Region::Surface, None);
    let treasure = state.artifacts.last().unwrap().id;
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Treasure Map", 0, 6, Region::Surface, None);
    let action = contract_cast(&state);
    apply(&mut state, 0, action).unwrap();
    let options = unit_replies(&state);
    assert!(options.contains(&frog) && options.contains(&mortal));
    assert!(!options.contains(&other), "a demon is not a soul");
    assert_eq!(options.len(), 2);
    let legal = state.actions(0);
    assert_eq!(legal.iter().filter(|a| matches!(a, Action::ChooseArtifact { .. })).count(), 1);
    assert!(legal.contains(&Action::ChooseArtifact { artifact_id: Some(treasure) }));
    assert!(apply(&mut state, 0, Action::ChooseUnit { unit_id: treasure }).is_err());
    assert_eq!(state.actions(0), legal);
    choose(&mut state, 0, Action::ChooseUnit { unit_id: frog });
    assert_eq!(avatar_life(&state, 0), 3, "a sacrifice costs no life");
    choose(&mut state, 0, Action::ChooseCard { card: None });
    assert!(!alive(&state, frog), "the sacrificed minion dies");
    assert!(!state.players[0].cemetery.contains(&card("Frog")), "a sacrificed token leaves the game");
}

// ---------------------------------------------------------------------------
// Cost interaction
// ---------------------------------------------------------------------------

#[test]
fn aramos_alternative_replaces_the_printed_cost_but_not_taxes() {
    let mut state = realm(&["Aramos Mercenaries", "Zap!"]);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Maddening Bells", 1, 1, Region::Surface, None);
    set_mana(&mut state, 1);
    assert!(summon_at(&state, 0).is_none(), "the Bells add two even to the alternative cost");
    set_mana(&mut state, 2);
    let cast = summon_at(&state, 0).expect("two mana for the Bells and a discard");
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(offered(&state, 0), vec![ALTERNATIVE]);
    choose(&mut state, 0, ALTERNATIVE);
    assert_eq!(state.available_mana(0), 0);
    assert!(state.players[0].hand.is_empty());
}

#[test]
fn wendigo_cost_does_not_go_below_nothing() {
    let mut state = realm(&["Gnarled Wendigo"]);
    set_mana(&mut state, 0);
    for _ in 0..4 {
        spawn(&mut state, "Frog", 0, 0);
    }
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    for _ in 0..3 {
        let next = unit_replies(&state)[0];
        choose(&mut state, 0, Action::ChooseUnit { unit_id: next });
    }
    assert!(!state.has_pending_response(), "three sacrifices bring six mana to nothing, so no more are offered");
    assert!(minion_on(&state, "Gnarled Wendigo").is_some());
}

// "This costs (2) less to cast for each minion you sacrifice at its summoning location." There is no limit.
#[test]
fn wendigo_takes_more_than_three_sacrifices_when_something_raises_its_cost() {
    let mut state = realm(&["Gnarled Wendigo"]);
    set_mana(&mut state, 0);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Maddening Bells", 1, 0, Region::Surface, None);
    for _ in 0..3 {
        spawn(&mut state, "Frog", 0, 0);
    }
    assert!(summon_at(&state, 0).is_none(), "it costs eight, and three sacrifices leave two");
    for _ in 0..2 {
        spawn(&mut state, "Frog", 0, 0);
    }
    let cast = summon_at(&state, 0).expect("four sacrifices pay for it");
    apply(&mut state, 0, cast).unwrap();
    for _ in 0..4 {
        let next = unit_replies(&state)[0];
        choose(&mut state, 0, Action::ChooseUnit { unit_id: next });
    }
    assert!(!state.has_pending_response());
    assert!(minion_on(&state, "Gnarled Wendigo").is_some());
}

// Blood Mana FAQ: "The same cost you would pay with mana is paid by your life instead."
#[test]
fn wendigo_takes_sacrifices_when_life_pays_for_it() {
    let mut state = realm(&["Blood Mana", "Gnarled Wendigo"]);
    let caster_id = state.players[0].avatar_unit_id;
    choose(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    set_mana(&mut state, 0);
    let life = state.avatar_of(0).unwrap().life;
    for _ in 0..4 {
        spawn(&mut state, "Frog", 0, 0);
    }
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    for paid in 0..3 {
        assert_eq!(legal(&state, 0, DONE), true, "after {paid}");
        let next = unit_replies(&state)[0];
        choose(&mut state, 0, Action::ChooseUnit { unit_id: next });
    }
    assert!(!state.has_pending_response(), "3 sacrifices bring its cost of 6 to nothing");
    assert_eq!(state.avatar_of(0).unwrap().life, life);
}

// Bureau of Occult Control FAQ: "The Bureau does not increase casting costs; it is a separate cost."
#[test]
fn colossus_takes_no_more_than_its_own_price_at_the_bureau() {
    let mut state = realm(&["I Am Colossus!"]);
    state.sites[5] = Some(Site::played(card("Bureau of Occult Control"), 0, 5));
    set_mana(&mut state, 12);
    for _ in 0..13 {
        state.players[0].cemetery.push(card("Serava Townsfolk"));
    }
    let cast = colossus_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    for _ in 0..10 {
        let next = offered(&state, 0).into_iter().find(|a| matches!(a, Action::ChooseCemeteryCard { card: Some(_) })).unwrap();
        choose(&mut state, 0, next);
    }
    assert!(colossus_in_realm(&state), "10 bring its own cost of 10 to nothing");
    assert_eq!((state.players[0].cemetery.len(), state.available_mana(0)), (3, 10));
}

#[test]
fn an_illegal_declaration_is_refused_and_leaves_the_game_alone() {
    let mut state = realm(&["Gnarled Wendigo"]);
    set_mana(&mut state, 2);
    let far = spawn(&mut state, "Frog", 0, 1);
    spawn(&mut state, "Frog", 0, 0);
    spawn(&mut state, "Frog", 0, 0);
    let cast = summon_at(&state, 0).unwrap();
    apply(&mut state, 0, cast).unwrap();
    let before = state.clone();
    assert!(apply(&mut state, 0, Action::ChooseUnit { unit_id: far }).is_err());
    assert!(apply(&mut state, 0, Action::EndTurn).is_err(), "the declaration must be answered first");
    assert!(apply(&mut state, 1, DONE).is_err(), "only the caster answers");
    assert_eq!(state.units.len(), before.units.len());
    assert_eq!(offered(&state, 0), offered(&before, 0));
}

#[test]
fn colossus_records_the_caster_after_banishment_moves_its_slot() {
    let mut state = realm(&["I Am Colossus!"]);
    set_mana(&mut state, 9);
    let frog = spawn(&mut state, "Frog", 0, 0);
    let caster = state.players[0].avatar_unit_id;
    let a = state.unit_index(caster).unwrap();
    let b = state.unit_index(frog).unwrap();
    state.units.swap(a, b);
    let cast = colossus_at(&state, 0).unwrap();
    choose(&mut state, 0, cast);
    choose(&mut state, 0, Action::ChooseUnit { unit_id: frog });
    assert!(colossus_in_realm(&state));
    assert_eq!(state.avatar_of(0).unwrap().id, caster);
}

#[test]
fn heir_banishment_accepts_either_dead_knight_and_keeps_the_selected_owner() {
    let mut s = realm(&["Vengeful Heir"]);
    let knight = card("Blue Knight");
    for seat in &mut s.players {
        seat.cemetery.push(knight);
    }
    s.sites[18] = Some(Site::played(card("Mismanaged Mortuary"), 1, 18));
    let cast = summon_at(&s, 0).unwrap();
    s.apply(0, cast).unwrap();
    let pay = |owner| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: 0 }) };
    assert!(s.actions(0).contains(&pay(0)));
    assert!(s.actions(0).contains(&pay(1)));
    s.apply(0, pay(1)).unwrap();
    assert!(minion_on(&s, "Blue Knight").is_some());
    assert!(s.players[1].cemetery.is_empty());
    assert_eq!(s.players[1].banished, [knight]);
    assert_eq!(s.players[0].cemetery.as_slice(), [knight]);
}

#[test]
fn heir_cannot_banish_a_protected_knight() {
    let mut s = realm(&["Vengeful Heir"]);
    for sq in [16, 17, 18] {
        s.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    s.sites[19] = Some(Site::played(card("Wormelow Tump"), 1, 19));
    for seat in &mut s.players {
        seat.cemetery.push(card("Blue Knight"));
    }
    let cast = summon_at(&s, 0).unwrap();
    s.apply(0, cast).unwrap();
    let pay = |owner| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: 0 }) };
    assert!(s.actions(0).contains(&pay(0)));
    assert!(!s.actions(0).contains(&pay(1)));
    assert!(s.apply(0, pay(1)).is_err());
    s.apply(0, pay(0)).unwrap();
    assert_eq!(s.players[1].cemetery.as_slice(), [card("Blue Knight")]);
}

#[test]
fn colossus_cemetery_payment_rejects_the_pile_given_to_the_opponent() {
    let mut s = realm(&["I Am Colossus!"]);
    let minion = card("Serava Townsfolk");
    s.players[0].cemetery.push(minion);
    s.sites[18] = Some(Site::played(card("Mismanaged Mortuary"), 1, 18));
    set_mana(&mut s, 9);
    assert!(colossus_at(&s, 0).is_none());
    s.players[1].cemetery.push(minion);
    let cast = colossus_at(&s, 0).unwrap();
    s.apply(0, cast).unwrap();
    let pay = |owner| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: 0 }) };
    assert!(!s.actions(0).contains(&pay(0)));
    assert!(s.apply(0, pay(0)).is_err());
    assert!(s.actions(0).contains(&pay(1)));
    s.apply(0, pay(1)).unwrap();
    assert!(colossus_in_realm(&s));
    assert_eq!(s.players[1].banished, [minion]);
    assert_eq!(s.players[0].cemetery.as_slice(), [minion]);
}

#[test]
fn bureau_charges_once_for_an_optional_cemetery_payment_and_never_for_declining() {
    for available in [3, 4, 5] {
        let mut s = realm(&["Vengeful Heir"]);
        s.sites[18] = Some(Site::played(card("Bureau of Occult Control"), 1, 18));
        set_mana(&mut s, available);
        s.players[1].cemetery.push(card("Blue Knight"));
        let cast = summon_at(&s, 0).unwrap();
        s.apply(0, cast).unwrap();
        let pay = Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, index: 0 }) };
        assert_eq!(s.actions(0).contains(&pay), available == 5);
        if available == 5 {
            let mut decline = s.clone();
            decline.apply(0, DONE).unwrap();
            assert_eq!(decline.available_mana(0), 2);
            assert!(minion_on(&decline, "Vengeful Heir").is_some());
            s.apply(0, pay).unwrap();
            assert!(minion_on(&s, "Blue Knight").is_some());
        } else {
            assert!(minion_on(&s, "Vengeful Heir").is_some());
            assert!(s.players[1].banished.is_empty());
        }
        assert_eq!(s.available_mana(0), u16::from(available) - if available == 5 { 5 } else { 3 });
    }
}

#[test]
fn bureau_quotes_only_reachable_discounts_and_charges_once_per_declaration() {
    let mut s = realm(&["I Am Colossus!"]);
    s.sites[18] = Some(Site::played(card("Bureau of Occult Control"), 1, 18));
    set_mana(&mut s, 9);
    let minion = card("Serava Townsfolk");
    s.players[0].cemetery.extend([minion; 2]);
    assert!(colossus_at(&s, 0).is_none());
    s.players[0].cemetery.push(card("Blue Knight"));
    let cast = colossus_at(&s, 0).unwrap();
    s.apply(0, cast).unwrap();
    let pay = |index| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) };
    assert!(!s.actions(0).contains(&pay(2)), "skipping earlier cards leaves no affordable completion");
    for index in [0, 0, 2] {
        assert!(!s.actions(0).contains(&DONE));
        s.apply(0, pay(index)).unwrap();
    }
    assert!(colossus_in_realm(&s));
    assert_eq!(s.available_mana(0), 0);
    assert_eq!(s.players[0].banished, [minion, minion, card("Blue Knight")]);
}

#[test]
fn blood_mana_covers_only_the_spell_and_cannot_replace_access_mana() {
    for (name, cost, magic) in [("Murder of Crows", 3, true), ("Recurring Specter", 2, false)] {
        let mut s = realm(&["Blood Mana"]);
        s.sites[18] = Some(Site::played(card("Bureau of Occult Control"), 1, 18));
        let caster_id = s.players[0].avatar_unit_id;
        s.apply(0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None }).unwrap();
        let cemetery_idx = s.players[0].cemetery.len();
        s.players[0].cemetery.push(card(name));
        let action = if magic {
            Action::CastCemeteryMagic { cemetery_idx, caster_id }
        } else {
            Action::CastCemeteryMinion { cemetery_idx, sq: 0, region: Region::Surface }
        };
        set_mana(&mut s, 1);
        let before = avatar_life(&s, 0);
        assert!(!s.actions(0).contains(&action));
        assert!(s.apply(0, action).is_err());
        assert_eq!(avatar_life(&s, 0), before);
        set_mana(&mut s, 2);
        assert!(s.actions(0).contains(&action), "{name}");
        s.apply(0, action).unwrap();
        assert_eq!(s.available_mana(0), 0);
        assert_eq!(avatar_life(&s, 0), before - cost);
        assert_eq!(s.players[0].cemetery.as_slice(), [card("Blood Mana")]);
    }
}
