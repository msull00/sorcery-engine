use sorcery_engine::engine::Restraint;
use sorcery_engine::engine::CastDeclaration;
use sorcery_engine::engine::PreventionKind;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::Placement;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, DisplaceTarget, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

use sorcery_engine::grid::CardinalDirection;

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

fn damage(state: &GameState, id: u16) -> i16 {
    unit(state, id).damage
}

fn set_mana(state: &mut GameState, player: u8, amount: u16) {
    let current = state.available_mana(player);
    if current > amount {
        state.pay_mana(player, (current - amount) as u8);
    } else if amount > current {
        state.gain_mana(player, (amount - current) as u8);
    }
}

/// A 5x4 realm: columns repeat Valley, Spire, Arid Desert, Stream by square index, so water
/// sites are 3, 7, 11, 15 and 19. Player 0's Sorcerer stands at 0 and player 1's at 19.
fn realm() -> GameState {
    realm_as("Sorcerer")
}

fn realm_as(avatar: &str) -> GameState {
    let deck = || DeckSpec {
        avatar: card(avatar),
        atlas: vec![card("Valley"); 15],
        spellbook: vec![card("Foot Soldier"); 30],
        collection: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = ["Valley", "Spire", "Arid Desert", "Stream"][sq % 4];
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[19].as_mut().unwrap().controller = 1;
    let p0 = state.players[0].avatar_unit_id;
    let p1 = state.players[1].avatar_unit_id;
    unit_mut(&mut state, p0).sq = 0;
    unit_mut(&mut state, p1).sq = 19;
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

fn offered(state: &GameState, player: u8, action: Action) -> bool {
    actions(state, player).contains(&action)
}

/// A durable minion: 16 defence, so it survives every grid number and its damage can be read.
fn slug(state: &mut GameState, player: u8, sq: u8) -> u16 {
    put(state, "Great Old One", player, sq, Region::Surface)
}

/// A plain Ten-tonne Slug, with 7 defence.
fn plain_slug(state: &mut GameState, player: u8, sq: u8) -> u16 {
    put(state, "Ten-tonne Slug", player, sq, Region::Surface)
}

fn dealt(state: &GameState, id: u16) -> i16 {
    damage(state, id)
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn cast_minion(state: &mut GameState, name: &str, sq: u8) -> u16 {
    state.players[0].hand.push(card(name));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    act(state, 0, Action::CastMinion { hand_idx, sq, region: Region::Surface });
    state.units.iter().find(|u| u.card == card(name) && u.sq == sq).map(|u| u.id).unwrap()
}

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn in_cemetery(state: &GameState, player: u8, name: &str) -> bool {
    state.players[usize::from(player)].cemetery.contains(&card(name))
}

fn end_turn(state: &mut GameState, player: u8) {
    if state.phase == sorcery_engine::state::Phase::Start {
        act(state, player, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    }
    act(state, player, Action::EndTurn);
}

// ---------------------------------------------------------------------------
// King Krakalak
// ---------------------------------------------------------------------------

#[test]
fn king_krakalak_sacrifices_its_site_and_burns_the_grid_around_it() {
    let mut state = realm();
    // Krakalak is summoned where the avatar stands; the avatar moves to the middle of the realm.
    let p0 = avatar(&state, 0);
    unit_mut(&mut state, p0).sq = 12;
    let centre = slug(&mut state, 1, 12);
    let orthogonal = slug(&mut state, 1, 13);
    let diagonal = slug(&mut state, 1, 6);
    let ally = slug(&mut state, 0, 17);
    let outside = slug(&mut state, 1, 10);
    let beyond = slug(&mut state, 1, 2);
    let below = put(&mut state, "Cave Trolls", 1, 13, Region::Underground);
    let king = cast_minion(&mut state, "King Krakalak", 12);

    assert_eq!(dealt(&state, centre), 5, "5 at the sacrificed site");
    assert_eq!(dealt(&state, orthogonal), 3);
    assert_eq!(dealt(&state, diagonal), 3);
    assert_eq!(dealt(&state, ally), 3, "each other unit, allies included");
    assert_eq!(dealt(&state, outside), 0, "two squares away is outside the grid");
    assert_eq!(dealt(&state, beyond), 0);
    assert_eq!(damage(&state, below), 0, "the grid stays in the region of Krakalak");
    assert_eq!(damage(&state, king), 0, "each other unit");
    assert_eq!(state.avatar_of(0).unwrap().life, 15, "the avatar at the site takes the centre damage");
    assert!(state.sites[12].unwrap().is_rubble, "the site is sacrificed and leaves Rubble");
    assert!(in_cemetery(&state, 0, "Valley"), "the sacrificed site reaches the cemetery");
}

#[test]
fn king_krakalak_in_a_corner_drops_the_squares_outside_the_realm() {
    let mut state = realm();
    let near = slug(&mut state, 1, 1);
    let diagonal = slug(&mut state, 1, 6);
    let far = slug(&mut state, 1, 2);
    let _king = cast_minion(&mut state, "King Krakalak", 0);
    assert_eq!(dealt(&state, near), 3);
    assert_eq!(dealt(&state, diagonal), 3);
    assert_eq!(dealt(&state, far), 0);
    assert!(state.sites[0].unwrap().is_rubble);
}

// ---------------------------------------------------------------------------
// Hellstar
// ---------------------------------------------------------------------------

#[test]
fn hellstar_burns_each_other_unit_at_the_start_of_its_controllers_turn() {
    let mut state = realm();
    let star = put(&mut state, "Hellstar", 0, 12, Region::Surface);
    let same = slug(&mut state, 1, 12);
    let orthogonal = slug(&mut state, 1, 11);
    let ally = slug(&mut state, 0, 7);
    let diagonal = slug(&mut state, 1, 18);
    let outside = slug(&mut state, 1, 14);
    let below = put(&mut state, "Cave Trolls", 1, 12, Region::Underground);
    end_turn(&mut state, 0);
    assert_eq!(dealt(&state, same), 0, "it burns at the start of its controller's turn only");
    end_turn(&mut state, 1);
    assert_eq!(dealt(&state, same), 7);
    assert_eq!(dealt(&state, orthogonal), 5);
    assert_eq!(dealt(&state, ally), 5, "allies burn too");
    assert_eq!(dealt(&state, diagonal), 3);
    assert_eq!(dealt(&state, outside), 0);
    assert_eq!(damage(&state, below), 0, "only units in Hellstar's region");
    assert_eq!(damage(&state, star), 0, "each other unit");
}

#[test]
fn hellstar_cannot_attack_or_defend() {
    let mut state = realm();
    let star = put(&mut state, "Hellstar", 0, 12, Region::Surface);
    let victim = slug(&mut state, 1, 13);
    let acts = actions(&state, 0);
    assert!(
        !acts.iter().any(|action| match *action {
            Action::AttackUnit { attacker_id, .. }
            | Action::AttackUnitAt { attacker_id, .. }
            | Action::AttackSite { attacker_id, .. }
            | Action::MoveAndAttack { attacker_id, .. } => attacker_id == star,
            Action::MoveByPath { unit_id, attack: Some(_), .. } => unit_id == star,
            _ => false,
        }),
        "Hellstar offers no attack"
    );
    // It does not defend an ally the enemy attacks.
    let ally = slug(&mut state, 0, 13);
    end_turn(&mut state, 0);
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    let attack = Action::AttackUnit { attacker_id: victim, target_id: ally };
    assert!(offered(&state, 1, attack));
    act(&mut state, 1, attack);
    let defenders = actions(&state, 0);
    assert!(
        !defenders.contains(&Action::ChooseDefender { unit_id: star }),
        "Hellstar is not offered as a defender: {defenders:?}"
    );
}

#[test]
fn hellstar_is_airborne() {
    let mut state = realm();
    let star = put(&mut state, "Hellstar", 0, 12, Region::Surface);
    let keywords = state.unit_keywords(&unit(&state, star));
    assert!(keywords.has(Keywords::AIRBORNE));
    assert!(keywords.has(Keywords::CANNOT_DEFEND));
}

// ---------------------------------------------------------------------------
// Mester Stoor Worm
// ---------------------------------------------------------------------------

fn worm_action(id: u16, direction: CardinalDirection) -> Action {
    Action::ActivateAbility { source_id: id, ability: Activation::Aim(direction) }
}

#[test]
fn mester_stoor_worm_deals_lethal_damage_ahead_of_it_in_the_chosen_direction() {
    let mut state = realm();
    let worm = put(&mut state, "Mester Stoor Worm", 0, 7, Region::Surface);
    let front = plain_slug(&mut state, 1, 12);
    let ahead = plain_slug(&mut state, 1, 17);
    let left = plain_slug(&mut state, 1, 11);
    let right = plain_slug(&mut state, 1, 13);
    let beside = plain_slug(&mut state, 1, 6);
    let behind = plain_slug(&mut state, 1, 2);
    let same = plain_slug(&mut state, 1, 7);
    let enemy_avatar = avatar(&state, 1);
    unit_mut(&mut state, enemy_avatar).sq = 13;
    let below = put(&mut state, "Cave Trolls", 1, 12, Region::Underground);
    assert!(offered(&state, 0, worm_action(worm, CardinalDirection::North)));
    act(&mut state, 0, worm_action(worm, CardinalDirection::North));
    for id in [front, ahead, left, right] {
        assert!(!alive(&state, id), "Lethal damage kills a minion that takes any damage");
    }
    for id in [beside, behind, same, below] {
        assert!(alive(&state, id) && damage(&state, id) == 0, "outside the area of effect");
    }
    assert_eq!(state.avatar_of(1).unwrap().life, 19, "an Avatar takes the 1 damage; Lethal only kills minions");
    assert!(unit(&state, worm).tapped, "the ability taps the worm");
    assert!(!offered(&state, 0, worm_action(worm, CardinalDirection::North)), "a tapped worm cannot use it again");
}

#[test]
fn mester_stoor_worm_can_face_any_direction_and_drops_squares_outside_the_realm() {
    let mut state = realm();
    let worm = put(&mut state, "Mester Stoor Worm", 0, 7, Region::Surface);
    let ahead = plain_slug(&mut state, 1, 9);
    let left = plain_slug(&mut state, 1, 13);
    let right = plain_slug(&mut state, 1, 3);
    let off_side = plain_slug(&mut state, 1, 12);
    let behind = plain_slug(&mut state, 1, 6);
    for direction in CardinalDirection::ALL {
        assert!(offered(&state, 0, worm_action(worm, direction)), "direction {direction:?}");
    }
    act(&mut state, 0, worm_action(worm, CardinalDirection::East));
    assert!(!alive(&state, ahead), "two squares east");
    assert!(!alive(&state, left) && !alive(&state, right), "the squares ahead and to either side");
    assert!(alive(&state, off_side) && alive(&state, behind));
}

#[test]
fn a_submerged_worm_reaches_only_units_underwater() {
    let mut state = realm();
    let worm = put(&mut state, "Mester Stoor Worm", 0, 3, Region::Underwater);
    let swimmer = put(&mut state, "Mester Stoor Worm", 1, 7, Region::Underwater);
    let surface = plain_slug(&mut state, 1, 8);
    let top = plain_slug(&mut state, 1, 13);
    // Facing north puts 8 straight ahead, with 7 and 9 on either side and 13 beyond it.
    act(&mut state, 0, worm_action(worm, CardinalDirection::North));
    assert!(!alive(&state, swimmer), "the unit underwater in the area dies");
    assert!(alive(&state, surface) && alive(&state, top), "units on the surface are in another region");
}

#[test]
fn mester_stoor_worm_is_waterbound_and_disabled_on_land() {
    let mut state = realm();
    let worm = put(&mut state, "Mester Stoor Worm", 0, 6, Region::Surface);
    assert!(unit(&state, worm).is_disabled(), "Waterbound off water disables the worm");
    let afloat = put(&mut state, "Mester Stoor Worm", 0, 7, Region::Surface);
    assert!(!unit(&state, afloat).is_disabled());
    assert!(state.unit_keywords(&unit(&state, afloat)).has(Keywords::WATERBOUND));
    assert!(!offered(&state, 0, worm_action(worm, CardinalDirection::North)), "a disabled worm cannot use its ability");
}

#[test]
fn only_the_controller_of_an_untapped_mester_stoor_worm_may_use_its_ability() {
    let mut state = realm();
    let worm = put(&mut state, "Mester Stoor Worm", 1, 7, Region::Surface);
    assert!(!offered(&state, 0, worm_action(worm, CardinalDirection::North)));
    assert!(apply(&mut state, 0, worm_action(worm, CardinalDirection::North)).is_err());
    let fresh = put(&mut state, "Mester Stoor Worm", 0, 3, Region::Surface);
    unit_mut(&mut state, fresh).entered_turn = state.turn;
    assert!(!offered(&state, 0, worm_action(fresh, CardinalDirection::North)), "a worm that arrived this turn is still summoning-sick");
}

// ---------------------------------------------------------------------------
// Craterize
// ---------------------------------------------------------------------------

fn crater(state: &mut GameState, target: u8) -> Action {
    state.players[0].hand.push(card("Craterize"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    Action::CastMagic { hand_idx, caster_id: avatar(state, 0), target_sq: Some(target), target_unit: None }
}

#[test]
fn craterize_discards_a_site_destroys_the_target_and_damages_above_and_below() {
    let mut state = realm();
    state.players[0].hand.push(card("Valley"));
    let cast = crater(&mut state, 12);
    let surface = put(&mut state, "Brown Bears", 1, 12, Region::Surface);
    let deep = put(&mut state, "Cave Trolls", 1, 12, Region::Underground);
    let near = slug(&mut state, 1, 13);
    let diagonal = slug(&mut state, 1, 18);
    let edge = slug(&mut state, 1, 14);
    let before = state.available_mana(0);
    assert!(offered(&state, 0, cast));
    act(&mut state, 0, cast);
    assert_eq!(state.available_mana(0), before - 8 - 1, "8 mana, and the destroyed site gives none");
    assert!(state.sites[12].unwrap().is_rubble, "the target site is destroyed");
    assert!(in_cemetery(&state, 0, "Craterize"));
    assert!(in_cemetery(&state, 0, "Valley"), "the discarded site goes to the cemetery");
    assert!(state.players[0].hand.is_empty());
    assert!(!alive(&state, surface), "10 at the centre kills 4 defence");
    assert!(!alive(&state, deep), "below the site takes the damage too");
    assert_eq!(dealt(&state, near), 7);
    assert_eq!(dealt(&state, diagonal), 4);
    assert_eq!(dealt(&state, edge), 4, "two squares east of the centre");
}

// Orb of Ba'al Berith FAQ bf741c7b-2fc9-4d6a-8419-69e2c7aa8c19: the site a Craterize destroys is no longer there
// for the next one, which fails and deals no damage. Roots of Yggdrasil FAQ FWsVZ4rxgHCtjTP73mVFhY: Rubble
// that is destroyed doesn't change.
#[test]
fn the_rubble_of_a_targeted_site_is_not_the_target_of_the_next_craterize() {
    for (orbs, rubble, blasts) in [(0, false, 1), (1, false, 1), (2, false, 1), (1, true, 2)] {
        let mut state = realm();
        if rubble {
            state.sites[12] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), 0, 12) });
        }
        for sq in 0..orbs {
            sorcery_engine::effects::conjure_artifact_for(&mut state, "Orb of Ba'al Berith", 0, sq, Region::Surface, None);
        }
        let edge = slug(&mut state, 1, 14);
        state.players[0].hand = vec![card("Craterize"), card("Valley")];
        let caster_id = state.players[0].avatar_unit_id;
        act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(12), target_unit: None });
        while state.has_pending_response() {
            let keep = Action::ChooseCast { declaration: CastDeclaration::KeepTargets };
            let actions = expand_actions_with(&state, 0, &registry());
            act(&mut state, 0, if actions.contains(&keep) { keep } else { actions[0] });
        }
        assert!(state.sites[12].unwrap().is_rubble);
        assert_eq!(dealt(&state, edge), 4 * blasts, "{orbs} copies, Rubble first: {rubble}");
    }
}

#[test]
fn craterize_prints_a_five_by_five_grid_that_falls_off_from_ten_at_the_centre() {
    let mut state = realm();
    state.players[0].hand.push(card("Valley"));
    let cast = crater(&mut state, 12);
    let mut grid = Vec::new();
    for sq in (0..20u8).filter(|&sq| sq != 12 && sq != 0 && sq != 19) {
        grid.push((sq, slug(&mut state, 1, sq)));
    }
    let centre = slug(&mut state, 1, 12);
    act(&mut state, 0, cast);
    // Rows from the top of the printed grid; the realm has no row above y = 3.
    let printed = [[2, 4, 7, 4, 2], [4, 7, 10, 7, 4], [2, 4, 7, 4, 2], [1, 2, 4, 2, 1]];
    for (sq, id) in grid {
        let (x, y) = (usize::from(sq % 5), usize::from(sq / 5));
        assert_eq!(dealt(&state, id), printed[3 - y][x], "square {sq}");
    }
    assert_eq!(dealt(&state, centre), 10);
}

#[test]
fn craterize_is_offered_only_with_a_site_in_hand_and_lets_the_caster_pick_which() {
    let mut state = realm();
    let cast = crater(&mut state, 12);
    assert!(!offered(&state, 0, cast), "no site to discard");
    state.players[0].hand.extend([card("Valley"), card("Stream")]);
    assert!(offered(&state, 0, cast));
    act(&mut state, 0, cast);
    use sorcery_engine::engine::CostChoice;
    let pay = |hand_idx| Action::ChooseCost { choice: CostChoice::OfferHand { hand_idx } };
    let valley = pay(1);
    let stream = pay(2);
    assert!(!offered(&state, 0, Action::discard(2)));
    assert!(offered(&state, 0, valley) && offered(&state, 0, stream), "each distinct site is a choice");
    act(&mut state, 0, stream);
    assert!(in_cemetery(&state, 0, "Stream"));
    assert_eq!(state.players[0].hand, vec![card("Valley")]);
    assert!(state.sites[12].unwrap().is_rubble);
}

#[test]
fn a_spell_in_hand_is_not_a_site_to_discard() {
    let mut state = realm();
    state.players[0].hand.push(card("Foot Soldier"));
    let cast = crater(&mut state, 12);
    assert!(!offered(&state, 0, cast));
}

#[test]
fn a_warded_site_protects_itself_and_craterize_deals_no_damage() {
    let mut state = realm();
    state.players[0].hand.push(card("Valley"));
    state.sites[12].as_mut().unwrap().controller = 1;
    state.sites[12].as_mut().unwrap().ward = true;
    let cast = crater(&mut state, 12);
    let victim = slug(&mut state, 1, 12);
    act(&mut state, 0, cast);
    let site = state.sites[12].unwrap();
    assert!(!site.is_rubble && !site.ward, "the Ward breaks and the site stands");
    assert_eq!(dealt(&state, victim), 0, "nothing that relies on the protected target resolves");
    assert!(in_cemetery(&state, 0, "Valley"), "the additional cost was still paid");
}

#[test]
fn craterize_aimed_at_the_edge_loses_the_squares_off_the_realm() {
    let mut state = realm();
    state.players[0].hand.push(card("Valley"));
    let cast = crater(&mut state, 4);
    let centre = slug(&mut state, 1, 4);
    let side = slug(&mut state, 1, 3);
    let two = slug(&mut state, 1, 2);
    let up = slug(&mut state, 1, 9);
    act(&mut state, 0, cast);
    assert_eq!(dealt(&state, centre), 10);
    assert_eq!(dealt(&state, side), 7);
    assert_eq!(dealt(&state, two), 4);
    assert_eq!(dealt(&state, up), 7);
}

// ---------------------------------------------------------------------------
// Meteor Shower
// ---------------------------------------------------------------------------

fn shower(state: &mut GameState) -> Action {
    state.players[0].hand.push(card("Meteor Shower"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    Action::CastMagic { hand_idx, caster_id: avatar(state, 0), target_sq: None, target_unit: None }
}

fn pick(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

#[test]
fn meteor_shower_targets_three_sites_that_share_no_borders_and_burns_each_area() {
    let mut state = realm();
    set_mana(&mut state, 0, 20);
    let cast = shower(&mut state);
    let big = slug(&mut state, 1, 12);
    let big_side = slug(&mut state, 1, 13);
    let big_corner = slug(&mut state, 1, 6);
    let plus = slug(&mut state, 1, 4);
    let plus_side = slug(&mut state, 1, 9);
    let lone = slug(&mut state, 1, 15);
    let untouched = slug(&mut state, 1, 14);
    let below = put(&mut state, "Cave Trolls", 1, 12, Region::Underground);
    assert!(offered(&state, 0, cast));
    act(&mut state, 0, cast);
    let legal = actions(&state, 0);
    assert!(legal.contains(&pick(12)));
    let mana = state.available_mana(0);
    assert!(apply(&mut state, 0, Action::ChooseUnit { unit_id: 12 }).is_err());
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(actions(&state, 0), legal);
    act(&mut state, 0, pick(12));
    for sq in [11, 13, 7, 17, 12] {
        assert!(!offered(&state, 0, pick(sq)), "{sq} shares a border with or is a chosen site");
    }
    assert!(offered(&state, 0, pick(6)), "a corner touch is allowed");
    act(&mut state, 0, pick(4));
    let mut guarded = state.clone();
    let turtles = put(&mut guarded, "Tufted Turtles", 1, 12, Region::Surface);
    unit_mut(&mut guarded, turtles).ward = true;
    act(&mut guarded, 0, pick(15));
    let choices = [sorcery_engine::engine::DamagePrevention::Spend(PreventionKind::Printed),
        sorcery_engine::engine::DamagePrevention::Ward]
        .map(|effect| Action::ChooseDamagePrevention { unit_id: turtles, effect });
    assert_eq!(actions(&guarded, 1), choices);
    assert!(!in_cemetery(&guarded, 0, "Meteor Shower"));
    assert_eq!(dealt(&guarded, big), 0);
    act(&mut guarded, 1, choices[1]);
    assert_eq!(dealt(&guarded, big), 7);
    assert!(in_cemetery(&guarded, 0, "Meteor Shower"));

    act(&mut state, 0, pick(15));
    assert_eq!(dealt(&state, big), 7, "the first area is the 3x3 with 7 at its centre");
    assert_eq!(dealt(&state, big_side), 5);
    assert_eq!(dealt(&state, big_corner), 3);
    assert_eq!(dealt(&state, plus), 4, "the second area is the plus with 4 at its centre");
    assert_eq!(dealt(&state, plus_side), 2);
    assert_eq!(dealt(&state, lone), 3, "the third area is the single square for 3");
    assert_eq!(dealt(&state, untouched), 0);
    assert_eq!(damage(&state, below), 0, "only units atop sites");
    assert!(in_cemetery(&state, 0, "Meteor Shower"));
    assert!(state.sites.iter().flatten().all(|site| !site.is_rubble), "sites are not destroyed");
}

#[test]
fn overlapping_areas_each_deal_their_damage() {
    let mut state = realm();
    let cast = shower(&mut state);
    let between = slug(&mut state, 1, 7);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(6));
    act(&mut state, 0, pick(12));
    act(&mut state, 0, pick(19));
    // 7 is beside 6 (5 from the 3x3) and beside 12 (2 from the plus).
    assert_eq!(dealt(&state, between), 7);
}

#[test]
fn meteor_shower_is_not_offered_without_three_unbordered_sites() {
    let mut state = realm();
    for (sq, site) in state.sites.iter_mut().enumerate() {
        if ![0usize, 1, 5].contains(&sq) {
            *site = None;
        }
    }
    let cast = shower(&mut state);
    assert!(!offered(&state, 0, cast), "0, 1 and 5 all touch each other");
}

#[test]
fn a_warded_target_site_breaks_its_ward_and_its_area_does_not_resolve() {
    let mut state = realm();
    state.sites[12].as_mut().unwrap().controller = 1;
    state.sites[12].as_mut().unwrap().ward = true;
    let cast = shower(&mut state);
    let protected = slug(&mut state, 1, 12);
    let other = slug(&mut state, 1, 4);
    act(&mut state, 0, cast);
    act(&mut state, 0, pick(12));
    act(&mut state, 0, pick(4));
    act(&mut state, 0, pick(15));
    assert!(!state.sites[12].unwrap().ward);
    assert_eq!(dealt(&state, protected), 0);
    assert_eq!(dealt(&state, other), 4);
}

// ---------------------------------------------------------------------------
// Haystack
// ---------------------------------------------------------------------------

fn haystack(state: &mut GameState, controller: u8) {
    state.sites[19] = Some(Site::played(card("Haystack"), controller, 19));
}

fn set_spellbook(state: &mut GameState, player: u8, names_bottom_to_top: &[&str]) {
    let book = &mut state.players[usize::from(player)].spellbook;
    book.clear();
    book.extend(names_bottom_to_top.iter().map(|name| card(name)));
}

fn cast_from_hand(state: &mut GameState, name: &str, target_unit: Option<u16>) {
    state.players[0].hand.push(card(name));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    let caster_id = avatar(state, 0);
    act(state, 0, Action::CastMagic { hand_idx, caster_id, target_sq: None, target_unit });
}

fn pick_card(name: &str) -> Action {
    Action::ChooseCard { card: Some(card(name)) }
}

fn search_offers(state: &GameState) -> Vec<Action> {
    actions(state, 0).into_iter().filter(|a| matches!(a, Action::ChooseCard { .. })).collect()
}

#[test]
fn haystack_limits_black_mass_to_the_top_three_cards() {
    let book = ["Zap!", "Zap!", "Zap!", "Zap!", "Bone Rabble", "Barrow Wight", "Zap!", "Zap!", "Ghoul"];
    let mut state = realm();
    set_spellbook(&mut state, 0, &book);
    cast_from_hand(&mut state, "Black Mass", None);
    let free = search_offers(&state);
    assert!(free.contains(&pick_card("Barrow Wight")) && free.contains(&pick_card("Bone Rabble")));

    let mut state = realm();
    haystack(&mut state, 1);
    set_spellbook(&mut state, 0, &book);
    cast_from_hand(&mut state, "Black Mass", None);
    assert_eq!(search_offers(&state), [pick_card("Ghoul"), Action::ChooseCard { card: None }]);
    act(&mut state, 0, pick_card("Ghoul"));
    assert_eq!(state.players[0].hand, vec![card("Ghoul")]);
    assert_eq!(state.players[0].spellbook.len(), 8);
}

#[test]
fn haystack_limits_feast_for_crows_to_the_top_three_of_the_opponents_spellbook() {
    let book = ["Zap!", "Blink", "Arc Lightning", "Zap!", "Rescue"];
    for (haystack_controller, banished) in [(1, 1), (0, 2)] {
        let mut state = realm();
        haystack(&mut state, haystack_controller);
        set_spellbook(&mut state, 1, &book);
        cast_from_hand(&mut state, "Feast for Crows", None);
        act(&mut state, 0, pick_card("Zap!"));
        let copies = |cards: &[CardId]| cards.iter().filter(|c| **c == card("Zap!")).count();
        assert_eq!(copies(&state.players[1].banished), banished, "Haystack of player {haystack_controller}");
        assert_eq!(copies(&state.players[1].spellbook), 2 - banished);
    }
}

#[test]
fn haystack_limits_kingswood_poachers_to_the_top_three_of_either_spellbook() {
    let book = ["Sand Worm", "Namira Cheetah", "Ominous Owl", "Foot Soldier", "Raal Dromedary"];
    for owner in [0u8, 1] {
        let mut state = realm();
        haystack(&mut state, 1);
        set_spellbook(&mut state, owner, &book);
        let unit_id = cast_minion(&mut state, "Kingswood Poachers", 6);
        act(&mut state, 0, Action::OrderEntryKeyword { unit_id });
        let choose_owner = Action::ChoosePlayer { player: owner };
        act(&mut state, 0, choose_owner);
        let beast = |name| Action::ChooseFoundCard {
            card: Some(sorcery_engine::engine::SearchPick::Spellbook(card(name))),
        };
        let stop = Action::ChooseFoundCard { card: None };
        let offered = actions(&state, 0);
        assert_eq!(offered.len(), 3);
        for action in [beast("Ominous Owl"), beast("Raal Dromedary"), stop] {
            assert!(offered.contains(&action));
        }
        act(&mut state, 0, beast("Raal Dromedary"));
        assert_eq!(actions(&state, 0), [beast("Ominous Owl"), stop], "the window cannot slide after a pick");
        act(&mut state, 0, beast("Ominous Owl"));
        assert!(!state.has_pending_response());
        assert_eq!(state.players[usize::from(owner)].banished, [card("Raal Dromedary"), card("Ominous Owl")]);
    }
}

#[test]
fn haystack_limits_forgotten_tomb_to_the_top_three_cards() {
    let book = ["Zap!", "Pudge Butcher", "Zap!", "Zap!", "Zap!", "Zap!"];
    let play = |state: &mut GameState| {
        state.sites[1] = None;
        state.players[0].hand.push(card("Forgotten Tomb"));
        let hand_idx = state.players[0].hand.len() - 1;
        act(state, 0, Action::AvatarPlaySite { hand_idx, sq: 1 });
    };
    let none = Action::ChooseFoundCard { card: None };
    let minion = Action::ChooseFoundCard {
        card: Some(sorcery_engine::engine::SearchPick::SpellbookOccurrence {
            card: card("Pudge Butcher"), occurrence: 0,
        }),
    };
    let mut state = realm();
    set_spellbook(&mut state, 0, &book);
    play(&mut state);
    assert_eq!(actions(&state, 0), [minion, none], "the top five hold one minion");

    let mut state = realm();
    haystack(&mut state, 1);
    set_spellbook(&mut state, 0, &book);
    play(&mut state);
    assert_eq!(actions(&state, 0), [none], "the top three hold none");
}

#[test]
fn haystack_leaves_a_look_at_the_top_cards_alone() {
    let mut state = realm();
    haystack(&mut state, 1);
    set_spellbook(&mut state, 0, &["Zap!", "Zap!", "Zap!", "Zap!", "Rescue", "Blink", "Arc Lightning"]);
    cast_from_hand(&mut state, "Browse", None);
    let slots = actions(&state, 0)
        .into_iter()
        .filter(|a| matches!(a, Action::ChooseLookedDeckCard { .. }))
        .count();
    assert_eq!(slots, 4, "Browse looks at seven cards and does not search");
}

#[test]
fn haystack_limits_dream_quests_spellbook_search_to_the_top_three_cards() {
    let mut state = realm();
    haystack(&mut state, 1);
    let wizard = put(&mut state, "Apprentice Wizard", 0, 1, Region::Surface);
    set_spellbook(&mut state, 0, &["Firebolts", "Blink", "Zap!", "Browse", "Rescue"]);
    cast_from_hand(&mut state, "Dream-Quest", None);
    act(&mut state, 0, Action::ChooseGenesisTarget { id: Some(wizard), at: None });
    end_turn(&mut state, 0);
    end_turn(&mut state, 1);
    act(&mut state, 0, Action::ChooseWake { unit_id: wizard, wake: true });
    let offers = search_offers(&state);
    for name in ["Zap!", "Browse", "Rescue"] {
        assert!(offers.contains(&pick_card(name)), "{name}");
    }
    assert!(!offers.contains(&pick_card("Firebolts")) && !offers.contains(&pick_card("Blink")));
}

// ---------------------------------------------------------------------------
// Permafrost
// ---------------------------------------------------------------------------

fn permafrost(state: &mut GameState, sq: u8) {
    state.sites[usize::from(sq)] = Some(Site::played(card("Permafrost"), 0, sq));
}

fn zap(state: &mut GameState, target: u16, amount: i16) {
    let ctx = sorcery_engine::effects::EffectCtx {
        source_card: card("Firebolts"),
        source_unit: None,
        controller: 1,
        sq: unit(state, target).sq,
        region: Region::Surface,
        target_unit: Some(target),
        target_sq: None,
    };
    sorcery_engine::effects::deal_damage_from_effect(state, &ctx, [(target, amount)]);
}

fn turns(state: &mut GameState) {
    end_turn(state, 0);
    act(state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    end_turn(state, 1);
    act(state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
}

// Codex, Disabled: a disabled minion loses Stealth marks.
#[test]
fn slumbering_giantess_keeps_no_stealth_from_dark_alley() {
    for (name, stealth) in [("Slumbering Giantess", false), ("Bosk Troll", true)] {
        let mut state = realm();
        let p0 = avatar(&state, 0);
        unit_mut(&mut state, p0).sq = 12;
        state.sites[12] = Some(Site::played(card("Dark Alley"), 0, 12));
        let minion = cast_minion(&mut state, name, 12);
        assert_eq!(unit(&state, minion).stealth, stealth, "{name}");
    }
}

#[test]
fn permafrost_holds_a_sleeper_through_damage_until_it_leaves() {
    let mut state = realm();
    permafrost(&mut state, 12);
    let p0 = avatar(&state, 0);
    unit_mut(&mut state, p0).sq = 12;
    let giant = cast_minion(&mut state, "Slumbering Giantess", 12);
    assert!(unit(&state, giant).is_disabled());
    zap(&mut state, giant, 1);
    assert!(unit(&state, giant).is_asleep() && unit(&state, giant).is_disabled(), "damage does not wake her here");
    state.players[0].hand.push(card("Slide"));
    let caster_id = avatar(&state, 0);
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(giant) });
    act(&mut state, 0, Action::ChooseDirection { direction: sorcery_engine::grid::CardinalDirection::East });
    assert_eq!(unit(&state, giant).sq, 14);
    assert!(!unit(&state, giant).is_asleep() && !unit(&state, giant).is_disabled(), "awake once she leaves");
}

#[test]
fn a_sleeper_off_permafrost_still_wakes_when_hurt() {
    let mut state = realm();
    let p0 = avatar(&state, 0);
    unit_mut(&mut state, p0).sq = 12;
    let giant = cast_minion(&mut state, "Slumbering Giantess", 12);
    assert!(unit(&state, giant).is_disabled());
    zap(&mut state, giant, 1);
    assert!(!unit(&state, giant).is_asleep());
}

#[test]
fn permafrost_keeps_a_timed_disable_past_its_usual_end_and_ends_it_on_leaving() {
    let mut state = realm_as("Frost Mage");
    state.sites[2] = Some(Site::played(card("Windmill"), 0, 2));
    state.sites[3] = Some(Site::played(card("Windmill"), 0, 3));
    state.sites[4] = Some(Site::played(card("Stream"), 0, 4));
    state.sites[8] = Some(Site::played(card("Stream"), 0, 8));
    permafrost(&mut state, 5);
    let bound = put(&mut state, "Foot Soldier", 1, 5, Region::Surface);
    let free = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let p0 = avatar(&state, 0);
    for target in [bound, free] {
        unit_mut(&mut state, p0).tapped = false;
        act(&mut state, 0, Action::ActivateAbility {
            source_id: p0,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target) },
        });
        assert!(unit(&state, target).is_disabled());
        zap(&mut state, target, 3);
        assert_eq!(damage(&state, target), 0, "encased minions take no damage");
        turns(&mut state);
    }
    assert!(unit(&state, bound).is_disabled(), "the encasing would have ended at the start of this turn");
    assert!(!unit(&state, free).is_disabled());
    state.players[0].hand.push(card("Slide"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    act(&mut state, 0, Action::CastMagic { hand_idx, caster_id: p0, target_sq: None, target_unit: Some(bound) });
    act(&mut state, 0, Action::ChooseDirection { direction: sorcery_engine::grid::CardinalDirection::East });
    assert_eq!(unit(&state, bound).sq, 9);
    assert!(!unit(&state, bound).is_disabled(), "it is released when it leaves");
}

#[test]
fn permafrost_keeps_a_bound_minion_disabled_when_a_spellcaster_taps_to_release_it() {
    let mut state = realm();
    permafrost(&mut state, 6);
    let imp = put(&mut state, "Vile Imp", 1, 6, Region::Surface);
    let wizard = put(&mut state, "Apprentice Wizard", 0, 5, Region::Surface);
    cast_from_hand(&mut state, "Bind Evil", Some(imp));
    assert!(unit(&state, imp).is_disabled());
    let release = Action::ActivateAbility {
        source_id: wizard,
        ability: Activation::FreeCaptive { unit_id: imp, restraint: Restraint::Binding },
    };
    act(&mut state, 0, release);
    assert!(unit(&state, wizard).tapped);
    assert!(unit(&state, imp).is_disabled(), "the release does not end a disable held by Permafrost");
}

#[test]
fn permafrost_keeps_a_hollow_one_disabled_when_a_mortal_dies_nearby() {
    let mut state = realm();
    permafrost(&mut state, 6);
    let hollow = put(&mut state, "Hollow One", 0, 6, Region::Surface);
    let free = put(&mut state, "Hollow One", 0, 8, Region::Surface);
    assert!(unit(&state, hollow).is_disabled() && unit(&state, free).is_disabled());
    let soldier = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    unit_mut(&mut state, soldier).damage = 5;
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(unit(&state, hollow).is_disabled(), "Permafrost makes its disable permanent");
    assert!(!unit(&state, free).is_disabled(), "a Hollow One off Permafrost is enabled as usual");
}

#[test]
fn permafrost_keeps_a_frozen_minion_disabled_after_the_legion_leaves() {
    let mut state = realm();
    permafrost(&mut state, 7);
    let legion = put(&mut state, "Hibernal Legion", 0, 8, Region::Surface);
    let held = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let loose = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    end_turn(&mut state, 0);
    assert!(unit(&state, held).is_disabled() && unit(&state, loose).is_disabled());
    unit_mut(&mut state, held).sq = 7;
    sorcery_engine::effects::kill_unit_id(&mut state, legion);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
    assert!(!alive(&state, legion));
    assert!(unit(&state, held).is_disabled(), "frozen on Permafrost until it leaves");
    assert!(!unit(&state, loose).is_disabled(), "thawed with the Legion");
}

/// Player 0 plays Babbling Brook next to square 6: "Until your next turn, minions are disabled while atop nearby sites."
fn play_brook(state: &mut GameState) {
    state.sites[5] = None;
    state.players[0].hand.push(card("Babbling Brook"));
    let hand_idx = state.players[0].hand.len() - 1;
    let me = avatar(state, 0);
    unit_mut(state, me).tapped = false;
    act(state, 0, Action::AvatarPlaySite { hand_idx, sq: 5 });
}

fn relocate(state: &mut GameState, id: u16, sq: u8) {
    sorcery_engine::effects::move_unit_to(state, id, sq, Region::Surface);
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
}

/// FAQ 96ed6992-6fa8-4899-8178-ce2ed4fdaab8: Permafrost "replaces the normal end condition for disable effects".
/// A disable that comes from an area or from another card that is still there is held like any other.
#[test]
fn permafrost_keeps_a_disable_that_comes_from_an_area() {
    for cause in ["Babbling Brook", "Man-made Ice Age"] {
        let mut state = realm();
        permafrost(&mut state, 6);
        let held = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
        let loose = put(&mut state, "Bosk Troll", 1, 1, Region::Surface);
        if cause == "Babbling Brook" {
            play_brook(&mut state);
        } else {
            // It covers 1, 2, 6 and 7.
            state.players[0].hand = vec![card(cause)];
            act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 1 });
        }
        assert!(unit(&state, held).is_disabled() && unit(&state, loose).is_disabled(), "{cause}");
        turns(&mut state);
        if cause != "Babbling Brook" {
            state.auras.clear();
            sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
        }
        assert!(unit(&state, held).is_disabled(), "{cause}: held until it leaves");
        assert!(!unit(&state, loose).is_disabled(), "{cause}: over anywhere else");
        let late = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
        sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &registry(), &mut Vec::new());
        assert!(!unit(&state, late).is_disabled(), "{cause}: nothing disabled this one");
        relocate(&mut state, held, 7);
        assert!(!unit(&state, held).is_disabled(), "{cause}: removed as it leaves");
        relocate(&mut state, held, 6);
        assert!(!unit(&state, held).is_disabled(), "{cause}: gone for good");
    }
}

/// Every disable on a minion here "is permanent" and "removed if they leave", whichever effect it came from.
#[test]
fn permafrost_outlasts_every_usual_end_and_leaving_ends_them_all() {
    // A Legion that is still there, and a Hollow One before any death, would otherwise keep their hold.
    for cause in ["Hibernal Legion", "Hollow One", "Thing in the Ice"] {
        for waits in [false, true] {
            let mut state = realm();
            permafrost(&mut state, 6);
            let held = match cause {
                // "Disabled for three of your turns."
                "Thing in the Ice" => cast_minion(&mut state, cause, 6),
                "Hollow One" => put(&mut state, cause, 1, 6, Region::Surface),
                // It freezes its own site too, so it does this elsewhere.
                _ => {
                    put(&mut state, cause, 0, 8, Region::Surface);
                    put(&mut state, "Foot Soldier", 1, 8, Region::Surface)
                }
            };
            turns(&mut state);
            if cause == "Hibernal Legion" { relocate(&mut state, held, 6); }
            assert!(unit(&state, held).is_disabled(), "{cause}");
            if waits {
                for _ in 0..4 { turns(&mut state); }
                assert!(unit(&state, held).is_disabled(), "{cause}: still held");
            }
            relocate(&mut state, held, 13);
            assert!(!unit(&state, held).is_disabled(), "{cause}: removed as it leaves");
        }
    }
}

/// Onslaught: "allies [...] can't be [...] disabled". That includes one you control only for now, so it keeps its marks.
#[test]
fn an_ally_that_cannot_be_disabled_keeps_its_marks_whoever_owns_it() {
    for taken in [false, true] {
        let mut state = realm();
        let troll = put(&mut state, "Bosk Troll", u8::from(taken), 1, Region::Surface);
        if taken { cast_from_hand(&mut state, "Mesmerism", Some(troll)); }
        assert_eq!(unit(&state, troll).controller, 0);
        cast_from_hand(&mut state, "Onslaught", None);
        unit_mut(&mut state, troll).stealth = true;
        unit_mut(&mut state, troll).ward = true;
        play_brook(&mut state);
        let troll = unit(&state, troll);
        assert!(!troll.is_disabled(), "taken: {taken}");
        assert_eq!((troll.stealth, troll.ward), (true, true), "taken: {taken}");
    }
}

/// A silenced Permafrost holds nothing new. What it held earlier is already permanent, and still ends on leaving.
#[test]
fn a_silenced_permafrost_keeps_only_what_it_already_held() {
    for silenced_first in [true, false] {
        let mut state = realm();
        permafrost(&mut state, 6);
        let troll = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
        let silence = |state: &mut GameState| {
            state.sites[6].as_mut().unwrap().silenced = true;
            sorcery_engine::engine::check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
        };
        if silenced_first { silence(&mut state); }
        play_brook(&mut state);
        assert!(unit(&state, troll).is_disabled());
        if !silenced_first { silence(&mut state); }
        turns(&mut state);
        assert_eq!(unit(&state, troll).is_disabled(), !silenced_first);
        relocate(&mut state, troll, 7);
        assert!(!unit(&state, troll).is_disabled());
    }
}

// ---------------------------------------------------------------------------
// Flame of the First Ones
// ---------------------------------------------------------------------------

fn conjure(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    id
}

fn life(state: &GameState, player: u8) -> i16 {
    state.avatar_of(player).unwrap().life
}

fn displace(state: &mut GameState, id: u16, sq: u8) {
    state.players[0].hand.push(card("Displace"));
    let hand_idx = state.players[0].hand.len() - 1;
    let caster_id = avatar(state, 0);
    act(state, 0, Action::CastSpell {
        source: CastSource::Hand(hand_idx),
        caster_id,
        target: CastTarget::Displace(DisplaceTarget::Artifact(id)),
    });
    act(state, 0, Action::ChooseDestination { dest: Loc { sq, region: Region::Surface } });
}

#[test]
fn a_displaced_flame_stops_at_a_new_site_and_only_once_per_site() {
    let mut state = realm();
    let flame = conjure(&mut state, "Flame of the First Ones", 0, 6);
    let other = conjure(&mut state, "Toolbox", 0, 7);
    let me = avatar(&state, 0);
    unit_mut(&mut state, me).life = 10;
    let flame_at = |state: &GameState| state.artifacts.iter().find(|a| a.id == flame).unwrap().sq;

    displace(&mut state, other, 13);
    assert_eq!((life(&state, 0), life(&state, 1)), (10, 20), "another artifact moving is not a stop");
    displace(&mut state, flame, 12);
    assert_eq!(flame_at(&state), 12);
    assert_eq!((life(&state, 0), life(&state, 1)), (11, 19), "no bearer: moving the flame itself counts");
    displace(&mut state, flame, 6);
    assert_eq!((life(&state, 0), life(&state, 1)), (12, 18), "square 6 was entered but never stopped at");
    displace(&mut state, flame, 12);
    assert_eq!((life(&state, 0), life(&state, 1)), (12, 18), "square 12 is no longer new");
}

#[test]
fn telekinesis_pulling_a_flame_to_the_caster_counts_as_a_stop() {
    let mut state = realm();
    let flame = conjure(&mut state, "Flame of the First Ones", 1, 1);
    let me = avatar(&state, 0);
    unit_mut(&mut state, me).life = 10;
    cast_from_hand(&mut state, "Telekinesis", Some(flame));
    let pulled = state.artifacts.iter().find(|a| a.id == flame).unwrap();
    assert_eq!((pulled.sq, pulled.carried_by), (0, Some(avatar(&state, 0))));
    assert_eq!((life(&state, 0), life(&state, 1)), (11, 19));
}

// ---------------------------------------------------------------------------
// Interrogator
// ---------------------------------------------------------------------------

const PAY: Action = Action::ChoosePayment { pay: true };
const DRAW: Action = Action::ChoosePayment { pay: false };

fn interrogation_realm() -> GameState {
    let mut state = realm_as("Interrogator");
    let foe = avatar(&state, 1);
    unit_mut(&mut state, foe).sq = 18;
    state
}

fn smite(state: &mut GameState, caster: u16, target: u16) {
    state.players[0].hand.push(card("Smite"));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    act(state, 0, Action::CastMagic { hand_idx, caster_id: caster, target_sq: None, target_unit: Some(target) });
}

#[test]
fn a_smite_strike_on_an_enemy_avatar_offers_the_payment_or_a_draw() {
    let mut state = interrogation_realm();
    let foe = avatar(&state, 1);
    let bears = put(&mut state, "Brown Bears", 0, 17, Region::Surface);
    let hand = state.players[0].hand.len();
    smite(&mut state, bears, foe);
    assert_eq!(life(&state, 1), 16, "the strike landed");
    assert_eq!(actions(&state, 1), [PAY, DRAW], "the struck player chooses");
    assert!(actions(&state, 0).is_empty());
    assert_eq!(state.players[0].hand.len(), hand, "nothing is drawn yet");

    let mut paid = state.clone();
    act(&mut paid, 1, PAY);
    assert_eq!(life(&paid, 1), 13);
    assert_eq!(paid.players[0].hand.len(), hand);
    assert!(!paid.has_pending_response());

    act(&mut state, 1, DRAW);
    assert_eq!(life(&state, 1), 16);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert!(!state.has_pending_response());
}

#[test]
fn a_non_combat_strike_that_leaves_two_life_draws_without_a_choice() {
    let mut state = interrogation_realm();
    let foe = avatar(&state, 1);
    unit_mut(&mut state, foe).life = 5;
    let bears = put(&mut state, "Brown Bears", 0, 17, Region::Surface);
    let hand = state.players[0].hand.len();
    smite(&mut state, bears, foe);
    assert_eq!(life(&state, 1), 1);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert!(!state.has_pending_response());
}

#[test]
fn a_spin_attack_prompts_once_for_the_avatar_and_not_for_minions() {
    let mut state = interrogation_realm();
    let ally = put(&mut state, "Brown Bears", 0, 18, Region::Surface);
    let minion = put(&mut state, "Brown Bears", 1, 18, Region::Surface);
    let hand = state.players[0].hand.len();
    cast_from_hand(&mut state, "Spin Attack", Some(ally));
    assert_eq!(life(&state, 1), 16);
    assert!(!alive(&state, minion) || damage(&state, minion) > 0, "the other enemy there is struck too");
    assert_eq!(actions(&state, 1), [PAY, DRAW]);
    act(&mut state, 1, PAY);
    assert_eq!(life(&state, 1), 13);
    assert_eq!(state.players[0].hand.len(), hand);
    assert!(!state.has_pending_response());
}

#[test]
fn a_strike_by_the_interrogators_opponent_or_on_a_minion_offers_nothing() {
    let mut state = interrogation_realm();
    let enemy_bears = put(&mut state, "Brown Bears", 1, 17, Region::Surface);
    let ally = put(&mut state, "Brown Bears", 0, 12, Region::Surface);
    let hand = state.players[0].hand.len();
    smite(&mut state, ally, enemy_bears);
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].hand.len(), hand);
}

#[test]
fn a_falling_stars_strikes_prompt_for_an_avatar_where_it_lands() {
    let mut state = interrogation_realm();
    let foe = avatar(&state, 1);
    unit_mut(&mut state, foe).sq = 6;
    state.players[0].hand = vec![card("Falling Star")];
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 6 });
    for _ in 0..2 {
        end_turn(&mut state, 0);
        act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
        end_turn(&mut state, 1);
        act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
    state.players[0].hand = vec![card("Brown Bears")];
    end_turn(&mut state, 0);
    act(&mut state, 0, Action::ChoosePlacement { placement: Some(Placement::Hand { hand_idx: 0, sq: 6 }) });
    assert_eq!(life(&state, 1), 16, "the star's minion struck the Avatar");
    assert_eq!(actions(&state, 1), [PAY, DRAW]);
    act(&mut state, 1, PAY);
    assert_eq!(life(&state, 1), 13);
    assert!(!state.has_pending_response());
}

#[test]
fn orb_copies_three_declared_sites_without_consuming_the_original() {
    let mut base = realm();
    let id = base.alloc_id();
    base.artifacts.push(Artifact {
        id, card: card("Orb of Ba'al Berith"), owner: 1, controller: 1, sq: 1,
        region: Region::Surface, carried_by: None, facing: 0, tapped: false,
    });
    let original = slug(&mut base, 1, 12);
    let alternative = slug(&mut base, 1, 2);
    let cast = shower(&mut base);
    for action in [cast, pick(12), pick(4), pick(15)] {
        act(&mut base, 0, action);
    }
    let keep = Action::ChooseCast { declaration: CastDeclaration::KeepTargets };
    let site = |sq| Action::ChooseCast {
        declaration: CastDeclaration::New {
            origin: None, target: CastTarget::Magic { target_sq: Some(sq), target_unit: None },
        },
    };
    assert!(offered(&base, 0, keep));
    assert_eq!(dealt(&base, original), 0);
    let mana = base.available_mana(0);
    let mut same = base.clone();
    act(&mut same, 0, keep);
    assert_eq!(dealt(&same, original), 14);
    assert_eq!(dealt(&same, alternative), 0);
    assert!(apply(&mut base, 1, site(2)).is_err());
    act(&mut base, 0, site(2));
    for action in [keep, site(2), site(3), site(7)] {
        assert!(!offered(&base, 0, action));
        assert!(apply(&mut base, 0, action).is_err());
    }
    act(&mut base, 0, site(4));
    assert_eq!(dealt(&base, original), 0);
    act(&mut base, 0, site(15));
    assert_eq!(dealt(&base, original), 7);
    assert_eq!(dealt(&base, alternative), 7);
    for mut state in [same, base] {
        assert_eq!(state.available_mana(0), mana);
        assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == card("Meteor Shower")).count(), 1);
        assert!(apply(&mut state, 0, site(15)).is_err());
    }
}

#[test]
fn interrogation_holds_smite_and_settles_once_after_the_choice() {
    let mut state = interrogation_realm();
    let foe = avatar(&state, 1);
    let bears = put(&mut state, "Brown Bears", 0, 17, Region::Surface);
    smite(&mut state, bears, foe);
    assert_eq!(actions(&state,1), [PAY,DRAW]);
    assert!(!in_cemetery(&state,0,"Smite"));
    assert!(apply(&mut state,0,PAY).is_err());
    for answer in [PAY,DRAW] {
        let mut branch = state.clone();
        act(&mut branch,1,answer);
        assert!(apply(&mut branch,1,answer).is_err());
        assert_eq!(branch.players[0].cemetery.iter().filter(|&&c| c == card("Smite")).count(),1);
        assert_eq!(life(&branch,1),if answer==PAY {13}else{16});
    }
}

#[test]
fn spin_attack_waits_for_interrogation_before_the_death_scan() {
    let mut state = interrogation_realm();
    let ally = put(&mut state, "Brown Bears", 0, 18, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 18, Region::Surface);
    cast_from_hand(&mut state,"Spin Attack",Some(ally));
    assert_eq!(actions(&state,1),[PAY,DRAW]);
    assert!(state.unit_index(victim).is_some());
    assert!(!in_cemetery(&state, 0, "Spin Attack"));
    for answer in [PAY, DRAW] {
        let mut branch = state.clone();
        act(&mut branch, 1, answer);
        assert!(branch.unit_index(victim).is_none());
        assert_eq!(life(&branch, 1), if answer == PAY { 13 } else { 16 });
        assert_eq!(branch.players[0].cemetery.iter().filter(|&&c| c == card("Spin Attack")).count(), 1);
        assert!(!branch.has_pending_response());
    }
}

#[test]
fn leap_interrogation_precedes_deaths_and_spell_return() {
    let mut state = interrogation_realm();
    let ally = put(&mut state, "Bosk Troll", 0, 18, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 18, Region::Surface);
    cast_from_hand(&mut state, "Leap Attack", None);
    act(&mut state, 0, Action::ChooseUnit { unit_id: ally });
    act(&mut state, 0, Action::ChooseEntity { entity_id: None });
    assert_eq!(actions(&state, 1), [PAY, DRAW]);
    assert!(state.unit_index(victim).is_some());
    assert!(!state.players[0].cemetery.contains(&card("Leap Attack")));
    act(&mut state, 1, PAY);
    assert!(state.unit_index(victim).is_none());
    assert!(state.players[0].cemetery.contains(&card("Leap Attack")));
    assert!(!state.has_pending_response());
}

#[test]
fn ranged_interrogation_returns_to_the_archers_step() {
    let mut state = interrogation_realm();
    let shooter = put(&mut state, "Kite Archer", 0, 13, Region::Surface);
    state.turn += 1;
    act(&mut state, 0, Action::ShootRanged {
        unit_id: shooter, direction: sorcery_engine::grid::CardinalDirection::North,
    });
    let decline = Action::ChooseStep { dest: None };
    assert_eq!(actions(&state, 1), [PAY, DRAW]);
    assert!(!offered(&state, 0, decline));
    act(&mut state, 1, DRAW);
    assert!(offered(&state, 0, decline));
    act(&mut state, 0, decline);
    assert!(!state.has_pending_response());
}

#[test]
fn genesis_strike_waits_for_interrogation_before_removing_the_other_victim() {
    let mut state = interrogation_realm();
    let foe = avatar(&state, 1);
    unit_mut(&mut state, foe).sq = 1;
    let victim = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let titan = cast_minion(&mut state, "Wraetannis Titan", 1);
    assert_eq!(actions(&state, 1), [PAY, DRAW]);
    assert!(state.unit_index(victim).is_some(), "death scan ran before payment");
    let hand = state.players[0].hand.len();
    act(&mut state, 1, DRAW);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert!(state.unit_index(victim).is_none());
    assert!(state.unit_index(titan).is_some());
    assert!(!state.has_pending_response());
}

#[test]
fn hellstar_waits_for_the_other_seats_prevention_before_the_start_draw() {
    use sorcery_engine::engine::DamagePrevention;
    let mut s = realm();
    put(&mut s, "Hellstar", 0, 12, Region::Surface);
    let victim = put(&mut s, "Tufted Turtles", 1, 12, Region::Surface);
    unit_mut(&mut s, victim).ward = true;
    let other = slug(&mut s, 1, 11);
    end_turn(&mut s, 0);
    end_turn(&mut s, 1);
    let choices = [DamagePrevention::Spend(PreventionKind::Printed), DamagePrevention::Ward]
        .map(|effect| Action::ChooseDamagePrevention { unit_id: victim, effect });
    assert_eq!(actions(&s, 1), choices);
    #[cfg(feature = "serde")]
    for branch in prevention_branches(&s, victim) {
        assert_eq!(dealt(&branch, other), 5);
        assert_eq!(branch.phase, Phase::Start);
    }
    assert_eq!(dealt(&s, other), 0);
    assert!(apply(&mut s, 0, choices[1]).is_err());
    assert_eq!(actions(&s, 1), choices);
    act(&mut s, 1, choices[1]);
    assert!(!unit(&s, victim).ward);
    assert_eq!(dealt(&s, other), 5);
    assert_eq!(s.phase, Phase::Start);
    assert_eq!(s.active_player, 0);
}

#[cfg(feature = "serde")]
include!("support/prevention_branches.rs");

#[cfg(feature = "serde")]
#[test]
fn lethal_activation_waits_for_prevention_before_settlement() {
    let mut s = realm();
    let worm = put(&mut s, "Mester Stoor Worm", 0, 7, Region::Surface);
    let t = put(&mut s, "Tufted Turtles", 1, 12, Region::Surface);
    unit_mut(&mut s, t).ward = true;
    let other = plain_slug(&mut s, 1, 17);
    assert!(apply(&mut s, 0, Action::ActivateAbility { source_id: worm, ability: Activation::BreakStealth }).is_err());
    assert!(!unit(&s, worm).tapped);
    let mut trace = Vec::new();
    let action = worm_action(worm, CardinalDirection::North);
    assert!(offered(&s, 0, action));
    apply_action_with::<true, _>(&mut s, 0, action, &registry(), &mut trace).unwrap();
    assert_eq!(trace.iter().filter(|hit| hit.card == card("Mester Stoor Worm")).count(), 1);
    assert!(unit(&s, worm).tapped);
    assert!(alive(&s, other));
    for branch in prevention_branches(&s, t) {
        assert!(unit(&branch, worm).tapped);
        assert!(!alive(&branch, other));
    }
}

#[cfg(feature = "serde")]
#[test]
fn sacrificed_site_waits_for_damage_then_returns_to_its_physical_owner() {
    let mut s = realm();
    let caster = avatar(&s, 0);
    unit_mut(&mut s, caster).sq = 12;
    let mut site = Site::played(card("Valley"), 1, 12);
    site.controller = 0;
    s.sites[12] = Some(site);
    let t = put(&mut s, "Tufted Turtles", 1, 12, Region::Surface);
    unit_mut(&mut s, t).ward = true;
    cast_minion(&mut s, "King Krakalak", 12);
    assert!(s.sites[12].unwrap().is_rubble);
    assert_eq!(unit(&s, caster).life, 20);
    for seat in [0, 1] { assert!(!in_cemetery(&s, seat, "Valley")); }
    for branch in prevention_branches(&s, t) {
        assert_eq!(unit(&branch, caster).life, 15);
        assert!(!in_cemetery(&branch, 0, "Valley"));
        assert_eq!(branch.players[1].cemetery.iter().filter(|&&c| c == card("Valley")).count(), 1);
    }
}

#[test]
fn leaving_permafrost_and_losing_shackles_expire_independently() {
    let mut s = realm();
    permafrost(&mut s, 12);
    let caster_id = avatar(&s, 0);
    unit_mut(&mut s, caster_id).sq = 12;
    let giant = cast_minion(&mut s, "Slumbering Giantess", 12);
    zap(&mut s, giant, 1);
    let id = s.alloc_id();
    s.artifacts.push(Artifact {
        id, card: card("Iron Shackles"), owner: 1, controller: 1, sq: 12,
        region: Region::Surface, carried_by: Some(giant), facing: 0, tapped: false,
    });
    let settle = |s: &mut GameState| sorcery_engine::engine::check_state_based_with::<false, _>(s, &registry(), &mut vec![]);
    settle(&mut s);
    for move_first in [false, true] {
        let mut branch = s.clone();
        for moving in [move_first, !move_first] {
            if moving {
                let hand_idx = branch.players[0].hand.len() as u8;
                branch.players[0].hand.push(card("Slide"));
                act(&mut branch, 0, Action::CastMagic { hand_idx, caster_id, target_sq: None, target_unit: Some(giant) });
                act(&mut branch, 0, Action::ChooseDirection { direction: sorcery_engine::grid::CardinalDirection::East });
                assert_eq!(unit(&branch, giant).sq, 14);
                assert!(!unit(&branch, giant).is_asleep());
            } else {
                assert!(sorcery_engine::catalog::minion_conditions::banish_artifact_id(&mut branch, id));
                settle(&mut branch);
            }
            assert_eq!(unit(&branch, giant).is_disabled(), moving == move_first);
        }
    }
}
