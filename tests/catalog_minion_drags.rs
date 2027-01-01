use sorcery_engine::session::Player;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::WardBearer;
use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{HookKind, summon_token_at};
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckChoice, DeckSpec, Picks, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

fn unit(state: &GameState, id: u16) -> Unit {
    state.units[state.unit_index(id).unwrap()]
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let idx = state.unit_index(id).unwrap();
    &mut state.units[idx]
}

fn alive(state: &GameState, id: u16) -> bool {
    sorcery_engine::effects::unit_is_alive(state, id)
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

fn set_site_card(state: &mut GameState, sq: u8, name: &str) {
    state.sites[usize::from(sq)] = Some(Site::played(card(name), 0, sq));
}

/// Valley on squares 0 to 9 and 19, with one Spire, Arid Desert or Stream per square from 10 to 18
/// so every threshold is met. The realm is 5 wide and 4 high; the avatars start on squares 0 and 19.
fn realm() -> GameState {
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
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for sq in 10..=18u8 {
        set_site_card(&mut state, sq, ["Spire", "Arid Desert", "Stream"][usize::from(sq) % 3]);
    }
    state.sites[19].as_mut().unwrap().controller = 1;
    let p0_av = state.players[0].avatar_unit_id;
    let p1_av = state.players[1].avatar_unit_id;
    unit_mut(&mut state, p0_av).sq = 0;
    unit_mut(&mut state, p1_av).sq = 19;
    state.players[0].hand.clear();
    state.players[1].hand.clear();
    set_mana(&mut state, 0, 20);
    set_mana(&mut state, 1, 20);
    state
}

fn registry() -> StaticScriptRegistry {
    StaticScriptRegistry::build()
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(state, player, action, &registry(), &mut Vec::new())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    apply(state, player, action).unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

fn actions(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &registry())
}

/// Plays `action` for whoever is deciding, after checking it is offered.
fn choose(state: &mut GameState, action: Action) {
    let player = state.action_player();
    assert!(actions(state, player).contains(&action), "expected {action:?} to be offered");
    act(state, player, action);
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn surface(sq: u8) -> Loc {
    Loc { sq, region: Region::Surface }
}

fn square(state: &GameState, id: u16) -> u8 {
    unit(state, id).sq
}

fn set_site(state: &mut GameState, sq: u8, name: &str) {
    set_site_card(state, sq, name);
}

fn pass_turn(state: &mut GameState) {
    act(state, state.active_player, Action::EndTurn);
    act(state, state.active_player, Action::DrawChoice { deck: DeckChoice::Spellbook });
}

/// The ability actions offered for one unit.
fn abilities(state: &GameState, player: u8, id: u16) -> Vec<Action> {
    actions(state, player)
        .into_iter()
        .filter(|a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == id))
        .collect()
}

fn shoot(direction: CardinalDirection) -> Action {
    Action::ChooseDirection { direction }
}

fn yes(id: u16) -> Action {
    Action::ChooseEntity { entity_id: Some(id) }
}

fn no() -> Action {
    Action::ChooseEntity { entity_id: None }
}

fn fight_choice(id: u16) -> Action {
    Action::ChooseTarget { target_id: Some(id) }
}

/// Casts the minion at `sq` from the avatar's hand, paying with a tracked pile of mana.
fn cast_minion(state: &mut GameState, name: &str, sq: u8) -> u16 {
    cast_minion_at(state, name, sq, Region::Surface)
}

fn cast_minion_at(state: &mut GameState, name: &str, sq: u8, region: Region) -> u16 {
    state.players[0].hand.push(card(name));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    set_mana(state, 0, 20);
    let av = avatar(state, 0);
    unit_mut(state, av).sq = sq;
    let before: Vec<u16> = state.units.iter().map(|u| u.id).collect();
    act(state, 0, Action::CastMinion { hand_idx, sq, region });
    state.units.iter().map(|u| u.id).find(|id| !before.contains(id)).expect("minion entered")
}

// --- Pudge Butcher ---

#[test]
fn pudge_butcher_taps_to_hook_the_unit_it_hits_and_may_fight_it_on_arrival() {
    let mut state = realm();
    let pudge = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    let victim = put(&mut state, "Ten-tonne Slug", 1, 9, Region::Surface);
    let hook = abilities(&state, 0, pudge);
    assert_eq!(hook.len(), 1, "one tap ability");
    let mut declined = state.clone();
    for state in [&mut state, &mut declined] {
        choose(state, hook[0]);
        assert!(unit(state, pudge).tapped);
        choose(state, shoot(CardinalDirection::East));
        assert_eq!(square(state, victim), 7, "dragged to Pudge's location");
        assert_eq!(unit(state, victim).damage, 0, "the hook deals no damage");
        assert!(actions(state, 0).contains(&fight_choice(victim)), "may fight it when it arrives");
    }
    choose(&mut declined, Action::ChooseTarget { target_id: None });
    assert_eq!(unit(&declined, victim).damage, 0);
    choose(&mut state, fight_choice(victim));
    assert!(!alive(&state, victim) || unit(&state, victim).damage > 0, "the fight strikes the victim");
}

#[test]
fn pudge_butcher_is_not_offered_while_tapped_summoning_sick_or_silenced() {
    let mut state = realm();
    let pudge = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    assert_eq!(abilities(&state, 0, pudge).len(), 1);
    let mut tapped = state.clone();
    unit_mut(&mut tapped, pudge).tapped = true;
    assert!(abilities(&tapped, 0, pudge).is_empty());
    let mut sick = state.clone();
    unit_mut(&mut sick, pudge).entered_turn = 3;
    assert!(abilities(&sick, 0, pudge).is_empty());
    let mut silenced = state.clone();
    unit_mut(&mut silenced, pudge).silenced = true;
    assert!(abilities(&silenced, 0, pudge).is_empty());
    assert!(abilities(&state, 1, pudge).is_empty(), "only its controller");
}

#[test]
fn pudge_butcher_with_nothing_in_the_way_only_taps() {
    let mut state = realm();
    let pudge = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    let hook = abilities(&state, 0, pudge)[0];
    choose(&mut state, hook);
    choose(&mut state, shoot(CardinalDirection::East));
    assert!(unit(&state, pudge).tapped);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseTarget { .. })));
}

#[test]
fn ward_neither_breaks_nor_stops_the_drag_for_both_hook_abilities() {
    for source in ["Pudge Butcher", "Nelly Longarms"] {
        let mut state = realm();
        set_site(&mut state, 7, "Stream");
        let shooter = put(&mut state, source, 0, 7, Region::Surface);
        let victim = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
        unit_mut(&mut state, victim).ward = true;
        let hook = abilities(&state, 0, shooter)[0];
        choose(&mut state, hook);
        choose(&mut state, shoot(CardinalDirection::East));
        // A projectile hits without targeting (Codex, Errata: Truesight Crossbow), and the hook
        // neither damages nor destroys what it hits.
        assert!(unit(&state, victim).ward);
        assert_eq!(square(&state, victim), 7);
        let options = actions(&state, 0);
        assert!(options.contains(&fight_choice(victim)) || options.contains(&yes(victim)));
    }
}

// --- Nelly Longarms ---

#[test]
fn nelly_longarms_drags_the_unit_here_and_may_submerge_it() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    let nelly = put(&mut state, "Nelly Longarms", 0, 7, Region::Surface);
    let victim = put(&mut state, "Ten-tonne Slug", 1, 9, Region::Surface);
    let hook = abilities(&state, 0, nelly)[0];
    let mut declined = state.clone();
    for state in [&mut state, &mut declined] {
        choose(state, hook);
        choose(state, shoot(CardinalDirection::East));
        assert_eq!(square(state, victim), 7);
        assert_eq!(unit(state, victim).region, Region::Surface);
        assert!(actions(state, 0).contains(&yes(victim)), "Nelly may submerge it");
        assert!(actions(state, 0).contains(&no()));
        assert!(!actions(state, 0).contains(&fight_choice(victim)), "Nelly has no fight option");
    }
    choose(&mut declined, no());
    assert_eq!(unit(&declined, victim).region, Region::Surface);
    choose(&mut state, yes(victim));
    assert!(!alive(&state, victim), "a unit without Submerge drowns underwater");
}

#[test]
fn nelly_longarms_submerges_a_swimmer_without_drowning_it() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    let nelly = put(&mut state, "Nelly Longarms", 0, 7, Region::Surface);
    let eel = put(&mut state, "Unland Eel", 1, 9, Region::Surface);
    let hook = abilities(&state, 0, nelly)[0];
    choose(&mut state, hook);
    choose(&mut state, shoot(CardinalDirection::East));
    choose(&mut state, yes(eel));
    assert_eq!(unit(&state, eel).region, Region::Underwater);
    assert_eq!(square(&state, eel), 7);
}

#[test]
fn nelly_longarms_cannot_submerge_a_unit_dragged_onto_dry_land() {
    let mut state = realm();
    let nelly = put(&mut state, "Nelly Longarms", 0, 7, Region::Surface);
    let victim = put(&mut state, "Ten-tonne Slug", 1, 9, Region::Surface);
    let hook = abilities(&state, 0, nelly)[0];
    choose(&mut state, hook);
    choose(&mut state, shoot(CardinalDirection::East));
    assert_eq!(square(&state, victim), 7);
    assert!(!actions(&state, 0).contains(&yes(victim)), "no water to sink into");
}

// --- One-shot Wizard ---

#[test]
fn one_shot_wizard_genesis_shoots_a_one_damage_projectile() {
    let mut state = realm();
    let target = put(&mut state, "Ten-tonne Slug", 1, 9, Region::Surface);
    let wizard = cast_minion(&mut state, "One-shot Wizard", 7);
    assert!(actions(&state, 0).contains(&yes(wizard)), "shoot is offered");
    assert!(actions(&state, 0).contains(&no()), "Spellcaster is offered");
    choose(&mut state, yes(wizard));
    choose(&mut state, shoot(CardinalDirection::East));
    assert_eq!(unit(&state, target).damage, 1);
}

#[test]
fn one_shot_wizard_genesis_can_gain_spellcaster_for_the_turn_only() {
    let mut state = realm();
    let wizard = cast_minion(&mut state, "One-shot Wizard", 7);
    choose(&mut state, no());
    assert!(unit(&state, wizard).temp_keywords.has(sorcery_engine::cards::Keywords::SPELLCASTER));
    assert!(state.unit_keywords(&unit(&state, wizard)).has(sorcery_engine::cards::Keywords::SPELLCASTER));
    pass_turn(&mut state);
    assert!(!state.unit_keywords(&unit(&state, wizard)).has(sorcery_engine::cards::Keywords::SPELLCASTER));
}

// --- Recurring Specter ---

fn defend_offered(state: &GameState, defender: u16) -> bool {
    actions(state, unit(state, defender).controller)
        .iter()
        .any(|a| matches!(a, Action::Defend { units } if units.contains(&defender)))
}

#[test]
fn recurring_specter_cannot_defend_where_a_foot_soldier_can() {
    let mut state = realm();
    let specter = put(&mut state, "Recurring Specter", 0, 7, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.active_player = 1;
    act(&mut state, 1, Action::AttackUnit { attacker_id: attacker, target_id: target });
    assert!(defend_offered(&state, soldier));
    assert!(!defend_offered(&state, specter), "Can't defend");
}

#[test]
fn recurring_specter_may_be_cast_from_its_owners_cemetery_and_leaves_it() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Recurring Specter"));
    state.players[0].cemetery.push(card("Foot Soldier"));
    let from_cemetery = Action::CastCemeteryMinion { cemetery_idx: 0, sq: 0, region: Region::Surface };
    assert!(actions(&state, 0).contains(&from_cemetery), "offered from the cemetery");
    let soldier = Action::CastCemeteryMinion { cemetery_idx: 1, sq: 0, region: Region::Surface };
    assert!(!actions(&state, 0).contains(&soldier), "only the Specter may be cast from the cemetery");
    let mut enemy_view = state.clone();
    enemy_view.players[0].cemetery.clear();
    enemy_view.players[1].cemetery.push(card("Recurring Specter"));
    assert!(
        !actions(&enemy_view, 0).iter().any(|a| matches!(a, Action::CastCemeteryMinion { .. })),
        "not from an opponent's cemetery"
    );
    let before = state.units.len();
    let mana = state.available_mana(0);
    act(&mut state, 0, from_cemetery);
    assert_eq!(state.units.len(), before + 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Foot Soldier")]);
    assert_eq!(state.available_mana(0), mana - 2, "pays its cost");
}

#[test]
fn pudge_butcher_is_immobile() {
    let mut state = realm();
    let pudge = put(&mut state, "Pudge Butcher", 0, 7, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, pudge)).has(Keywords::IMMOBILE));
    let offered = actions(&state, 0);
    assert!(!offered.iter().any(|a| match a {
        Action::MoveUnit { unit_id, .. } => *unit_id == pudge,
        Action::MoveByPath { unit_id, path, .. } => *unit_id == pudge && !path.is_empty(),
        _ => false,
    }));
    assert!(offered.contains(&Action::MoveByPath {
        unit_id: pudge, path: Default::default(), attack: None,
    }), "Immobile prevents steps but not activating Move and Attack");
}

fn artifact_ids(state: &GameState) -> Vec<u16> {
    state.artifacts.iter().map(|a| a.id).collect()
}

fn cemetery_choice(owner: u8, index: u16) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: usize::from(index) }) }
}

/// Ends the active player's turn and takes the other player's draw, stopping at any start trigger.
fn end_turn(state: &mut GameState) {
    act(state, state.active_player, Action::EndTurn);
}

fn take_draw(state: &mut GameState) {
    act(state, state.active_player, Action::DrawChoice { deck: DeckChoice::Spellbook });
}

// --- Scavenging Fiend ---

#[test]
fn scavenging_fiend_conjures_a_chosen_broken_artifact_from_either_cemetery_here() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Meat Hook"));
    state.players[0].cemetery.push(card("Foot Soldier"));
    state.players[1].cemetery.push(card("Fail-not Bow"));
    let fiend = cast_minion(&mut state, "Scavenging Fiend", 7);
    let chosen = [cemetery_choice(0, 0), cemetery_choice(1, 0)];
    let offered = actions(&state, 0);
    assert!(chosen.iter().all(|a| offered.contains(a)), "an artifact from each cemetery");
    assert_eq!(offered.len(), 2, "minions in a cemetery are not broken artifacts");
    assert!(actions(&state, 1).is_empty(), "only the Fiend's controller chooses");
    let mut mine = state.clone();
    choose(&mut mine, chosen[0]);
    assert_eq!(mine.artifacts.len(), 1);
    let hook = mine.artifacts[0];
    assert_eq!((hook.card, hook.sq, hook.region, hook.carried_by), (card("Meat Hook"), 7, Region::Surface, None));
    assert_eq!((hook.owner, hook.controller), (0, 0));
    assert_eq!(mine.players[0].cemetery.as_slice(), &[card("Foot Soldier")]);
    choose(&mut state, chosen[1]);
    let bow = state.artifacts[0];
    assert_eq!((bow.card, bow.owner, bow.controller, bow.sq), (card("Fail-not Bow"), 1, 0, square(&state, fiend)));
    assert!(state.players[1].cemetery.is_empty(), "the physical card left the opponent's cemetery");
}

/// Codex, Automaton: "Automatons are artifacts that are minions."
#[test]
fn an_automaton_returns_from_a_cemetery_as_a_minion() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Undertaker Engine"));
    cast_minion(&mut state, "Scavenging Fiend", 7);
    choose(&mut state, cemetery_choice(0, 0));
    let engine = state.units.iter().find(|u| u.card == card("Undertaker Engine")).expect("a minion");
    assert_eq!((engine.sq, engine.controller), (7, 0));
    assert!(state.artifacts.is_empty());

    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    state.players[0].cemetery.push(card("Undertaker Engine"));
    cast_minion(&mut state, "The Lady of the Lake", 7);
    choose(&mut state, cemetery_choice(0, 0));
    assert!(state.units.iter().any(|u| u.card == card("Undertaker Engine") && u.sq == 7));
    assert!(state.artifacts.is_empty());
}

#[test]
fn scavenging_fiend_with_no_broken_artifact_does_nothing() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Foot Soldier"));
    cast_minion(&mut state, "Scavenging Fiend", 7);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseCemeteryCard { .. })));
    assert!(state.artifacts.is_empty());
}

// --- Mother Nature ---

fn nature_realm(top: &str) -> (GameState, u16) {
    let mut state = realm();
    let mother = put(&mut state, "Mother Nature", 0, 7, Region::Surface);
    state.players[0].spellbook.push(card(top));
    end_turn(&mut state);
    take_draw(&mut state);
    end_turn(&mut state);
    (state, mother)
}

#[test]
fn mother_nature_may_summon_a_revealed_top_minion_here_at_the_start_of_the_turn() {
    let (state, _) = nature_realm("Bosk Troll");
    assert_eq!(state.active_player, 0);
    let mut declined = state.clone();
    let book = state.players[0].spellbook.len();
    let mut accepted = state;
    let offered = actions(&accepted, 0);
    assert!(offered.iter().any(|a| matches!(a, Action::ChooseEntity { entity_id: Some(_) })));
    assert!(offered.contains(&no()));
    let units = accepted.units.len();
    let mana = accepted.available_mana(0);
    let mother_sq = 7;
    let yes_action = offered.into_iter().find(|a| matches!(a, Action::ChooseEntity { entity_id: Some(_) })).unwrap();
    choose(&mut accepted, yes_action);
    assert_eq!(accepted.units.len(), units + 1);
    let troll = accepted.units.last().unwrap();
    assert_eq!((troll.card, troll.sq, troll.controller), (card("Bosk Troll"), mother_sq, 0));
    assert_eq!(accepted.players[0].spellbook.len(), book - 1);
    assert_eq!(accepted.available_mana(0), mana, "summoned, not cast: no mana");
    choose(&mut declined, no());
    assert_eq!(declined.players[0].spellbook.len(), book, "the revealed spell stays on top");
    assert_eq!(declined.players[0].spellbook.last(), Some(&card("Bosk Troll")));
    assert!(actions(&declined, 0).contains(&Action::DrawChoice { deck: DeckChoice::Spellbook }));
}

#[test]
fn mother_nature_shows_both_players_the_spell_until_it_leaves_the_top() {
    let observe = |state: &GameState, player: u8| {
        sorcery_engine::ecs::observation::observe(state, player.try_into().unwrap(), &registry())
    };
    let top = card("Bosk Troll");
    let (mut state, mother) = nature_realm("Bosk Troll");
    for player in [0, 1] {
        let view = observe(&state, player);
        assert_eq!(view.players[0].revealed_spellbook_top, Some(top));
        assert_eq!(view.visible_choices.contains(&yes(mother)), player == 0);
    }
    let mut declined = state.clone();
    choose(&mut declined, no());
    assert_eq!(observe(&declined, 1).players[0].revealed_spellbook_top, Some(top));
    take_draw(&mut declined);
    let drawn = &observe(&declined, 1).players[0];
    assert_eq!(drawn.revealed_spellbook_top, None);
    assert_eq!(drawn.revealed_hand, [top]);

    choose(&mut state, yes(mother));
    take_draw(&mut state);
    let summoned = &observe(&state, 1).players[0];
    assert_eq!(summoned.revealed_spellbook_top, None);
    assert!(summoned.revealed_hand.is_empty());
    let (other, _) = nature_realm("Zap!");
    assert_eq!(observe(&other, 1).players[0].revealed_spellbook_top, Some(card("Zap!")));
}

#[test]
fn a_removed_public_top_is_hidden_during_remaining_spellbook_choices() {
    use sorcery_engine::ecs::observation::observe;
    use sorcery_engine::engine::SearchPick;
    let mut state = realm();
    put(&mut state, "Mother Nature", 0, 7, Region::Surface);
    let top = card("Raal Dromedary");
    state.players[0].spellbook = vec![card("Zap!"), card("Namira Cheetah"), top].into();
    state.players[0].hand.push(card("Browse"));
    end_turn(&mut state);
    take_draw(&mut state);
    end_turn(&mut state);
    choose(&mut state, no());
    choose(&mut state, Action::DrawChoice { deck: DeckChoice::Atlas });
    let seen = |s: &GameState| observe(s, 1u8.try_into().unwrap(), &registry()).players[0].revealed_spellbook_top;
    assert_eq!(seen(&state), Some(top));

    let mut browse = state.clone();
    let caster_id = avatar(&browse, 0);
    choose(&mut browse, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    choose(&mut browse, Action::ChooseLookedDeckCard { slot: 0 });
    assert!(browse.has_pending_response());
    assert_eq!(seen(&browse), None);

    let unit_id = cast_minion(&mut state, "Kingswood Poachers", 7);
    choose(&mut state, Action::OrderEntryKeyword { unit_id });
    choose(&mut state, Action::ChoosePlayer { player: 0 });
    choose(&mut state, Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(top)) });
    assert!(state.has_pending_response());
    assert_eq!(seen(&state), None);
}

#[test]
fn searching_out_the_only_revealed_spell_clears_both_players_knowledge() {
    use sorcery_engine::ecs::observation::observe;
    use sorcery_engine::engine::SearchPick;
    let mut state = realm();
    put(&mut state, "Mother Nature", 0, 7, Region::Surface);
    let angel = card("Avenging Angel");
    state.players[0].spellbook = vec![angel].into();
    end_turn(&mut state);
    take_draw(&mut state);
    end_turn(&mut state);
    choose(&mut state, no());
    choose(&mut state, Action::DrawChoice { deck: DeckChoice::Atlas });
    let seen = |s: &GameState| observe(s, 1u8.try_into().unwrap(), &registry()).players[0].revealed_spellbook_top;
    assert_eq!(seen(&state), Some(angel));
    cast_minion(&mut state, "Apostles of Thamariel", 6);
    choose(&mut state, Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(angel)) });
    choose(&mut state, Action::ChooseDestination { dest: Loc { sq: 8, region: Region::Surface } });
    assert!(state.players[0].spellbook.is_empty());
    assert_eq!(seen(&state), None);
    assert_eq!(observe(&state, 0u8.try_into().unwrap(), &registry()).known_spellbook, None);
}

#[test]
fn mother_nature_reveals_a_non_minion_and_leaves_it_on_top_without_a_prompt() {
    let mut state = realm();
    put(&mut state, "Mother Nature", 0, 7, Region::Surface);
    let spell = card("Zap!");
    state.players[0].spellbook.push(spell);
    end_turn(&mut state);
    take_draw(&mut state);
    let before = state.players[0].spellbook.clone();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 1, Action::EndTurn, &registry(), &mut trace).unwrap();
    assert_eq!(state.players[0].spellbook, before);
    assert_eq!(trace.iter().filter(|hit| hit.card == spell && matches!(
        hit.hook_kind, HookKind::SearchReveal { source } if source == card("Mother Nature")
    )).count(), 1);
    let view = sorcery_engine::ecs::observation::observe(&state, 0.try_into().unwrap(), &registry());
    assert_eq!(view.known_spellbook.and_then(|ends| ends.top), Some(spell));
    assert!(actions(&state, 0).contains(&Action::DrawChoice { deck: DeckChoice::Spellbook }));
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })));
}

#[test]
fn mother_nature_does_nothing_while_silenced() {
    let mut state = realm();
    let mother = put(&mut state, "Mother Nature", 0, 7, Region::Surface);
    unit_mut(&mut state, mother).silenced = true;
    state.players[0].spellbook.push(card("Bosk Troll"));
    end_turn(&mut state);
    take_draw(&mut state);
    state.players[1].spellbook.push(card("Bosk Troll"));
    end_turn(&mut state);
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })), "silenced");
}

// --- Unland Angler ---

#[test]
fn unland_angler_pulls_each_adjacent_enemy_minion_a_step_toward_it_only_while_submerged() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    let angler = put(&mut state, "Unland Angler", 0, 7, Region::Underwater);
    let near = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let north = put(&mut state, "Foot Soldier", 1, 12, Region::Surface);
    let diagonal = put(&mut state, "Plumed Pegasus", 1, 11, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let mut surfaced = state.clone();
    unit_mut(&mut surfaced, angler).region = Region::Surface;
    for state in [&mut state, &mut surfaced] {
        end_turn(state);
        take_draw(state);
        end_turn(state);
    }
    assert_eq!([square(&state, near), square(&state, north)], [7, 7], "adjacent enemies step onto the Angler's square");
    assert_eq!(square(&state, diagonal), 11, "a diagonal neighbour is nearby, not adjacent");
    assert_eq!(square(&state, far), 9, "two squares away is not adjacent");
    assert_eq!(square(&state, ally), 6, "allies stay");
    assert_eq!(unit(&state, near).region, Region::Surface);
    assert_eq!(square(&surfaced, near), 8, "a surfaced Angler does nothing");
}

#[test]
fn unland_angler_does_not_pull_avatars_or_enemy_minions_that_are_not_atop_a_site() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    put(&mut state, "Unland Angler", 0, 7, Region::Underwater);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 8;
    let burrowed = put(&mut state, "Cave Trolls", 1, 12, Region::Underground);
    end_turn(&mut state);
    take_draw(&mut state);
    end_turn(&mut state);
    assert_eq!(square(&state, enemy_avatar), 8, "Avatars are not minions");
    assert_eq!(square(&state, burrowed), 12, "only minions atop sites are pulled");
}

/// FAQ ygoDG8fb7HS97qCW69tLJe, Megamoeba pulled or pushed: "Choose a specific location it occupies and pull / push a
/// single pseudopod from there."
#[test]
fn unland_angler_draws_a_pseudopod_from_a_megamoeba_atop_an_adjacent_site() {
    for (grown, pulled) in [(&[8][..], true), (&[9], false), (&[9, 8], true), (&[8, 9], true), (&[8, 7], false)] {
        let mut state = realm();
        set_site(&mut state, 7, "Stream");
        put(&mut state, "Unland Angler", 0, 7, Region::Underwater);
        let amoeba = put(&mut state, "Megamoeba", 1, grown[0], Region::Surface);
        for &sq in &grown[1..] {
            sorcery_engine::effects::move_unit_to(&mut state, amoeba, sq, Region::Surface);
        }
        let held = state.unit_power(&unit(&state, amoeba));
        end_turn(&mut state);
        take_draw(&mut state);
        end_turn(&mut state);
        let now = unit(&state, amoeba);
        assert_eq!(state.unit_power(&now), held + i16::from(pulled), "{grown:?}");
        assert!(!pulled || sorcery_engine::ecs::geometry::occupies(&state, &now, Loc { sq: 7, region: Region::Surface }), "{grown:?}");
    }
}

// --- Moon Clan Werewolf ---

#[test]
fn moon_clan_werewolf_sacrifices_an_allied_mortal_to_arrive_from_hand_at_its_location() {
    let mut state = realm();
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let beast = put(&mut state, "Ten-tonne Slug", 0, 8, Region::Surface);
    sorcery_engine::effects::grant_ward(&mut state, mortal);
    let enemy = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    state.players[0].hand.push(card("Moon Clan Werewolf"));
    let mana = state.available_mana(0);
    let from_mortal = abilities(&state, 0, mortal);
    assert_eq!(from_mortal.len(), 1);
    assert!(abilities(&state, 0, beast).is_empty(), "a Beast is not a Mortal");
    assert!(abilities(&state, 0, enemy).is_empty() && abilities(&state, 1, enemy).is_empty(), "allied only");
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, from_mortal[0], &registry(), &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card == card("Moon Clan Werewolf")
        && matches!(hit.hook_kind, HookKind::HandPlacement { dest, .. } if dest.sq == 7)));
    assert!(!trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::CemeteryPlacement { .. })));
    assert!(!alive(&state, mortal), "sacrificed");
    assert!(state.players[0].hand.is_empty());
    let wolf = state.units.iter().find(|u| u.card == card("Moon Clan Werewolf")).expect("summoned");
    assert_eq!((wolf.sq, wolf.region, wolf.controller), (7, Region::Surface, 0));
    assert_eq!(state.available_mana(0), mana, "no mana");
}

#[test]
fn moon_clan_werewolf_is_only_offered_while_it_is_in_hand() {
    let mut state = realm();
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    assert!(abilities(&state, 0, mortal).is_empty());
    state.players[0].hand.push(card("Moon Clan Werewolf"));
    assert_eq!(abilities(&state, 0, mortal).len(), 1);
    state.active_player = 1;
    assert!(abilities(&state, 0, mortal).is_empty(), "only on its controller's turn");
}

// --- Sneak Thief ---

fn thief_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let thief = put(&mut state, "Sneak Thief", 0, 7, Region::Surface);
    unit_mut(&mut state, thief).stealth = true;
    let victim = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 1, 7, Region::Surface, Some(victim));
    let hook = state.artifacts[0].id;
    (state, thief, victim, hook)
}

#[test]
fn sneak_thief_taps_to_steal_a_carried_artifact_and_stays_stealthed() {
    let (mut state, thief, victim, hook) = thief_realm();
    let steal = abilities(&state, 0, thief);
    assert_eq!(steal.len(), 1);
    choose(&mut state, steal[0]);
    assert_eq!(state.artifacts[0].carried_by, Some(thief));
    assert!(unit(&state, thief).tapped);
    assert!(unit(&state, thief).stealth, "stays Stealthed");
    assert!(state.artifacts.iter().all(|a| a.carried_by != Some(victim)));
    assert_eq!(artifact_ids(&state), vec![hook]);
    assert!(abilities(&state, 0, thief).is_empty(), "tapped");
}

// Codex, Carrying Artifacts: an artifact "must share at least one location with the unit that's carrying it".
#[test]
fn sneak_thief_takes_an_artifact_from_another_part_of_an_oversized_unit() {
    let mut state = realm();
    let giant = put(&mut state, "Mountain Giant", 1, 6, Region::Surface);
    let thief = put(&mut state, "Sneak Thief", 0, 7, Region::Surface);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 1, 11, Region::Surface, Some(giant));
    let steal = abilities(&state, 0, thief);
    choose(&mut state, steal[0]);
    let hook = &state.artifacts[0];
    assert_eq!((hook.sq, hook.carried_by), (7, Some(thief)));
}

#[test]
fn sneak_thief_needs_another_unit_here_that_carries_something() {
    let (state, thief, victim, _) = thief_realm();
    let mut elsewhere = state.clone();
    unit_mut(&mut elsewhere, victim).sq = 8;
    elsewhere.artifacts[0].sq = 8;
    assert!(abilities(&elsewhere, 0, thief).is_empty(), "not at its location");
    let mut dropped = state.clone();
    dropped.artifacts[0].carried_by = None;
    assert!(abilities(&dropped, 0, thief).is_empty(), "nothing in anyone's hands");
    let mut sick = state.clone();
    unit_mut(&mut sick, thief).entered_turn = 3;
    assert!(abilities(&sick, 0, thief).is_empty(), "summoning sick");
    let mut hidden = state.clone();
    unit_mut(&mut hidden, victim).stealth = true;
    assert!(abilities(&hidden, 0, thief).is_empty(), "cannot target what it cannot see");
}

#[test]
fn sneak_thief_is_stopped_by_a_ward_on_the_target_unit() {
    let (mut state, thief, victim, _) = thief_realm();
    unit_mut(&mut state, victim).ward = true;
    let steal = abilities(&state, 0, thief)[0];
    choose(&mut state, steal);
    assert_eq!(state.artifacts[0].carried_by, Some(victim), "the Ward absorbs the theft");
    assert!(!unit(&state, victim).ward);
    assert!(unit(&state, thief).tapped);
}

// --- Ormund Harpooneers ---

fn harpoon_realm() -> (GameState, u16) {
    let mut state = realm();
    set_site(&mut state, 8, "Stream");
    let harpooner = put(&mut state, "Ormund Harpooneers", 0, 7, Region::Surface);
    (state, harpooner)
}

#[test]
fn ormund_harpooneers_hit_a_minion_above_or_below_an_adjacent_water_site_and_pull_it_here() {
    let (mut state, harpooner) = harpoon_realm();
    let above = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let below = put(&mut state, "Unland Eel", 1, 8, Region::Underwater);
    let offered = abilities(&state, 0, harpooner);
    assert_eq!(offered.len(), 2);
    let mut other = state.clone();
    choose(&mut state, offered[0]);
    assert!(unit(&state, harpooner).tapped);
    let hit = state.units.iter().find(|u| u.id == above).unwrap();
    assert_eq!((hit.damage, hit.sq, hit.region), (1, 7, Region::Surface), "1 damage then pulled here");
    choose(&mut other, offered[1]);
    let eel = other.units.iter().find(|u| u.id == below).unwrap();
    assert_eq!((eel.damage, eel.sq, eel.region), (1, 7, Region::Surface), "pulled to the Harpooneers' own location");
}

#[test]
fn ormund_harpooneers_ignore_land_sites_avatars_and_minions_already_here() {
    let (mut state, harpooner) = harpoon_realm();
    put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
    put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 8;
    assert!(abilities(&state, 0, harpooner).is_empty());
}

#[test]
fn ormund_harpooneers_pulling_a_warded_minion_spends_the_ward_instead() {
    let (mut state, harpooner) = harpoon_realm();
    let target = put(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    unit_mut(&mut state, target).ward = true;
    let hit = abilities(&state, 0, harpooner)[0];
    choose(&mut state, hit);
    let target = unit(&state, target);
    assert_eq!((target.damage, target.sq, target.ward), (0, 8, false));
    assert!(unit(&state, harpooner).tapped);
}

// --- Shackled Demon ---

#[test]
fn shackled_demon_enters_disabled_until_an_adjacent_spellcaster_taps_to_release_it() {
    let mut state = realm();
    let wizard = put(&mut state, "Apprentice Wizard", 0, 8, Region::Surface);
    let soldier = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let demon = cast_minion(&mut state, "Shackled Demon", 7);
    assert!(unit(&state, demon).is_disabled(), "enters shackled");
    let release = abilities(&state, 0, wizard);
    assert_eq!(release.len(), 1, "an adjacent Spellcaster can release it");
    assert!(abilities(&state, 0, soldier).is_empty(), "a Foot Soldier is not a Spellcaster");
    let mut far = state.clone();
    unit_mut(&mut far, wizard).sq = 9;
    assert!(abilities(&far, 0, wizard).is_empty(), "not adjacent");
    choose(&mut state, release[0]);
    assert!(!unit(&state, demon).is_disabled());
    assert!(unit(&state, wizard).tapped);
}

// --- Megalurker ---

/// Player 1's Bosk Troll kills player 0's Foot Soldier on turn 3, then player 0's turn 4 begins.
fn lurker_realm(killer_sq: u8) -> (GameState, u16) {
    lurker_realm_with("Bosk Troll", killer_sq)
}

fn lurker_realm_with(killer_card: &str, killer_sq: u8) -> (GameState, u16) {
    let mut state = realm();
    let victim = put(&mut state, "Foot Soldier", 0, killer_sq, Region::Surface);
    let killer = put(&mut state, killer_card, 1, killer_sq, Region::Surface);
    state.active_player = 1;
    act(&mut state, 1, Action::AttackUnit { attacker_id: killer, target_id: victim });
    assert!(!alive(&state, victim));
    end_turn(&mut state);
    take_draw(&mut state);
    (state, killer)
}

#[test]
fn megalurker_may_drag_the_killer_of_an_ally_that_died_last_turn_from_an_adjacent_site() {
    let (state, killer) = lurker_realm(7);
    let mut declined = state.clone();
    let mut state = state;
    cast_minion(&mut state, "Megalurker", 6);
    assert!(actions(&state, 0).contains(&yes(killer)));
    assert!(actions(&state, 0).contains(&no()));
    choose(&mut state, yes(killer));
    assert_eq!(square(&state, killer), 6, "dragged here");
    cast_minion(&mut declined, "Megalurker", 6);
    choose(&mut declined, no());
    assert_eq!(square(&declined, killer), 7);
}

#[test]
fn megalurker_needs_an_adjacent_killer_and_a_death_from_last_turn() {
    let (mut far, _) = lurker_realm(9);
    cast_minion(&mut far, "Megalurker", 6);
    assert!(!actions(&far, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })), "two squares away");
    let (mut late, _) = lurker_realm(7);
    end_turn(&mut late);
    take_draw(&mut late);
    end_turn(&mut late);
    take_draw(&mut late);
    cast_minion(&mut late, "Megalurker", 6);
    assert!(!actions(&late, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })), "two turns ago");
}

#[test]
fn megalurker_can_drag_a_killer_into_its_region_but_an_avatar_stops_on_the_surface() {
    let (mut state, killer) = lurker_realm_with("Cave Trolls", 7);
    let lurker = cast_minion_at(&mut state, "Megalurker", 6, Region::Underground);
    assert_eq!(unit(&state, lurker).region, Region::Underground, "Burrowing lets it be cast underground");
    choose(&mut state, yes(killer));
    assert_eq!((square(&state, killer), unit(&state, killer).region), (6, Region::Underground));

    let mut state = realm();
    let victim = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 7;
    state.active_player = 1;
    act(&mut state, 1, Action::AttackUnit { attacker_id: enemy_avatar, target_id: victim });
    assert!(!alive(&state, victim));
    end_turn(&mut state);
    take_draw(&mut state);
    let lurker = cast_minion_at(&mut state, "Megalurker", 6, Region::Underground);
    assert_eq!(unit(&state, lurker).region, Region::Underground);
    choose(&mut state, yes(enemy_avatar));
    assert_eq!((square(&state, enemy_avatar), unit(&state, enemy_avatar).region), (6, Region::Surface));
}

#[test]
fn sneak_thief_enters_with_stealth_and_the_other_printed_keywords_are_read() {
    let mut state = realm();
    let thief = cast_minion(&mut state, "Sneak Thief", 7);
    assert!(state.unit_keywords(&unit(&state, thief)).has(Keywords::STEALTH));
    let angler = put(&mut state, "Unland Angler", 0, 8, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, angler)).has(Keywords::SUBMERGE));
}

// --- Maze Minotaur ---

fn walk(state: &mut GameState, player: u8, id: u16, dest: u8) -> bool {
    let r = apply(state, player, Action::MoveUnit { unit_id: id, dest: surface(dest) });
    r.is_ok()
}

#[test]
fn maze_minotaur_keeps_enemy_minions_from_moving_themselves_out_of_the_nine_nearby_locations() {
    let mut state = realm();
    let minotaur = put(&mut state, "Maze Minotaur", 0, 7, Region::Surface);
    let inside = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let outside = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    state.active_player = 1;
    let mut trapped = state.clone();
    assert!(!walk(&mut trapped, 1, inside, 9), "the way out of the maze is shut");
    let mut within = state.clone();
    assert!(walk(&mut within, 1, inside, 3), "square 3 is still inside the maze");
    let mut entering = state.clone();
    unit_mut(&mut entering, inside).sq = 3;
    assert!(walk(&mut entering, 1, outside, 8), "an outsider may walk in");
    state.active_player = 0;
    assert!(walk(&mut state, 0, ally, 17), "allied minions are free to leave");
    assert_eq!(square(&state, minotaur), 7);
}

#[test]
fn maze_minotaur_does_not_hold_avatars_or_work_while_silenced_or_disabled() {
    let mut state = realm();
    let minotaur = put(&mut state, "Maze Minotaur", 0, 7, Region::Surface);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 8;
    let inside = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    state.active_player = 1;
    let mut avatar_state = state.clone();
    assert!(walk(&mut avatar_state, 1, enemy_avatar, 9), "Avatars are not minions");
    let mut silenced = state.clone();
    unit_mut(&mut silenced, minotaur).silenced = true;
    assert!(walk(&mut silenced, 1, inside, 9));
    let mut disabled = state.clone();
    unit_mut(&mut disabled, minotaur).disabled = true;
    assert!(walk(&mut disabled, 1, inside, 9));
    assert!(!walk(&mut state, 1, inside, 9));
}

// --- The Lady of the Lake ---

fn lady_realm() -> (GameState, u16) {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    state.players[0].cemetery.push(card("Foot Soldier"));
    state.players[0].cemetery.push(card("Ten-tonne Slug"));
    state.players[0].cemetery.push(card("Meat Hook"));
    state.players[1].cemetery.push(card("Foot Soldier"));
    let lady = cast_minion(&mut state, "The Lady of the Lake", 7);
    (state, lady)
}

#[test]
fn lady_of_the_lake_brings_back_a_mortal_and_shuffles_herself_into_the_spellbook() {
    let (mut state, lady) = lady_realm();
    let offered = actions(&state, 0);
    assert!(offered.contains(&cemetery_choice(0, 0)), "a Mortal");
    assert!(offered.contains(&cemetery_choice(0, 2)), "an artifact");
    assert!(!offered.contains(&cemetery_choice(0, 1)), "a Beast is not a Mortal");
    assert!(offered.contains(&Action::ChooseCemeteryCard { card: None }));
    assert!(!offered.iter().any(|a| matches!(a, Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 1, .. }) })), "own cemetery only");
    let book = state.players[0].spellbook.len();
    choose(&mut state, cemetery_choice(0, 0));
    assert!(state.unit_index(lady).is_none(), "she leaves play");
    let soldier = state.units.iter().find(|u| u.card == card("Foot Soldier") && u.controller == 0 && u.sq == 7).expect("summoned here");
    assert_eq!(soldier.region, Region::Surface);
    assert_eq!(state.players[0].spellbook.len(), book + 1);
    assert!(state.players[0].spellbook.contains(&card("The Lady of the Lake")));
    assert!(!state.players[0].cemetery.contains(&card("The Lady of the Lake")));
    assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == card("Foot Soldier")).count(), 0);
}

#[test]
fn lady_of_the_lake_conjures_an_artifact_and_declining_keeps_her_on_the_board() {
    let (state, lady) = lady_realm();
    let mut declined = state.clone();
    let mut state = state;
    choose(&mut state, cemetery_choice(0, 2));
    assert!(state.unit_index(lady).is_none());
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!((state.artifacts[0].card, state.artifacts[0].sq), (card("Meat Hook"), 7));
    let book = declined.players[0].spellbook.len();
    choose(&mut declined, Action::ChooseCemeteryCard { card: None });
    assert!(alive(&declined, lady));
    assert_eq!(declined.players[0].spellbook.len(), book);
    assert!(declined.artifacts.is_empty());
}

#[test]
fn unpaid_cemetery_summon_leaves_the_source_in_play() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    set_site(&mut state, 8, "Mock Court");
    let wizard = card("Apprentice Wizard");
    state.players[0].cemetery.push(wizard);
    let source = cast_minion(&mut state, "The Lady of the Lake", 7);
    set_mana(&mut state, 0, 0);
    let book = state.players[0].spellbook.clone();
    choose(&mut state, cemetery_choice(0, 0));
    assert!(state.players[0].banished.contains(&wizard));
    assert!(state.players[0].cemetery.is_empty());
    assert!(alive(&state, source));
    assert_eq!(state.players[0].spellbook, book);
    assert!(!state.has_pending_response());
}

#[test]
fn cemetery_summon_runs_genesis_before_returning_the_same_source() {
    let mut state = realm();
    set_site(&mut state, 7, "Stream");
    let name = "The Lady of the Lake";
    state.players[0].cemetery.push(card("Cauldron Crones"));
    let source = cast_minion(&mut state, name, 7);
    let book = state.players[0].spellbook.clone();
    choose(&mut state, cemetery_choice(0, 0));
    assert!(alive(&state, source));
    assert_eq!(state.players[0].spellbook, book);
    let sacrifice = Action::ChooseEntity { entity_id: Some(source) };
    let pass = Action::ChooseEntity { entity_id: None };
    assert_eq!(actions(&state, 0), vec![sacrifice, pass]);

    let mut kept = state.clone();
    choose(&mut kept, pass);
    assert_eq!(kept.players[0].spellbook.len(), book.len() + 1);
    assert!(kept.players[0].spellbook.contains(&card(name)));
    assert!(!alive(&kept, source));
    assert!(!kept.has_pending_response());

    choose(&mut state, sacrifice);
    assert!(!alive(&state, source));
    assert!(state.players[0].cemetery.contains(&card(name)));
    assert_eq!(state.players[0].spellbook.len(), book.len() - 1);
    assert!(!state.players[0].spellbook.contains(&card(name)));
    assert!(!state.has_pending_response());
}

#[test]
fn lady_of_the_lake_does_nothing_without_a_mortal_or_artifact_in_the_cemetery() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Ten-tonne Slug"));
    let lady = cast_minion(&mut state, "The Lady of the Lake", 7);
    assert!(alive(&state, lady));
    assert!(!state.has_pending_response());
}

#[test]
fn lady_of_the_lake_is_a_submerging_spellcaster() {
    let mut state = realm();
    let lady = put(&mut state, "The Lady of the Lake", 0, 7, Region::Surface);
    let keywords = state.unit_keywords(&unit(&state, lady));
    assert!(keywords.has(Keywords::SPELLCASTER) && keywords.has(Keywords::SUBMERGE));
}

// --- Sir Yvain ---

fn yvain_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let beast = put(&mut state, "Beast of Burden", 0, 8, Region::Surface);
    let other = put(&mut state, "Beast of Burden", 0, 1, Region::Surface);
    let enemy = put(&mut state, "Beast of Burden", 1, 6, Region::Surface);
    put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let yvain = cast_minion(&mut state, "Sir Yvain", 7);
    choose(&mut state, Action::OrderGenesis { unit_id: yvain });
    assert!(state.artifacts.is_empty());
    assert!(actions(&state, 1).is_empty());
    let offered = actions(&state, 0);
    assert!(offered.contains(&yes(beast)) && offered.contains(&yes(other)));
    assert!(!offered.contains(&yes(enemy)), "allied Beasts only");
    assert_eq!(offered.iter().filter(|a| matches!(a, Action::ChooseEntity { .. })).count(), 2, "not the Foot Soldier");
    (state, yvain, beast, other)
}

#[test]
fn sir_yvain_and_his_chosen_beast_have_plus_two_power_while_adjacent() {
    let (mut state, yvain, beast, other) = yvain_realm();
    let (knight_before, beast_before) = (state.unit_attack(&unit(&state, yvain)), state.unit_attack(&unit(&state, beast)));
    choose(&mut state, yes(beast));
    assert_eq!(state.unit_attack(&unit(&state, yvain)), knight_before + 2);
    assert_eq!(state.artifacts[0].carried_by, Some(yvain));
    assert_eq!(state.unit_attack(&unit(&state, beast)), beast_before + 2);
    assert_eq!(state.unit_defence(&unit(&state, beast)), 2 + 2, "defence rises with power too");
    let unchosen = state.unit_attack(&unit(&state, other));
    assert_eq!(unchosen, beast_before, "the other Beast is unchanged");
    let mut apart = state.clone();
    unit_mut(&mut apart, beast).sq = 9;
    assert_eq!(apart.unit_attack(&unit(&apart, yvain)), knight_before, "not adjacent");
    assert_eq!(apart.unit_attack(&unit(&apart, beast)), beast_before);
    let mut silenced = state.clone();
    unit_mut(&mut silenced, yvain).silenced = true;
    assert_eq!(silenced.unit_attack(&unit(&silenced, beast)), beast_before, "silenced Yvain gives nothing");
}

#[test]
fn sir_yvain_bonus_ends_when_the_beast_leaves_play() {
    let (mut state, yvain, beast, _) = yvain_realm();
    let before = state.unit_attack(&unit(&state, yvain));
    choose(&mut state, yes(beast));
    sorcery_engine::effects::bounce_minion(&mut state, beast);
    assert_eq!(state.unit_attack(&unit(&state, yvain)), before);
}

#[test]
fn sir_yvain_carries_a_lance() {
    let mut state = realm();
    let yvain = put(&mut state, "Sir Yvain", 0, 7, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, yvain)).has(Keywords::LANCE));
}

// --- Magic helpers ---

/// Chain Lightning, an Air spell that targets any unit.
fn bolt(state: &mut GameState, caster: u16, target: u16) -> Result<(), &'static str> {
    state.players[0].hand.clear();
    let hand_idx = 0;
    state.players[0].hand.push(card("Chain Lightning"));
    set_mana(state, 0, 20);
    let target_sq = Some(square(state, target));
    apply(state, 0, Action::CastMagic { hand_idx, caster_id: caster, target_sq, target_unit: Some(target) })
}

/// Lightning Bolt (an Air spell) at the unit standing on `sq`.
fn air_bolt(state: &mut GameState, caster: u16, sq: u8) -> Result<(), &'static str> {
    state.players[0].hand.clear();
    let hand_idx = 0;
    state.players[0].hand.push(card("Lightning Bolt"));
    set_mana(state, 0, 20);
    apply(state, 0, Action::CastMagic { hand_idx, caster_id: caster, target_sq: Some(sq), target_unit: None })
}

// --- Thing in the Ice ---

#[test]
fn thing_in_the_ice_is_disabled_through_three_of_its_controllers_turns() {
    let mut state = realm();
    let thing = cast_minion(&mut state, "Thing in the Ice", 7);
    assert!(unit(&state, thing).is_disabled(), "enters frozen");
    for _ in 0..2 {
        pass_turn(&mut state);
        pass_turn(&mut state);
        assert!(unit(&state, thing).is_disabled(), "still frozen through its controller's turns 5 and 7");
    }
    pass_turn(&mut state);
    assert!(!unit(&state, thing).is_disabled(), "the ice melts when the third turn ends");
}

#[test]
fn thing_in_the_ice_cannot_be_targeted_by_magic_until_the_ice_melts() {
    let mut state = realm();
    let thing = cast_minion(&mut state, "Thing in the Ice", 7);
    let ally = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let caster = avatar(&state, 0);
    let mut frozen = state.clone();
    assert!(bolt(&mut frozen, caster, thing).is_err(), "Magic cannot target it");
    let r = bolt(&mut frozen.clone(), caster, ally);
    assert!(r.is_ok(), "other minions are fair game: {r:?}");
    for _ in 0..6 {
        pass_turn(&mut state);
    }
    assert!(!unit(&state, thing).is_disabled());
    let r = bolt(&mut state, caster, thing);
    assert!(r.is_ok(), "once the ice melts it can be targeted: {r:?} turn {} active {} thing {:?}", state.turn, state.active_player, state.unit_index(thing));
}

// --- Wind Sylph ---

#[test]
fn wind_sylph_may_push_a_unit_here_one_step_after_casting_a_magic_spell() {
    let mut state = realm();
    let sylph = put(&mut state, "Wind Sylph", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let adjacent = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    air_bolt(&mut state, sylph, 9).unwrap();
    assert!(state.unit_index(far).is_none(), "Lightning Bolt resolves before the push");
    assert_eq!(square(&state, adjacent), 8);
    let offered = actions(&state, 0);
    assert!(state.has_pending_response());
    assert!(offered.contains(&no()));
    let to_8 = Action::ChooseUnitStep { unit_id: enemy, dest: Loc { sq: 8, region: Region::Surface } };
    assert!(offered.contains(&to_8));
    assert!(offered.iter().all(|a| !matches!(a, Action::ChooseUnitStep { unit_id: id, .. } if *id == adjacent)), "only units here");
    let mut declined = state.clone();
    choose(&mut state, to_8);
    assert_eq!(square(&state, enemy), 8);
    choose(&mut declined, no());
    assert_eq!(square(&declined, enemy), 7);
}

#[test]
fn wind_sylph_does_not_trigger_when_another_unit_casts() {
    let mut state = realm();
    put(&mut state, "Wind Sylph", 0, 7, Region::Surface);
    let local = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    let avatar0 = avatar(&state, 0);
    air_bolt(&mut state, avatar0, 9).unwrap();
    assert!(state.unit_index(far).is_none(), "the other caster's spell resolves");
    assert_eq!(square(&state, local), 7);
    assert!(!state.has_pending_response());
}

// --- Seraphim ---

#[test]
fn seraphim_transfers_a_nearby_ward_onto_a_nearby_minion_at_the_end_of_the_turn() {
    let mut state = realm();
    let seraphim = put(&mut state, "Seraphim", 0, 7, Region::Surface);
    let holder = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 0, 9, Region::Surface);
    unit_mut(&mut state, holder).ward = true;
    act(&mut state, 0, Action::EndTurn);
    let pick_from = Action::ChooseWard { bearer: Some(WardBearer::Unit(holder)) };
    assert!(actions(&state, 0).contains(&pick_from));
    assert!(actions(&state, 0).contains(&Action::ChooseWard { bearer: None }));
    choose(&mut state, pick_from);
    let offered = actions(&state, 0);
    let to_target = Action::ChooseWard { bearer: Some(WardBearer::Unit(target)) };
    assert!(offered.contains(&to_target));
    assert!(!offered.iter().any(|a| matches!(a, Action::ChooseWard { bearer: Some(WardBearer::Unit(id)) } if *id == far)), "not nearby");
    let _ = seraphim;
    choose(&mut state, to_target);
    assert!(!unit(&state, holder).ward);
    assert!(unit(&state, target).ward);
}

#[test]
fn seraphim_can_move_a_ward_onto_monks_of_kobalsa() {
    // "Can't be modified, except by Wards."
    let mut state = realm();
    put(&mut state, "Seraphim", 0, 7, Region::Surface);
    let holder = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let monks = put(&mut state, "Monks of Kobalsa", 0, 6, Region::Surface);
    unit_mut(&mut state, holder).ward = true;
    act(&mut state, 0, Action::EndTurn);
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Unit(holder)) });
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Unit(monks)) });
    assert!(unit(&state, monks).ward && !unit(&state, holder).ward);
}

#[test]
fn seraphim_can_move_a_ward_onto_a_site_and_may_decline() {
    let mut state = realm();
    let seraphim = put(&mut state, "Seraphim", 0, 7, Region::Surface);
    // Its own Ward is nearby too.
    unit_mut(&mut state, seraphim).ward = false;
    let mut no_ward = state.clone();
    act(&mut no_ward, 0, Action::EndTurn);
    assert_eq!(no_ward.active_player, 1, "no decline-only prompt when no Ward is available");

    let holder = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    unit_mut(&mut state, holder).ward = true;
    let mut declined = state.clone();
    act(&mut state, 0, Action::EndTurn);
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Unit(holder)) });
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Site(12)) });
    assert!(state.sites[12].unwrap().ward);
    assert!(!unit(&state, holder).ward);
    act(&mut declined, 0, Action::EndTurn);
    choose(&mut declined, Action::ChooseWard { bearer: None });
    assert!(unit(&declined, holder).ward);
}

// --- Nightmare ---

#[test]
fn nightmare_may_push_each_enemy_minion_here_to_an_adjacent_location_or_the_void() {
    let mut state = realm();
    state.sites[9] = None;
    put(&mut state, "Nightmare", 0, 8, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    let offered = actions(&state, 0);
    let to = |sq: u8, region: Region, id: u16| Action::ChooseUnitStep { unit_id: id, dest: Loc { sq, region } };
    let victim = if offered.contains(&to(3, Region::Surface, first)) { first } else { second };
    let other = if victim == first { second } else { first };
    assert!(offered.contains(&to(3, Region::Surface, victim)), "adjacent location");
    assert!(offered.contains(&to(9, Region::Void, victim)), "adjacent void");
    assert!(offered.iter().all(|a| !matches!(a, Action::ChooseUnitStep { unit_id: id, .. } if *id == ally)));
    choose(&mut state, to(3, Region::Surface, victim));
    assert_eq!(square(&state, victim), 3);
    choose(&mut state, no());
    assert_eq!(square(&state, other), 8, "declined");
    let _ = ally;
}

#[test]
fn nightmare_banishes_a_minion_without_voidwalk_pushed_into_the_void() {
    let mut state = realm();
    state.sites[9] = None;
    put(&mut state, "Nightmare", 0, 8, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    choose(&mut state, Action::ChooseUnitStep { unit_id: victim, dest: Loc { sq: 9, region: Region::Void } });
    assert!(state.unit_index(victim).is_none(), "a minion in the void is banished");
}

#[test]
fn wind_sylph_and_seraphim_carry_their_printed_keywords() {
    let mut state = realm();
    let sylph = put(&mut state, "Wind Sylph", 0, 7, Region::Surface);
    let seraphim = put(&mut state, "Seraphim", 0, 8, Region::Surface);
    let sylph = state.unit_keywords(&unit(&state, sylph));
    assert!(sylph.has(Keywords::AIRBORNE) && sylph.has(Keywords::SPELLCASTER));
    let seraphim = state.unit_keywords(&unit(&state, seraphim));
    assert!(seraphim.has(Keywords::AIRBORNE));
}

fn kill(state: &mut GameState, id: u16) {
    sorcery_engine::effects::kill_minion(state, id);
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
}

// --- Scourge Zombies ---

fn zombies_realm() -> GameState {
    let mut state = realm();
    state.players[0].cemetery.push(card("Scourge Zombies"));
    state
}

#[test]
fn scourge_zombies_may_return_tapped_where_an_allied_mortal_died_on_land() {
    let mut state = zombies_realm();
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    kill(&mut state, mortal);
    assert!(state.has_pending_response());
    assert!(actions(&state, 1).is_empty(), "only the Zombies' controller chooses");
    let mut declined = state.clone();
    choose(&mut state, yes(mortal));
    let zombies = state.units.iter().find(|u| u.card == card("Scourge Zombies")).expect("returned");
    assert_eq!((zombies.sq, zombies.region, zombies.controller, zombies.tapped), (7, Region::Surface, 0, true));
    assert!(!state.players[0].cemetery.contains(&card("Scourge Zombies")));
    choose(&mut declined, no());
    assert!(declined.players[0].cemetery.contains(&card("Scourge Zombies")));
    assert!(!declined.units.iter().any(|u| u.card == card("Scourge Zombies")));
}

#[test]
fn scourge_zombies_ignore_water_non_mortals_enemy_mortals_and_an_empty_cemetery() {
    let mut water = zombies_realm();
    set_site(&mut water, 7, "Stream");
    let swimmer = put(&mut water, "Foot Soldier", 0, 7, Region::Surface);
    kill(&mut water, swimmer);
    assert!(!water.has_pending_response(), "a water site is not land");
    let mut beast = zombies_realm();
    let slug = put(&mut beast, "Ten-tonne Slug", 0, 7, Region::Surface);
    kill(&mut beast, slug);
    assert!(!beast.has_pending_response(), "not a Mortal");
    let mut enemy = zombies_realm();
    let foe = put(&mut enemy, "Foot Soldier", 1, 7, Region::Surface);
    kill(&mut enemy, foe);
    assert!(!enemy.has_pending_response(), "not allied");
    let mut empty = realm();
    let mortal = put(&mut empty, "Foot Soldier", 0, 7, Region::Surface);
    kill(&mut empty, mortal);
    assert!(!empty.has_pending_response(), "no Zombies in the cemetery");
}

#[test]
fn scourge_zombies_dying_with_the_mortal_do_not_come_back_at_once() {
    let mut state = realm();
    let zombies = put(&mut state, "Scourge Zombies", 0, 7, Region::Surface);
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    kill(&mut state, zombies);
    // Zombies are now in the cemetery; a second Mortal dying afterwards does trigger them.
    assert!(!state.has_pending_response());
    kill(&mut state, mortal);
    assert!(state.has_pending_response());
}

// --- Mordric Druids ---

fn druids_realm() -> (GameState, u16, u16) {
    let mut state = realm();
    state.sites[5] = Some(Site::played(card("Valley"), 0, 5));
    let druids = put(&mut state, "Mordric Druids", 0, 6, Region::Surface);
    let attacker = put(&mut state, "Bosk Troll", 1, 5, Region::Surface);
    state.active_player = 1;
    (state, druids, attacker)
}

#[test]
fn mordric_druids_reflect_the_life_lost_to_an_undefended_attack_nearby() {
    let (mut state, druids, attacker) = druids_realm();
    let _ = druids;
    let (mine, theirs) = (state.avatar_of(0).unwrap().life, state.avatar_of(1).unwrap().life);
    let power = state.unit_attack(&unit(&state, attacker));
    act(&mut state, 1, Action::AttackSite { attacker_id: attacker, sq: 5 });
    act(&mut state, 0, Action::Defend { units: Picks::NONE });
    while state.has_pending_response() {
        let who = state.action_player();
        let a = actions(&state, who).into_iter().next().expect("a response");
        act(&mut state, who, a);
    }
    assert_eq!(state.avatar_of(0).unwrap().life, mine - power, "the site's controller lost life");
    assert_eq!(state.avatar_of(1).unwrap().life, theirs - power, "and so did the attacker's controller");
}

fn undefended_site_attack(state: &mut GameState, attacker: u16) {
    act(state, 1, Action::AttackSite { attacker_id: attacker, sq: 5 });
    act(state, 0, Action::Defend { units: Picks::NONE });
    while state.has_pending_response() {
        let who = state.action_player();
        let a = actions(state, who).into_iter().next().expect("a response");
        act(state, who, a);
    }
}

#[test]
fn mordric_druids_need_to_be_nearby_and_active() {
    let (state, druids, attacker) = druids_realm();
    let theirs = state.avatar_of(1).unwrap().life;
    let mut far = state.clone();
    unit_mut(&mut far, druids).sq = 17;
    undefended_site_attack(&mut far, attacker);
    assert_eq!(far.avatar_of(1).unwrap().life, theirs, "not nearby");
    let mut silenced = state.clone();
    unit_mut(&mut silenced, druids).silenced = true;
    undefended_site_attack(&mut silenced, attacker);
    assert_eq!(silenced.avatar_of(1).unwrap().life, theirs, "silenced");
}

#[test]
fn mordric_druids_are_a_spellcaster() {
    let mut state = realm();
    let druids = put(&mut state, "Mordric Druids", 0, 6, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, druids)).has(Keywords::SPELLCASTER));
}

// --- Nosferatu ---

#[test]
fn nosferatu_resummons_beneath_the_starting_square_and_is_banished_if_he_dies_again_this_turn() {
    let mut state = realm();
    let nosferatu = cast_minion(&mut state, "Nosferatu", 8);
    kill(&mut state, nosferatu);
    let back = state.units.iter().find(|u| u.card == card("Nosferatu")).expect("resummoned");
    assert_eq!((back.sq, back.region, back.controller), (2, Region::Underground, 0), "beneath the home row middle");
    assert!(!state.players[0].cemetery.contains(&card("Nosferatu")), "he did not visit the cemetery");
    assert_ne!(back.id, nosferatu, "a new occurrence cannot inherit stale targets");
    assert_eq!(back.damage, 0);
    assert_eq!(back.entered_turn, state.turn, "a new arrival");
    let id = back.id;
    kill(&mut state, id);
    assert!(!state.units.iter().any(|u| u.card == card("Nosferatu")), "dies again: gone");
    assert!(!state.players[0].cemetery.contains(&card("Nosferatu")));
    assert!(state.players[0].banished.contains(&card("Nosferatu")), "banished instead");
}

#[test]
fn nosferatu_may_come_back_again_on_a_later_turn() {
    let mut state = realm();
    let nosferatu = put(&mut state, "Nosferatu", 0, 8, Region::Surface);
    kill(&mut state, nosferatu);
    pass_turn(&mut state);
    pass_turn(&mut state);
    let id = state.units.iter().find(|u| u.card == card("Nosferatu")).unwrap().id;
    kill(&mut state, id);
    assert!(state.units.iter().any(|u| u.card == card("Nosferatu")), "a new turn, a new life");
}

#[test]
fn nosferatu_dies_for_good_when_the_starting_square_cannot_hold_him() {
    let mut state = realm();
    state.sites[2] = None;
    let nosferatu = put(&mut state, "Nosferatu", 0, 8, Region::Surface);
    kill(&mut state, nosferatu);
    assert!(!state.units.iter().any(|u| u.card == card("Nosferatu")));
}

#[test]
fn nosferatu_enters_fresh_and_triggers_nearby_summon_rules() {
    let mut state = realm();
    set_site_card(&mut state, 4, "Kingdom of Agartha");
    let nymph = put(&mut state, "Winter Nymph", 1, 3, Region::Underground);
    let old = put(&mut state, "Nosferatu", 0, 8, Region::Surface);
    unit_mut(&mut state, old).temp_power = 3;
    unit_mut(&mut state, old).skip_untap = true;
    kill(&mut state, old);
    let new = state.units.iter().find(|u| u.card == card("Nosferatu")).unwrap();
    assert_ne!(new.id, old);
    assert!(state.unit_index(old).is_none());
    assert!(alive(&state, nymph));
    assert!(new.tapped, "a nearby Winter Nymph saw the summon");
    assert_eq!(new.temp_power, 0);
    assert!(!new.skip_untap);
    assert_eq!(new.entered_turn, state.turn);
}

#[test]
fn failed_resummon_leaves_the_physical_card_to_death_cleanup() {
    for exhausted in [true, false] {
        let mut state = realm();
        let original = put(&mut state, "Nosferatu", 0, 8, Region::Surface);
        unit_mut(&mut state, original).controller = 1;
        if exhausted {
            state.next_id = 0;
        } else {
            state.sites[17] = None;
        }
        kill(&mut state, original);
        assert!(state.unit_index(original).is_none());
        assert_eq!(state.players[0].cemetery.as_slice(), &[card("Nosferatu")]);
        assert!(state.players[1].cemetery.is_empty());
        assert!(state.players.iter().all(|p| p.banished.is_empty()));
    }
}

#[test]
fn nosferatu_is_airborne_and_burrowing() {
    let mut state = realm();
    let id = put(&mut state, "Nosferatu", 0, 8, Region::Surface);
    let keywords = state.unit_keywords(&unit(&state, id));
    assert!(keywords.has(Keywords::AIRBORNE) && keywords.has(Keywords::BURROWING));
}

// --- Drawing cards: Sir Pellinore, Sir Perceval, Queen of Midland ---

fn spellbook() -> Action {
    Action::ChooseDeck { deck: Some(DeckChoice::Spellbook) }
}

fn atlas() -> Action {
    Action::ChooseDeck { deck: Some(DeckChoice::Atlas) }
}

fn hand(state: &GameState, player: u8) -> usize {
    state.players[usize::from(player)].hand.len()
}

fn pellinore_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let knight = put(&mut state, "Sir Pellinore", 0, 7, Region::Surface);
    let strong = put(&mut state, "Bosk Troll", 1, 12, Region::Surface);
    let weak = put(&mut state, "Foot Soldier", 1, 13, Region::Surface);
    (state, knight, strong, weak)
}

#[test]
fn sir_pellinore_draws_a_card_from_the_chosen_deck_after_killing_the_strongest_enemy_minion() {
    let (mut state, knight, strong, _) = pellinore_realm();
    unit_mut(&mut state, strong).sq = 7;
    state.active_player = 0;
    let (spells, sites) = (state.players[0].spellbook.len(), state.players[0].atlas.len());
    act(&mut state, 0, Action::AttackUnit { attacker_id: knight, target_id: strong });
    while state.has_pending_response() && !actions(&state, 0).contains(&spellbook()) {
        let who = state.action_player();
        let a = actions(&state, who).into_iter().next().expect("a response");
        act(&mut state, who, a);
    }
    assert!(!alive(&state, strong), "the lance kills the Troll");
    let offered = actions(&state, 0);
    assert!(offered.contains(&spellbook()) && offered.contains(&atlas()), "spellbook or atlas");
    choose(&mut state, atlas());
    assert_eq!(state.players[0].atlas.len(), sites - 1);
    assert_eq!(state.players[0].spellbook.len(), spells);
    assert_eq!(hand(&state, 0), 1);
}

#[test]
fn sir_pellinore_does_not_draw_for_a_weaker_enemy_minion() {
    let (mut state, knight, strong, weak) = pellinore_realm();
    let _ = strong;
    unit_mut(&mut state, weak).sq = 7;
    state.active_player = 0;
    act(&mut state, 0, Action::AttackUnit { attacker_id: knight, target_id: weak });
    while state.has_pending_response() {
        let who = state.action_player();
        let a = actions(&state, who).into_iter().next().expect("a response");
        assert!(!matches!(a, Action::ChooseDeck { .. }), "no draw prompt");
        act(&mut state, who, a);
    }
    assert!(!alive(&state, weak));
    assert_eq!(hand(&state, 0), 0);
}

#[test]
fn sir_pellinore_has_charge_and_lance() {
    let mut state = realm();
    let knight = put(&mut state, "Sir Pellinore", 0, 7, Region::Surface);
    let keywords = state.unit_keywords(&unit(&state, knight));
    assert!(keywords.has(Keywords::CHARGE) && keywords.has(Keywords::LANCE));
}

#[test]
fn queen_of_midland_lets_a_player_draw_back_while_an_opponent_holds_more_cards() {
    let mut state = realm();
    put(&mut state, "Queen of Midland", 1, 12, Region::Surface);
    let mut declined = state.clone();
    let mut already = state.clone();
    already.players[1].hand.push(card("Foot Soldier"));
    sorcery_engine::engine::draw_spellbook(&mut state, 0, 1);
    assert!(state.has_pending_response());
    assert!(actions(&state, 0).is_empty(), "only the Queen's controller chooses");
    assert!(actions(&state, 1).contains(&Action::ChooseDeck { deck: None }));
    choose(&mut state, spellbook());
    assert_eq!((hand(&state, 0), hand(&state, 1)), (1, 1));
    assert!(!state.has_pending_response(), "back to level, so the Queen stops");
    sorcery_engine::engine::draw_spellbook(&mut declined, 0, 1);
    choose(&mut declined, Action::ChooseDeck { deck: None });
    assert_eq!(hand(&declined, 1), 0);
    sorcery_engine::engine::draw_spellbook(&mut already, 0, 1);
    assert!(!already.has_pending_response(), "not more cards than the Queen's controller");
}

fn site_pick(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

#[test]
fn sir_perceval_draws_and_reactivates_his_genesis_when_he_enters_the_chosen_site() {
    let mut state = realm();
    let perceval = cast_minion(&mut state, "Sir Perceval", 7);
    assert!(actions(&state, 0).is_empty(), "an opponent chooses the site");
    assert!(actions(&state, 1).contains(&site_pick(8)));
    choose(&mut state, site_pick(8));
    assert!(!state.has_pending_response());
    // Entering any other site does nothing.
    let mut elsewhere = state.clone();
    unit_mut(&mut elsewhere, perceval).entered_turn = 1;
    act(&mut elsewhere, 0, Action::MoveUnit { unit_id: perceval, dest: surface(6) });
    assert!(!elsewhere.has_pending_response());
    assert_eq!(hand(&elsewhere, 0), 0);

    unit_mut(&mut state, perceval).entered_turn = 1;
    act(&mut state, 0, Action::MoveUnit { unit_id: perceval, dest: surface(8) });
    assert!(actions(&state, 0).contains(&spellbook()) && actions(&state, 0).contains(&atlas()));
    choose(&mut state, spellbook());
    assert_eq!(hand(&state, 0), 1, "drew a card");
    assert!(actions(&state, 1).contains(&site_pick(9)), "the opponent chooses again");
    choose(&mut state, site_pick(9));
    assert!(!state.has_pending_response());
}

// --- Witherwing Hero ---

fn hero_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let ally = cast_minion(&mut state, "Beast of Burden", 7);
    let hero = put(&mut state, "Witherwing Hero", 0, 7, Region::Surface);
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = 0;
    state.players[0].hand.clear();
    let attacker = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    state.active_player = 1;
    (state, hero, ally, attacker)
}

#[test]
fn witherwing_hero_returns_a_weaker_attacked_ally_to_hand_and_the_attack_ends_without_a_strike() {
    let (mut state, hero, ally, attacker) = hero_realm();
    let before = unit(&state, attacker).damage;
    act(&mut state, 1, Action::AttackUnit { attacker_id: attacker, target_id: ally });
    assert!(actions(&state, 0).contains(&yes(hero)), "offered to the defender");
    assert!(actions(&state, 0).contains(&Action::PassAttackResponses));
    choose(&mut state, yes(hero));
    assert!(!alive(&state, ally), "left play");
    assert_eq!(state.players[0].hand, vec![card("Beast of Burden")], "back in its owner's hand");
    // Other units here may still defend; with nobody defending the attacker has nothing to strike.
    choose(&mut state, Action::Defend { units: Picks::NONE });
    assert!(!state.has_pending_response());
    assert_eq!(unit(&state, attacker).damage, before, "the attacker does not strike");
    assert!(alive(&state, hero));
}

#[test]
fn witherwing_hero_is_not_offered_for_a_stronger_ally_the_hero_itself_or_when_disabled() {
    let (state, hero, ally, attacker) = hero_realm();
    let mut stronger = state.clone();
    let giant = put(&mut stronger, "Sir Pellinore", 0, 7, Region::Surface);
    act(&mut stronger, 1, Action::AttackUnit { attacker_id: attacker, target_id: giant });
    assert!(!actions(&stronger, 0).contains(&yes(hero)), "Sir Pellinore is not weaker");
    let _ = giant;
    let mut itself = state.clone();
    let flyer = put(&mut itself, "Witherwing Hero", 1, 7, Region::Surface);
    act(&mut itself, 1, Action::AttackUnit { attacker_id: flyer, target_id: hero });
    assert!(!actions(&itself, 0).contains(&yes(hero)));
    let mut silenced = state.clone();
    unit_mut(&mut silenced, hero).silenced = true;
    act(&mut silenced, 1, Action::AttackUnit { attacker_id: attacker, target_id: ally });
    assert!(!actions(&silenced, 0).contains(&yes(hero)));
    let mut elsewhere = state.clone();
    unit_mut(&mut elsewhere, hero).sq = 8;
    act(&mut elsewhere, 1, Action::AttackUnit { attacker_id: attacker, target_id: ally });
    assert!(!actions(&elsewhere, 0).contains(&yes(hero)), "only allies here");
}

#[test]
fn witherwing_hero_may_be_declined() {
    let (mut state, _, ally, attacker) = hero_realm();
    act(&mut state, 1, Action::AttackUnit { attacker_id: attacker, target_id: ally });
    choose(&mut state, Action::PassAttackResponses);
    assert!(state.players[0].hand.is_empty(), "the ally stays in play");
}

#[test]
fn witherwing_hero_is_airborne() {
    let mut state = realm();
    let hero = put(&mut state, "Witherwing Hero", 0, 7, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, hero)).has(Keywords::AIRBORNE));
}

// --- Rat King ---

fn rat_picks(state: &GameState) -> Vec<(CardId, u8)> {
    actions(state, 0)
        .into_iter()
        .filter_map(|a| match a {
            Action::SummonRevealed { card, sq, .. } => {
                Some((card, sq))
            }
            _ => None,
        })
        .collect()
}

/// A spellbook whose top six cards are `top`, with Foot Soldier beneath.
fn stack_top(state: &mut GameState, top: [&str; 6]) {
    let mut book = vec![card("Foot Soldier"); 20];
    book.extend(top.iter().rev().map(|name| card(name)));
    state.players[0].spellbook = book.into();
}

fn plague_rats(state: &GameState) -> Vec<u8> {
    let mut at: Vec<u8> =
        state.units.iter().filter(|u| u.card == card("Plague Rat")).map(|u| u.sq).collect();
    at.sort_unstable();
    at
}

#[test]
fn rat_king_genesis_summons_a_revealed_ordinary_rat_to_other_adjacent_sites_and_bottoms_the_rest() {
    let mut state = realm();
    stack_top(&mut state, ["Plague Rat", "Foot Soldier", "Plague Rat", "Bosk Troll", "Apprentice Wizard", "Foot Soldier"]);
    let before = state.players[0].spellbook.len();
    cast_minion(&mut state, "Rat King", 7);
    let picks = rat_picks(&state);
    assert_eq!(picks.len(), 1, "the two equal rats are one choice");
    assert!(picks.iter().all(|&(_, sq)| sq != 7), "other adjacent sites only");
    assert!(actions(&state, 0).contains(&Action::FinishSelection));
    choose(&mut state, Action::SummonRevealed { card: picks[0].0, sq: picks[0].1, region: Region::Surface });
    let second = rat_picks(&state);
    assert_eq!(second.len(), 1, "the second rat is still available");
    assert_ne!(second[0].1, picks[0].1, "a different site");
    choose(&mut state, Action::SummonRevealed { card: second[0].0, sq: second[0].1, region: Region::Surface });
    let bottom = |name| Action::BottomRevealed { card: card(name) };
    let seed = state.seed;
    assert_eq!(actions(&state, 0), [bottom("Foot Soldier"), bottom("Bosk Troll"), bottom("Apprentice Wizard")]);
    assert!(actions(&state, 1).is_empty());
    assert!(apply(&mut state, 0, bottom("Plague Rat")).is_err());
    assert!(apply(&mut state, 1, bottom("Bosk Troll")).is_err());
    choose(&mut state, bottom("Bosk Troll"));
    assert!(apply(&mut state, 0, bottom("Bosk Troll")).is_err());
    choose(&mut state, bottom("Apprentice Wizard"));
    assert!(!state.has_pending_response(), "two identical cards need no further choice");
    assert_eq!(state.seed, seed, "a search does not shuffle the rest");
    assert_eq!(&state.players[0].spellbook[..4],
        &["Foot Soldier", "Foot Soldier", "Apprentice Wizard", "Bosk Troll"].map(card));
    assert_eq!(plague_rats(&state).len(), 2);
    assert!(!plague_rats(&state).contains(&7));
    assert_eq!(state.players[0].spellbook.len(), before - 2, "six taken, four returned to the bottom");
    assert_eq!(hand(&state, 0), 0);
}

#[test]
fn rat_king_offers_each_ordinary_rat_and_never_the_elite_or_a_diagonal_site() {
    let mut state = realm();
    let rats = ["Cemetery Rats", "Granary Rats", "Plague Rat", "Sewer Rats"];
    stack_top(&mut state, [rats[0], "Rat King", rats[1], rats[2], "Foot Soldier", rats[3]]);
    cast_minion(&mut state, "Rat King", 7);
    let mut remaining = rats.map(card).to_vec();
    for (site, name) in [2, 6, 8, 12].into_iter().zip(rats.into_iter().rev()) {
        let mut offered = rat_picks(&state);
        offered.sort_by_key(|(card, _)| card.0);
        assert_eq!(offered, remaining.iter().map(|&c| (c, site)).collect::<Vec<_>>());
        choose(&mut state, Action::SummonRevealed { card: card(name), sq: site, region: Region::Surface });
        remaining.retain(|&c| c != card(name));
    }
    choose(&mut state, Action::BottomRevealed { card: card("Foot Soldier") });
    assert!(!state.has_pending_response());
    for (site, name) in [2, 6, 8, 12].into_iter().zip(rats.into_iter().rev()) {
        assert!(state.units.iter().any(|u| u.card == card(name) && u.sq == site));
    }
    assert_eq!(&state.players[0].spellbook[..2], &["Rat King", "Foot Soldier"].map(card));
}

#[test]
fn rat_king_may_decline_every_site_and_everything_goes_to_the_bottom() {
    let mut state = realm();
    stack_top(&mut state, ["Plague Rat", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier"]);
    let before = state.players[0].spellbook.len();
    cast_minion(&mut state, "Rat King", 7);
    let mut prompts = 0;
    while actions(&state, 0).contains(&Action::FinishSelection) {
        choose(&mut state, Action::FinishSelection);
        prompts += 1;
        assert!(prompts < 10);
    }
    assert_eq!(prompts, 4);
    choose(&mut state, Action::BottomRevealed { card: card("Plague Rat") });
    assert!(!state.has_pending_response());
    assert!(plague_rats(&state).is_empty());
    assert_eq!(state.players[0].spellbook.len(), before);
    assert_eq!(state.players[0].spellbook[..6].iter().filter(|&&c| c == card("Plague Rat")).count(), 1, "bottom of the spellbook");
}

#[test]
fn rat_king_private_window_tracks_unreserved_cards_even_when_none_can_enter() {
    use sorcery_engine::ecs::observation::observe;
    let view = |s: &GameState, seat: u8| observe(s, seat.try_into().unwrap(), &registry());
    let mut state = realm();
    let top = ["Bosk Troll", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier"];
    stack_top(&mut state, top);
    let mut other = state.clone();
    let mut changed = top;
    changed.swap(0, 5);
    stack_top(&mut other, changed);
    for s in [&mut state, &mut other] { cast_minion(s, "Rat King", 7); }
    assert_eq!(view(&state, 1), view(&other, 1));
    assert!(view(&state, 1).looked_deck.is_none());
    let own = view(&state, 0).looked_deck.unwrap();
    assert_eq!(own.source, card("Rat King"));
    assert_eq!(own.cards, top.map(card));
    assert!(!own.bottom_first);
    choose(&mut state, Action::BottomRevealed { card: card("Foot Soldier") });
    assert_eq!(view(&state, 0).looked_deck.unwrap().cards, top[..5].iter().map(|name| card(name)).collect::<Vec<_>>());
    choose(&mut state, Action::BottomRevealed { card: card("Bosk Troll") });
    assert!(!state.has_pending_response());
    assert!(view(&state, 0).looked_deck.is_none());
    assert_eq!(state.players[0].spellbook[4], card("Bosk Troll"));
}

#[test]
fn rat_king_with_no_rat_among_the_six_just_bottoms_them() {
    let mut state = realm();
    stack_top(&mut state, ["Foot Soldier"; 6]);
    let before = state.players[0].spellbook.len();
    cast_minion(&mut state, "Rat King", 7);
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].spellbook.len(), before);
}

#[test]
fn rat_king_deathrite_repeats_the_search_around_the_site_he_died_on() {
    let mut state = realm();
    let king = put(&mut state, "Rat King", 0, 7, Region::Surface);
    stack_top(&mut state, ["Plague Rat", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier", "Foot Soldier"]);
    kill(&mut state, king);
    let picks = rat_picks(&state);
    assert!(!picks.is_empty());
    choose(&mut state, Action::SummonRevealed { card: picks[0].0, sq: picks[0].1, region: Region::Surface });
    assert!(!state.has_pending_response());
    assert_eq!(plague_rats(&state).len(), 1);
}

// --- Those Who Linger ---

#[test]
fn those_who_linger_leave_a_ghoul_that_leaves_a_skeleton() {
    let mut state = realm();
    state.players[0].collection = vec![card("Ghoul"), card("Foot Soldier")];
    let linger = put(&mut state, "Those Who Linger", 0, 7, Region::Surface);
    let mut trace = Vec::new();
    sorcery_engine::effects::kill_minion(&mut state, linger);
    sorcery_engine::engine::check_state_based_with::<true, _>(&mut state, &registry(), &mut trace);
    assert!(trace.iter().any(|hit| hit.card == card("Ghoul")
        && matches!(hit.hook_kind, HookKind::CollectionPlacement { source, .. }
            if source == card("Those Who Linger"))));
    let ghoul = state.units.iter().find(|u| u.card == card("Ghoul")).expect("a Ghoul arrived").id;
    assert_eq!((square(&state, ghoul), unit(&state, ghoul).controller), (7, 0));
    assert_eq!(state.players[0].collection, vec![card("Foot Soldier")], "from the collection");
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton")));
    kill(&mut state, ghoul);
    let skeleton = state.units.iter().find(|u| u.card == card("Skeleton")).expect("a Skeleton token");
    assert_eq!((skeleton.sq, skeleton.controller), (7, 0));
    // The Skeleton is an ordinary token: its death leaves nothing behind.
    let id = skeleton.id;
    kill(&mut state, id);
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton") || u.card == card("Ghoul")));
}

#[test]
fn a_ghoul_that_was_not_left_by_those_who_linger_has_no_deathrite() {
    let mut state = realm();
    let ghoul = put(&mut state, "Ghoul", 0, 7, Region::Surface);
    kill(&mut state, ghoul);
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton")));
}

#[test]
fn those_who_linger_do_nothing_without_a_ghoul_in_the_collection() {
    let mut state = realm();
    state.players[0].collection.clear();
    let linger = put(&mut state, "Those Who Linger", 0, 7, Region::Surface);
    kill(&mut state, linger);
    assert!(!state.units.iter().any(|u| u.card == card("Ghoul")));
}

// --- Ultimate Horror ---

fn horror_realm() -> GameState {
    let mut state = realm();
    state.players[0].cemetery = vec![card("Phantom Steed"), card("Foot Soldier")].into();
    state.players[1].cemetery = vec![card("Lucid Dreamers")].into();
    state
}

#[test]
fn ultimate_horror_summons_each_dead_voidwalk_minion_to_a_nearby_site_of_the_players_choice() {
    let mut state = horror_realm();
    cast_minion(&mut state, "Ultimate Horror", 7);
    let offered = actions(&state, 0);
    assert!(offered.contains(&site_pick_loc(8, Region::Surface)) && offered.contains(&site_pick_loc(1, Region::Surface)));
    assert!(!offered.contains(&site_pick_loc(19, Region::Surface)), "nearby only");
    choose(&mut state, site_pick_loc(8, Region::Surface));
    choose(&mut state, site_pick_loc(6, Region::Surface));
    assert!(!state.has_pending_response());
    let steed = state.units.iter().find(|u| u.card == card("Phantom Steed")).expect("summoned");
    assert_eq!((steed.sq, steed.controller), (8, 0));
    let dreamers = state.units.iter().find(|u| u.card == card("Lucid Dreamers")).expect("from the opponent cemetery");
    assert_eq!((dreamers.sq, dreamers.controller), (6, 0), "the Horror controller summons it");
    assert_eq!(state.players[0].cemetery.to_vec(), vec![card("Foot Soldier")], "only Voidwalk minions left the cemetery");
    assert!(state.players[1].cemetery.is_empty());
}

fn site_pick_loc(sq: u8, region: Region) -> Action {
    Action::ChooseDestination { dest: Loc { sq, region } }
}

#[test]
fn ultimate_horror_may_summon_into_a_nearby_void() {
    let mut state = horror_realm();
    state.players[1].cemetery.clear();
    state.sites[8] = None;
    cast_minion(&mut state, "Ultimate Horror", 7);
    assert!(actions(&state, 0).contains(&site_pick_loc(8, Region::Void)), "a void square is offered");
    choose(&mut state, site_pick_loc(8, Region::Void));
    let steed = state.units.iter().find(|u| u.card == card("Phantom Steed")).unwrap();
    assert_eq!((steed.sq, steed.region), (8, Region::Void));
}

#[test]
fn ultimate_horror_offers_each_nearby_site_and_void_once() {
    let mut state = horror_realm();
    state.players[1].cemetery.clear();
    state.sites[8] = None;
    cast_minion(&mut state, "Ultimate Horror", 7);
    let offered: Vec<_> = actions(&state, 0).into_iter().filter(|a| matches!(a, Action::ChooseDestination { .. })).collect();
    let places = [1, 2, 3, 6, 7, 8, 11, 12, 13].map(|sq| site_pick_loc(sq, if sq == 8 { Region::Void } else { Region::Surface }));
    assert_eq!(offered.len(), places.len(), "{offered:?}");
    assert!(places.iter().all(|place| offered.contains(place)), "{offered:?}");
}

#[test]
fn ultimate_horror_does_nothing_with_no_dead_voidwalk_minion() {
    let mut state = realm();
    state.players[0].cemetery = vec![card("Foot Soldier")].into();
    cast_minion(&mut state, "Ultimate Horror", 7);
    assert!(!state.has_pending_response());
}

#[test]
fn ultimate_horror_is_airborne_and_voidwalk() {
    let mut state = realm();
    let id = put(&mut state, "Ultimate Horror", 0, 7, Region::Surface);
    let keywords = state.unit_keywords(&unit(&state, id));
    assert!(keywords.has(Keywords::AIRBORNE) && keywords.has(Keywords::VOIDWALK));
}

// --- Sir Balin ---

fn fight_out(state: &mut GameState, defender: u8) {
    while state.has_pending_response() {
        let who = state.action_player();
        let a = if who == defender && actions(state, who).contains(&Action::Defend { units: Picks::NONE }) {
            Action::Defend { units: Picks::NONE }
        } else {
            actions(state, who).into_iter().next().expect("a response")
        };
        act(state, who, a);
    }
}

#[test]
fn sir_balin_striking_an_avatar_destroys_its_site_and_burrows_the_other_minions_and_artifacts_there() {
    let mut state = realm();
    let balin = put(&mut state, "Sir Balin", 0, 7, Region::Surface);
    let foe_avatar = avatar(&state, 1);
    unit_mut(&mut state, foe_avatar).sq = 7;
    let digger = put(&mut state, "Cave Trolls", 1, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    sorcery_engine::effects::conjure_artifact_for(&mut state, "Meat Hook", 1, 7, Region::Surface, None);
    act(&mut state, 0, Action::AttackUnit { attacker_id: balin, target_id: foe_avatar });
    fight_out(&mut state, 1);
    assert!(state.sites[7].as_ref().is_some_and(|site| site.is_rubble), "the site is destroyed");
    assert_eq!(unit(&state, digger).region, Region::Underground, "a Burrowing minion survives the burrow");
    assert!(!alive(&state, ally), "a minion that cannot burrow does not survive it, allies included");
    assert_eq!(unit(&state, balin).region, Region::Surface, "Balin stays on top");
    assert_eq!(unit(&state, foe_avatar).region, Region::Surface, "an Avatar is not a minion");
    assert!(state.artifacts.iter().any(|a| a.sq == 7 && a.region == Region::Underground), "artifacts burrow");
}

#[test]
fn sir_balin_striking_a_minion_does_not_destroy_the_site() {
    let mut state = realm();
    let balin = put(&mut state, "Sir Balin", 0, 7, Region::Surface);
    let foe = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    act(&mut state, 0, Action::AttackUnit { attacker_id: balin, target_id: foe });
    fight_out(&mut state, 1);
    assert!(state.sites[7].as_ref().is_some_and(|site| !site.is_rubble));
}

#[test]
fn sir_balin_carries_a_lance() {
    let mut state = realm();
    let balin = put(&mut state, "Sir Balin", 0, 7, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, balin)).has(Keywords::LANCE));
}

// --- Sir Agravaine ---

fn agravaine_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let knight = put(&mut state, "Sir Agravaine", 0, 6, Region::Surface);
    let attacker = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Sir Perceval", 1, 7, Region::Surface);
    (state, knight, attacker, enemy)
}

#[test]
fn sir_agravaine_strikes_the_enemy_an_ally_attacked_next_to_him_and_keeps_stealth() {
    let (mut state, knight, attacker, enemy) = agravaine_realm();
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: enemy });
    fight_out(&mut state, 1);
    let power = state.unit_attack(&unit(&state, knight));
    assert_eq!(unit(&state, enemy).damage, 1 + power, "the ally's strike, then Agravaine's");
    assert!(state.unit_keywords(&unit(&state, knight)).has(Keywords::STEALTH), "stealth kept");
    assert!(alive(&state, knight));
}

#[test]
fn sir_agravaine_ignores_attacks_away_from_him_and_his_own() {
    let (mut state, knight, attacker, enemy) = agravaine_realm();
    unit_mut(&mut state, knight).sq = 17;
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: enemy });
    fight_out(&mut state, 1);
    assert_eq!(unit(&state, enemy).damage, 1, "not adjacent");

    let (mut state, knight, _, enemy) = agravaine_realm();
    unit_mut(&mut state, knight).sq = 7;
    let power = state.unit_attack(&unit(&state, knight));
    act(&mut state, 0, Action::AttackUnit { attacker_id: knight, target_id: enemy });
    fight_out(&mut state, 1);
    assert_eq!(unit(&state, enemy).damage, power, "only his own strike");
}

#[test]
fn sir_agravaines_second_strike_uses_his_strike_bonuses() {
    let (mut state, knight, attacker, _) = agravaine_realm();
    let enemy = put(&mut state, "Balor of the Evil Eye", 1, 7, Region::Surface);
    let id = 500;
    state.artifacts.push(sorcery_engine::state::Artifact {
        id, card: card("Peacemaker Arbalest"), owner: 0, controller: 0, sq: 6, region: Region::Surface,
        carried_by: Some(knight), tapped: false, facing: 0,
    });
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: enemy });
    fight_out(&mut state, 1);
    let power = state.unit_attack(&unit(&state, knight));
    assert_eq!(unit(&state, enemy).damage, 1 + power + 1, "the Arbalest adds 1 against Evil");
}

#[test]
fn sir_agravaine_has_stealth_and_movement() {
    let mut state = realm();
    let knight = put(&mut state, "Sir Agravaine", 0, 6, Region::Surface);
    assert!(state.unit_keywords(&unit(&state, knight)).has(Keywords::STEALTH));
}

// --- Swiven Scout ---

fn seen_hand(state: &GameState, viewer: u8, owner: u8) -> Vec<CardId> {
    let viewer = viewer.try_into().unwrap();
    sorcery_engine::ecs::observation::observe(state, viewer, &registry()).players[usize::from(owner)].revealed_hand.clone()
}

#[test]
fn swiven_scout_reveals_the_hand_of_an_enemy_avatar_in_its_range_of_motion() {
    let mut state = realm();
    state.players[1].hand.extend([card("Foot Soldier"), card("Valley")]);
    let scout = put(&mut state, "Swiven Scout", 0, 17, Region::Surface);
    // Avatar on 19 is two steps away and the Scout has Movement +1.
    assert_eq!(seen_hand(&state, 0, 1), vec![card("Foot Soldier"), card("Valley")]);
    assert_eq!(seen_hand(&state, 1, 1), vec![card("Foot Soldier"), card("Valley")], "revealed to everyone");
    assert!(seen_hand(&state, 1, 0).is_empty(), "it only exposes enemy Avatars");
    unit_mut(&mut state, scout).sq = 15;
    assert!(seen_hand(&state, 0, 1).is_empty(), "out of range");
}

#[test]
fn swiven_scout_stops_revealing_when_it_cannot_move_or_is_silenced() {
    let mut state = realm();
    state.players[1].hand.push(card("Foot Soldier"));
    let scout = put(&mut state, "Swiven Scout", 0, 18, Region::Surface);
    assert_eq!(seen_hand(&state, 0, 1).len(), 1);
    unit_mut(&mut state, scout).silenced = true;
    assert!(seen_hand(&state, 0, 1).is_empty(), "silenced");
    unit_mut(&mut state, scout).silenced = false;
    unit_mut(&mut state, scout).disabled = true;
    assert!(seen_hand(&state, 0, 1).is_empty(), "no range of motion while disabled");
}

#[test]
fn swiven_scout_has_movement_plus_one() {
    let mut state = realm();
    let scout = put(&mut state, "Swiven Scout", 0, 7, Region::Surface);
    assert_eq!(state.movement_range(&unit(&state, scout)), 2);
}

#[test]
fn swiven_scout_tracks_range_draws_and_overlapping_sources() {
    let mut state = realm();
    state.players[1].hand.push(card("Valley"));
    let first = put(&mut state, "Swiven Scout", 0, 16, Region::Surface);
    assert!(seen_hand(&state, 0, 1).is_empty());
    unit_mut(&mut state, first).sq = 17;
    assert_eq!(seen_hand(&state, 0, 1), [card("Valley")]);
    let second = put(&mut state, "Swiven Scout", 0, 18, Region::Surface);
    unit_mut(&mut state, first).sq = 16;
    sorcery_engine::engine::draw_spellbook(&mut state, 1, 1);
    assert_eq!(seen_hand(&state, 0, 1), [card("Valley"), card("Foot Soldier")]);
    unit_mut(&mut state, second).tapped = true;
    assert!(seen_hand(&state, 0, 1).is_empty());
    let enemy = avatar(&state, 1);
    unit_mut(&mut state, enemy).sq = 17;
    assert_eq!(seen_hand(&state, 0, 1).len(), 2);
}

#[test]
fn swiven_scout_changes_exposed_hand_with_controller() {
    let mut state = realm();
    state.players[0].hand.push(card("Valley"));
    state.players[1].hand.push(card("Foot Soldier"));
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).sq = 17;
    let scout = put(&mut state, "Swiven Scout", 0, 18, Region::Surface);
    assert_eq!(seen_hand(&state, 0, 1), [card("Foot Soldier")]);
    unit_mut(&mut state, scout).controller = 1;
    assert!(seen_hand(&state, 0, 1).is_empty());
    assert_eq!(seen_hand(&state, 1, 0), [card("Valley")]);
}

// --- Siege Giant ---

fn throw(giant: u16, ally: u16, sq: u8) -> Action {
    Action::ActivateAbility {
        source_id: giant,
        ability: Activation::ThrowUnit { unit_id: ally, sq },
    }
}

fn giant_realm() -> (GameState, u16, u16, u16) {
    let mut state = realm();
    let giant = put(&mut state, "Siege Giant", 0, 7, Region::Surface);
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let equal = put(&mut state, "Siege Giant", 0, 7, Region::Surface);
    (state, giant, ally, equal)
}

#[test]
fn siege_giant_throws_a_weaker_ally_here_to_a_nearby_location_once_per_turn() {
    let (mut state, giant, ally, equal) = giant_realm();
    let offered = abilities(&state, 0, giant);
    assert!(offered.contains(&throw(giant, ally, 13)), "diagonal nearby square");
    assert!(offered.contains(&throw(giant, ally, 1)));
    assert!(!offered.contains(&throw(giant, ally, 19)), "not nearby");
    assert!(!offered.contains(&throw(giant, ally, 7)), "not where it already is");
    assert!(!offered.iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::ThrowUnit { unit_id: id, .. }, .. } if *id == equal)), "not an equal");
    act(&mut state, 0, throw(giant, ally, 13));
    assert_eq!((square(&state, ally), unit(&state, ally).region), (13, Region::Surface));
    assert!(!unit(&state, giant).tapped, "throwing does not tap");
    // Once on your turn: nothing more this turn.
    let second = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    assert!(!abilities(&state, 0, giant).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::ThrowUnit { .. }, .. })), "already threw {second}");
    pass_turn(&mut state);
    pass_turn(&mut state);
    assert!(abilities(&state, 0, giant).iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::ThrowUnit { .. }, .. })), "again next turn");
}

#[test]
fn siege_giant_throws_its_avatar_but_not_enemies_or_while_disabled() {
    let (mut state, giant, _, _) = giant_realm();
    let foe = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let av = avatar(&state, 0);
    unit_mut(&mut state, av).sq = 7;
    let offered = abilities(&state, 0, giant);
    assert!(!offered.iter().any(|a| matches!(a, Action::ActivateAbility { ability: Activation::ThrowUnit { unit_id: id, .. }, .. } if *id == foe)));
    assert!(offered.contains(&throw(giant, av, 13)), "an Avatar is an ally");
    unit_mut(&mut state, giant).disabled = true;
    assert!(abilities(&state, 0, giant).is_empty());
}

// --- Monastery Gargoyle ---

fn can_be_carried(state: &GameState, airship: u16, rider: u16) -> bool {
    actions(state, 0).iter().any(|a| matches!(a, Action::PickUpCargo { unit_id, cargo } if *unit_id == airship && cargo.contains(&rider)))
}

#[test]
fn monastery_gargoyle_chooses_airborne_or_monument_at_the_start_and_end_of_its_controllers_turn() {
    let mut state = realm();
    let gargoyle = put(&mut state, "Monastery Gargoyle", 0, 7, Region::Surface);
    assert!(!state.unit_keywords(&unit(&state, gargoyle)).has(Keywords::AIRBORNE), "no form yet");
    act(&mut state, 0, Action::EndTurn);
    assert!(actions(&state, 0).contains(&yes(gargoyle)) && actions(&state, 0).contains(&no()), "end of turn choice");
    choose(&mut state, yes(gargoyle));
    assert!(state.unit_keywords(&unit(&state, gargoyle)).has(Keywords::AIRBORNE), "Airborne through the opponent's turn");
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    act(&mut state, 1, Action::EndTurn);
    assert!(actions(&state, 0).contains(&no()), "start of turn choice");
    choose(&mut state, no());
    assert!(!state.unit_keywords(&unit(&state, gargoyle)).has(Keywords::AIRBORNE), "a Monument is not Airborne");
}

/// Ends p0's turn and plays p1's, choosing `airborne` (or Monument) at both of the Gargoyle's triggers.
fn gargoyle_cycle(state: &mut GameState, gargoyle: u16, airborne: bool) {
    let choice = if airborne { yes(gargoyle) } else { no() };
    act(state, 0, Action::EndTurn);
    choose(state, choice);
    act(state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    act(state, 1, Action::EndTurn);
    choose(state, choice);
    act(state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
}

#[test]
fn a_monument_gargoyle_cannot_be_carried_but_an_airborne_one_can() {
    let mut state = realm();
    let gargoyle = put(&mut state, "Monastery Gargoyle", 0, 7, Region::Surface);
    let airship = put(&mut state, "Zephyranne Airship", 0, 7, Region::Surface);
    assert!(can_be_carried(&state, airship, gargoyle), "before any form is chosen");
    let mut monument = state.clone();
    gargoyle_cycle(&mut monument, gargoyle, false);
    assert!(!can_be_carried(&monument, airship, gargoyle), "Monuments cannot be carried");
    gargoyle_cycle(&mut state, gargoyle, true);
    assert!(can_be_carried(&state, airship, gargoyle), "an Airborne Gargoyle is an ordinary minion");
}

#[cfg(feature = "serde")]
#[test]
fn ordered_steps_and_pushes_reject_stale_choices_in_both_views() {
    use sorcery_engine::ecs::{observation::observe, snapshot::capture};
    fn reject(state: &mut GameState, player: u8, action: Action) {
        let views = |s: &GameState| [0, 1].map(|p| observe(s, p.try_into().unwrap(), &registry()));
        let before = (capture(state), views(state));
        assert!(apply(state, player, action).is_err());
        assert_eq!(before, (capture(state), views(state)));
    }
    let mut s = realm();
    let soldier = put(&mut s, "Foot Soldier", 0, 7, Region::Surface);
    let moves: Vec<_> = actions(&s, 0).into_iter().filter_map(|a| match a {
        Action::MoveUnit { unit_id, dest } if unit_id == soldier => Some(dest),
        _ => None,
    }).collect();
    assert_eq!(moves, [2, 6, 8, 12].map(surface));
    let step = Action::MoveUnit { unit_id: soldier, dest: surface(8) };
    reject(&mut s, 1, step);
    act(&mut s, 0, step);
    reject(&mut s, 0, step);

    let mut s = realm();
    let sylph = put(&mut s, "Wind Sylph", 0, 7, Region::Surface);
    let victim = put(&mut s, "Foot Soldier", 1, 7, Region::Surface);
    put(&mut s, "Foot Soldier", 1, 9, Region::Surface);
    air_bolt(&mut s, sylph, 9).unwrap();
    let mut expected = Vec::new();
    for id in [sylph, victim] {
        for sq in [2, 6, 8, 12] {
            expected.push(Action::ChooseUnitStep { unit_id: id, dest: Loc { sq, region: Region::Surface } });
        }
    }
    expected.push(no());
    assert_eq!(actions(&s, 0), expected);
    let push = expected[6];
    reject(&mut s, 1, push);
    let mut declined = s.clone();
    choose(&mut declined, no());
    reject(&mut declined, 0, push);
    assert_eq!(square(&declined, victim), 7);
    choose(&mut s, push);
    assert_eq!(square(&s, victim), 8);
    reject(&mut s, 0, push);
}
#[test]
fn illegal_oversized_entry_reveals_once_without_moving_the_matching_card() {
    let mut state = realm();
    put(&mut state, "Mother Nature", 0, 19, Region::Surface);
    let spell = card("Mountain Giant");
    state.players[0].spellbook.push(spell);
    end_turn(&mut state);
    take_draw(&mut state);
    let before = state.players[0].spellbook.clone();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 1, Action::EndTurn, &registry(), &mut trace).unwrap();
    assert_eq!(state.players[0].spellbook, before);
    assert_eq!(trace.iter().filter(|hit| hit.card == spell && matches!(
        hit.hook_kind, HookKind::SearchReveal { source } if source == card("Mother Nature")
    )).count(), 1);
    let view = sorcery_engine::ecs::observation::observe(&state, 0.try_into().unwrap(), &registry());
    assert_eq!(view.known_spellbook.and_then(|ends| ends.top), Some(spell));
    assert!(actions(&state, 0).contains(&Action::DrawChoice { deck: DeckChoice::Spellbook }));
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::ChooseEntity { .. })));
}

#[test]
fn rat_search_respects_the_opponents_search_window() {
    let mut state = realm();
    state.sites[19] = Some(Site::played(card("Haystack"), 1, 19));
    stack_top(&mut state, ["Foot Soldier", "Bosk Troll", "Foot Soldier", "Plague Rat", "Foot Soldier", "Foot Soldier"]);
    cast_minion(&mut state, "Rat King", 7);
    assert_eq!(actions(&state, 0), [
        Action::BottomRevealed { card: card("Foot Soldier") },
        Action::BottomRevealed { card: card("Bosk Troll") },
    ]);
    choose(&mut state, Action::BottomRevealed { card: card("Bosk Troll") });
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].spellbook.len(), 26);
    assert_eq!(state.players[0].spellbook.last(), Some(&card("Plague Rat")));
}

#[test]
fn a_replaced_ward_donor_cannot_fund_the_second_choice() {
    let mut state = realm();
    put(&mut state, "Seraphim", 0, 7, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    let donor = state.sites[8].as_mut().unwrap();
    donor.ward = true;
    donor.entered_at = 123;
    act(&mut state, 0, Action::EndTurn);
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Site(8)) });
    state.sites[8].as_mut().unwrap().entered_at = 124;
    choose(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Unit(target)) });
    assert!(state.sites[8].unwrap().ward);
    assert!(!unit(&state, target).ward);
}

#[test]
fn death_token_is_bound_to_the_collection_entrant_among_identical_minions() {
    let mut state = realm();
    state.players[0].collection = vec![card("Ghoul")];
    let other = put(&mut state, "Ghoul", 0, 7, Region::Surface);
    let source = put(&mut state, "Those Who Linger", 0, 7, Region::Surface);
    kill(&mut state, source);
    let host = state.units.iter().find(|u| u.card == card("Ghoul") && u.id != other).unwrap().id;
    kill(&mut state, other);
    assert!(!state.units.iter().any(|u| u.card == card("Skeleton")));
    kill(&mut state, host);
    assert_eq!(state.units.iter().filter(|u| u.card == card("Skeleton")).count(), 1);
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn tapped_return_does_not_change_an_existing_copy() {
    let mut state = zombies_realm();
    let other = put(&mut state, "Scourge Zombies", 0, 7, Region::Surface);
    unit_mut(&mut state, other).tapped = false;
    let mortal = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    kill(&mut state, mortal);
    choose(&mut state, yes(mortal));
    assert!(!unit(&state, other).tapped);
    let returned = state.units.iter().find(|u| u.card == card("Scourge Zombies") && u.id != other).unwrap();
    assert!(returned.tapped);
}

#[test]
fn a_pending_push_cannot_follow_a_unit_that_left_the_casters_location() {
    let mut state = realm();
    let caster = put(&mut state, "Wind Sylph", 0, 7, Region::Surface);
    let target = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 9, Region::Surface);
    air_bolt(&mut state, caster, 9).unwrap();
    let push = actions(&state, 0).into_iter().find(|action| matches!(
        action, Action::ChooseUnitStep { unit_id: id, dest: Loc { sq: 8, .. } } if *id == target
    )).unwrap();
    sorcery_engine::effects::move_unit_to(&mut state, target, 9, Region::Surface);
    act(&mut state, 0, push);
    assert_eq!(square(&state, target), 9);
    assert!(!state.has_pending_response());
}

#[test]
fn quest_follows_the_site_but_not_its_replacement() {
    let mut state = realm();
    state.sites[8].as_mut().unwrap().entered_at = 345;
    let id = cast_minion(&mut state, "Sir Perceval", 7);
    choose(&mut state, site_pick(8));
    unit_mut(&mut state, id).entered_turn = 1;
    let mut replaced = state.clone();
    replaced.sites[8].as_mut().unwrap().entered_at = 346;
    act(&mut replaced, 0, Action::MoveUnit { unit_id: id, dest: surface(8) });
    assert!(!replaced.has_pending_response());
    state.sites.swap(6,8);
    state.sites[6].as_mut().unwrap().sq=6;
    state.sites[8].as_mut().unwrap().sq=8;
    act(&mut state, 0, Action::MoveUnit { unit_id: id, dest: surface(6) });
    assert!(actions(&state,0).contains(&spellbook()));
}

#[test]
fn nested_voidwalk_resurrection_preserves_parent_and_consumes_each_card_once() {
    let mut state=horror_realm();
    state.players[0].cemetery=vec![card("Ultimate Horror"),card("Phantom Steed")].into();
    cast_minion(&mut state,"Ultimate Horror",7);
    choose(&mut state,site_pick_loc(8, Region::Surface));
    choose(&mut state,site_pick_loc(9, Region::Surface));
    choose(&mut state,site_pick_loc(7, Region::Surface));
    assert!(!state.has_pending_response());
    for name in ["Phantom Steed","Lucid Dreamers"] {
        assert_eq!(state.units.iter().filter(|u|u.card==card(name)).count(),1);
    }
    assert!(state.players.iter().all(|p|p.cemetery.is_empty()));
}

#[test]
fn recurring_minion_cast_follows_swapped_cemetery_and_keeps_ownership() {
    let mut s = realm();
    let specter = card("Recurring Specter");
    let other = card("Foot Soldier");
    s.players[0].cemetery.push(other);
    s.players[1].cemetery.push(specter);
    let action = Action::CastCemeteryMinion { cemetery_idx: 0, sq: 0, region: Region::Surface };
    assert!(!s.actions(Player::P0).contains(&action));
    s.sites[18] = Some(sorcery_engine::state::Site::played(card("Mismanaged Mortuary"), 1, 18));
    assert!(s.actions(Player::P0).contains(&action));
    assert_eq!(sorcery_engine::engine::offered_spell(&s, 0, action), Some(specter));
    s.apply(Player::P0, action).unwrap();
    let u = s.units.iter().find(|u| u.card == specter).unwrap();
    assert_eq!((u.owner, u.controller), (1, 0));
    assert!(s.players[1].cemetery.is_empty());
    assert_eq!(s.players[0].cemetery.as_slice(), [other]);
}

#[test]
fn lady_can_raise_a_mortal_or_an_artifact_from_a_swapped_cemetery() {
    for artifact in [true, false] {
        let mut s = realm();
        set_site(&mut s, 18, "Mismanaged Mortuary");
        set_site(&mut s, 7, "Stream");
        let chosen = card(if artifact { "Meat Hook" } else { "Foot Soldier" });
        s.players[1].cemetery.push(chosen);
        s.players[0].cemetery.push(card("Ten-tonne Slug"));
        let lady = cast_minion(&mut s, "The Lady of the Lake", 7);
        assert!(!actions(&s, 0).contains(&cemetery_choice(0, 0)));
        choose(&mut s, cemetery_choice(1, 0));
        assert!(s.unit_index(lady).is_none());
        assert!(s.players[0].spellbook.contains(&card("The Lady of the Lake")));
        assert!(s.players[1].cemetery.is_empty());
        assert_eq!(s.players[0].cemetery.as_slice(), [card("Ten-tonne Slug")]);
        if artifact {
            let a = s.artifacts.iter().find(|a| a.card == chosen).unwrap();
            assert_eq!((a.owner, a.controller, a.sq), (1, 0, 7));
        } else {
            let u = s.units.iter().find(|u| u.card == chosen).unwrap();
            assert_eq!((u.owner, u.controller, u.sq), (1, 0, 7));
        }
    }
}

#[test]
fn allied_death_checks_the_controlled_pile_and_leaves_the_mortal_with_its_owner() {
    let mut s = realm();
    set_site(&mut s, 18, "Mismanaged Mortuary");
    s.players[1].cemetery.push(card("Scourge Zombies"));
    let mortal = put(&mut s, "Field Laborers", 0, 7, Region::Surface);
    kill(&mut s, mortal);
    choose(&mut s, yes(mortal));
    let raised = s.units.iter().find(|u| u.card == card("Scourge Zombies")).unwrap();
    assert_eq!((raised.owner, raised.controller, raised.sq, raised.tapped), (1, 0, 7, true));
    assert!(s.players[1].cemetery.is_empty());
    assert_eq!(s.players[0].cemetery.as_slice(), [card("Field Laborers")]);
}

#[test]
fn the_chosen_companion_remains_adjacent_on_the_knights_square() {
    let (mut s, knight, beast, _) = yvain_realm();
    choose(&mut s, yes(beast));
    let power = s.unit_attack(&unit(&s, knight));
    let square = unit(&s, knight).sq;
    unit_mut(&mut s, beast).sq = square;
    assert_eq!(s.unit_attack(&unit(&s, knight)), power);
    unit_mut(&mut s, beast).sq = 13;
    assert_eq!(s.unit_attack(&unit(&s, knight)), power - 2);
}
