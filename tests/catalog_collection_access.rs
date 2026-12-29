use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, Activation};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("missing card {name}"))
}

fn realm_with_avatars(p0_avatar: &str, p1_avatar: &str) -> GameState {
    let deck = |avatar: &str| DeckSpec {
        avatar: card(avatar),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state =
        create_game_in_format([deck(p0_avatar), deck(p1_avatar)], 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let owner = if sq < 10 { 0 } else { 1 };
        *site = Some(Site::played(card("Valley"), owner, sq as u8));
    }
    for owner in 0..2 {
        state.players[owner].spellbook = vec![card("Firebolts"); 10].into();
        state.players[owner].atlas = vec![card("Valley"); 5].into();
    }
    for (owner, sq) in [(0, 0), (1, 19)] {
        let avatar = state.players[owner].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, owner, sq, Region::Surface).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].entered_turn = 1;
    id
}

fn put_artifact(state: &mut GameState, name: &str, owner: u8, sq: u8, carried_by: Option<u16>) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    });
    id
}

fn offers(state: &GameState, player: u8) -> Vec<Action> {
    expand_actions_with(state, player, &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let reg = StaticScriptRegistry::build();
    let legal = expand_actions_with(state, player, &reg);
    assert!(legal.contains(&action), "expected legal action {action:?} in {legal:?}");
    apply_action_with::<false, _>(state, player, action, &reg, &mut Vec::new()).unwrap();
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn avatar(state: &GameState, player: usize) -> &Unit {
    unit(state, state.players[player].avatar_unit_id)
}

fn untap(state: &mut GameState, id: u16) {
    let idx = state.unit_index(id).unwrap();
    state.units[idx].tapped = false;
}

fn step(state: &mut GameState, id: u16, sq: u8) {
    untap(state, id);
    act(state, 0, Action::MoveUnit { unit_id: id, dest: Loc { sq, region: Region::Surface } });
}

// ---------------------------------------------------------------------------
// Interrogator
// ---------------------------------------------------------------------------

#[test]
fn interrogator_taps_to_play_or_draw_a_site() {
    let mut state = realm_with_avatars("Interrogator", "Sorcerer");
    let atlas = state.players[0].atlas.len();
    let hand = state.players[0].hand.len();
    act(&mut state, 0, Action::AvatarDrawSite);
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert!(avatar(&state, 0).tapped);
    assert!(!offers(&state, 0).contains(&Action::AvatarDrawSite));

    let mut state = realm_with_avatars("Interrogator", "Sorcerer");
    state.sites[1] = None;
    state.players[0].hand.push(card("Valley"));
    let hand_idx = state.players[0].hand.len() as u8 - 1;
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx, sq: 1 });
    assert_eq!(state.sites[1].unwrap().card, card("Valley"));
    assert_eq!(state.sites[1].unwrap().controller, 0);
    assert!(avatar(&state, 0).tapped);
}

fn interrogation_setup(enemy_life: i16, power_mod: i8) -> (GameState, u16) {
    let mut state = realm_with_avatars("Interrogator", "Sorcerer");
    let attacker = put(&mut state, "Foot Soldier", 0, 19);
    let idx = state.unit_index(attacker).unwrap();
    state.units[idx].power_mod = power_mod;
    let enemy = state.players[1].avatar_unit_id;
    let slot = state.unit_index(enemy).unwrap();
    state.units[slot].life = enemy_life;
    (state, attacker)
}

fn attack_enemy_avatar(state: &mut GameState, attacker: u16) {
    let target_id = state.players[1].avatar_unit_id;
    act(state, 0, Action::AttackUnit { attacker_id: attacker, target_id });
}

#[test]
fn interrogator_ally_strike_on_enemy_avatar_draws_unless_they_pay_three_life() {
    let (mut state, attacker) = interrogation_setup(20, 0);
    attack_enemy_avatar(&mut state, attacker);
    // The struck player decides immediately after the strike, before the death scan:
    // the attacker took a lethal retaliation strike but is still in the realm.
    let choices = offers(&state, 1);
    assert!(choices.contains(&Action::ChoosePayment { pay: true }));
    assert!(choices.contains(&Action::ChoosePayment { pay: false }));
    assert!(offers(&state, 0).is_empty());
    assert_eq!(avatar(&state, 1).life, 19);
    assert_eq!(unit(&state, attacker).damage, 1);
    assert!(state.players[0].cemetery.is_empty());

    let hand = state.players[0].hand.len();
    let mut paid = state.clone();
    act(&mut paid, 1, Action::ChoosePayment { pay: true });
    assert_eq!(avatar(&paid, 1).life, 16);
    assert_eq!(paid.players[0].hand.len(), hand);
    assert!(paid.unit_index(attacker).is_none());

    act(&mut state, 1, Action::ChoosePayment { pay: false });
    assert_eq!(avatar(&state, 1).life, 19);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert_eq!(*state.players[0].hand.last().unwrap(), card("Firebolts"));
    assert!(state.unit_index(attacker).is_none());
}

#[test]
fn interrogator_draws_without_a_choice_when_the_strike_leaves_two_or_less_life() {
    // Four life struck for two leaves two: too little to pay 3 life.
    let (mut state, attacker) = interrogation_setup(4, 1);
    let hand = state.players[0].hand.len();
    attack_enemy_avatar(&mut state, attacker);
    assert_eq!(avatar(&state, 1).life, 2);
    assert_eq!(state.players[0].hand.len(), hand + 1);
    assert!(!offers(&state, 1).contains(&Action::ChoosePayment { pay: false }));

    // Five life struck for two leaves three, which can still be paid.
    let (mut state, attacker) = interrogation_setup(5, 1);
    attack_enemy_avatar(&mut state, attacker);
    act(&mut state, 1, Action::ChoosePayment { pay: true });
    let enemy = avatar(&state, 1);
    assert_eq!(enemy.life, 0);
    assert!(enemy.deaths_door);
    assert_eq!(state.players[0].hand.len(), hand);
}

#[test]
fn interrogator_triggers_on_zero_damage_strikes_but_not_for_enemy_strikes() {
    // Zero power still strikes.
    let (mut state, attacker) = interrogation_setup(20, -1);
    let idx = state.unit_index(attacker).unwrap();
    state.units[idx].power_mod = -1;
    assert_eq!(state.unit_power(unit(&state, attacker)), 0);
    attack_enemy_avatar(&mut state, attacker);
    assert_eq!(avatar(&state, 1).life, 20);
    assert!(offers(&state, 1).contains(&Action::ChoosePayment { pay: true }));

    // An enemy ally striking the Interrogator does not trigger it.
    let mut state = realm_with_avatars("Interrogator", "Sorcerer");
    state.active_player = 1;
    let enemy = put(&mut state, "Foot Soldier", 1, 0);
    let hand = state.players[1].hand.len();
    let target_id = state.players[0].avatar_unit_id;
    act(&mut state, 1, Action::AttackUnit { attacker_id: enemy, target_id });
    assert_eq!(avatar(&state, 0).life, 19);
    assert!(!offers(&state, 0).contains(&Action::ChoosePayment { pay: true }));
    assert_eq!(state.players[1].hand.len(), hand);
    assert_eq!(state.players[0].hand.len(), 0);

    // Minion strikes on minions do not trigger it.
    let mut state = realm_with_avatars("Interrogator", "Sorcerer");
    let attacker = put(&mut state, "Foot Soldier", 0, 5);
    let defender = put(&mut state, "Foot Soldier", 1, 5);
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: defender });
    assert!(state.players[0].hand.is_empty());
}

// ---------------------------------------------------------------------------
// Flame of the First Ones
// ---------------------------------------------------------------------------

#[test]
fn flame_of_the_first_ones_heals_and_drains_when_it_stops_at_a_new_site() {
    let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
    let bearer = put(&mut state, "Foot Soldier", 0, 2);
    put_artifact(&mut state, "Flame of the First Ones", 0, 2, Some(bearer));
    let p0 = state.players[0].avatar_unit_id;
    let slot = state.unit_index(p0).unwrap();
    state.units[slot].life = 10;

    // Entering the realm at square 2 is not a stop. Moving to square 3 is.
    step(&mut state, bearer, 3);
    assert_eq!(avatar(&state, 0).life, 11);
    assert_eq!(avatar(&state, 1).life, 19);

    // Square 2 is new: the flame entered there but never stopped there.
    step(&mut state, bearer, 2);
    assert_eq!(avatar(&state, 0).life, 12);
    assert_eq!(avatar(&state, 1).life, 18);

    // Square 3 is no longer new.
    step(&mut state, bearer, 3);
    assert_eq!(avatar(&state, 0).life, 12);
    assert_eq!(avatar(&state, 1).life, 18);

    // A unit without the flame does nothing.
    let other = put(&mut state, "Foot Soldier", 0, 6);
    step(&mut state, other, 7);
    assert_eq!(avatar(&state, 1).life, 18);
}

// Codex, Site: what is carried along with a moving site doesn't count as moving.
#[test]
fn flame_of_the_first_ones_does_not_stop_when_its_site_moves() {
    let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
    state.sites[6] = Some(Site::played(card("Landslide"), 0, 6));
    let flame = put_artifact(&mut state, "Flame of the First Ones", 0, 7, None);
    state.gain_mana(0, 5);
    act(&mut state, 0, Action::SpringTrap { sq: 6, target_sq: Some(7), target_unit: None });
    assert_eq!(state.sites[7].unwrap().physical_card(), card("Landslide"));
    assert_eq!(state.artifacts.iter().find(|a| a.id == flame).unwrap().sq, 6, "it rides its site");
    assert_eq!(avatar(&state, 1).life, 20);

    // Carried off by a minion, it does stop at a new site.
    let bearer = put(&mut state, "Foot Soldier", 0, 6);
    state.artifacts.iter_mut().find(|a| a.id == flame).unwrap().carried_by = Some(bearer);
    step(&mut state, bearer, 5);
    assert_eq!(avatar(&state, 1).life, 19);
}

// ---------------------------------------------------------------------------
// Toolbox and Silver Bullet
// ---------------------------------------------------------------------------

fn collection_casts(state: &GameState, caster: u16) -> Vec<Action> {
    offers(state, 0)
        .into_iter()
        .filter(|action| matches!(action, Action::CastSpell { caster_id, .. } if *caster_id == caster))
        .collect()
}

fn toolbox_realm(artifact: &str) -> (GameState, u16, u16) {
    let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
    state.sites[3] = Some(Site::played(card("Spire"), 0, 3));
    state.players[0].collection = vec![card("Bosk Troll"), card("Kite Archer"), card("Valley")];
    let bearer = put(&mut state, "Foot Soldier", 0, 2);
    let artifact = put_artifact(&mut state, artifact, 0, 2, Some(bearer));
    (state, bearer, artifact)
}

fn activate(state: &mut GameState, source_id: u16) {
    act(state, 0, Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    });
}

#[test]
fn toolbox_sacrifices_so_a_non_spellcaster_bearer_casts_an_ordinary_collection_spell() {
    let (mut state, bearer, toolbox) = toolbox_realm("Toolbox");
    // The Foot Soldier is not a Spellcaster and cannot normally cast.
    state.players[0].hand.push(card("Wild Boars"));
    assert!(collection_casts(&state, bearer).is_empty());

    activate(&mut state, toolbox);
    assert!(state.artifacts.iter().all(|artifact| artifact.id != toolbox));
    assert!(state.players[0].cemetery.contains(&card("Toolbox")));
    let choices = offers(&state, 0);
    assert!(choices.contains(&Action::DrawFromCollection { card: card("Bosk Troll") }));
    assert!(!choices.contains(&Action::DrawFromCollection { card: card("Kite Archer") }));
    assert!(!choices.contains(&Action::DrawFromCollection { card: card("Valley") }));
    assert!(choices.contains(&Action::DeclineCollectionCast));
    assert!(offers(&state, 1).is_empty());

    act(&mut state, 0, Action::DrawFromCollection { card: card("Bosk Troll") });
    let casts = collection_casts(&state, bearer);
    assert!(!casts.is_empty());
    // Only the chosen collection spell is offered, not the Wild Boars in hand.
    assert!(!offers(&state, 0).iter().any(|action| matches!(
        action,
        Action::CastMinion { .. } | Action::CastMinionWithCaster { .. }
    )));

    let mut declined = state.clone();
    act(&mut declined, 0, Action::DeclineCollectionCast);
    assert_eq!(declined.players[0].collection.iter().filter(|&&c| c == card("Bosk Troll")).count(), 1);
    assert!(collection_casts(&declined, bearer).is_empty());

    let mana = state.available_mana(0);
    act(&mut state, 0, casts[0]);
    assert_eq!(state.available_mana(0), mana - 2);
    assert!(state.units.iter().any(|unit| unit.card == card("Bosk Troll")));
    assert!(!state.players[0].collection.contains(&card("Bosk Troll")));
    // The permission ends with the cast.
    assert!(collection_casts(&state, bearer).is_empty());
}

#[test]
fn silver_bullet_taps_and_sacrifices_for_an_exceptional_collection_spell() {
    let (mut state, bearer, bullet) = toolbox_realm("Silver Bullet");
    let mut tapped = state.clone();
    untap(&mut tapped, bearer);
    let idx = tapped.unit_index(bearer).unwrap();
    tapped.units[idx].tapped = true;
    assert!(!offers(&tapped, 0).contains(&Action::ActivateAbility {
        source_id: bullet,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    }));

    activate(&mut state, bullet);
    assert!(unit(&state, bearer).tapped);
    assert!(state.players[0].cemetery.contains(&card("Silver Bullet")));
    let choices = offers(&state, 0);
    assert!(choices.contains(&Action::DrawFromCollection { card: card("Kite Archer") }));
    assert!(!choices.contains(&Action::DrawFromCollection { card: card("Bosk Troll") }));
    act(&mut state, 0, Action::DrawFromCollection { card: card("Kite Archer") });
    let casts = collection_casts(&state, bearer);
    assert!(!casts.is_empty());
    act(&mut state, 0, casts[0]);
    assert!(state.units.iter().any(|unit| unit.card == card("Kite Archer")));
}

// Bureau of Occult Control: "Players must pay (2) to access a collection or cemetery." The FAQ has
// it paid when the ability is used, as a separate cost.
#[test]
fn toolbox_and_silver_bullet_pay_the_bureau_when_used() {
    for (artifact, spell, cost) in [("Toolbox", "Bosk Troll", 2), ("Silver Bullet", "Kite Archer", 3)] {
        let (mut state, bearer, id) = toolbox_realm(artifact);
        state.sites[19] = Some(Site::played(card("Bureau of Occult Control"), 1, 19));
        let mana = state.available_mana(0);
        let mut poor = state.clone();
        for sq in [0, 1, 3, 4, 5, 6, 7, 8, 9] {
            poor.sites[sq] = None;
        }
        assert_eq!(poor.available_mana(0), 1);
        assert!(!ability_offered(&poor, 0, id), "{artifact}");

        activate(&mut state, id);
        assert_eq!(state.available_mana(0), mana - 2, "{artifact}");
        act(&mut state, 0, Action::DrawFromCollection { card: card(spell) });
        let casts = collection_casts(&state, bearer);
        act(&mut state, 0, casts[0]);
        assert_eq!(state.available_mana(0), mana - 2 - cost, "{artifact}");
    }
}

// ---------------------------------------------------------------------------
// Duplicator
// ---------------------------------------------------------------------------

#[test]
fn duplicator_taps_to_play_or_draw_a_site() {
    let mut state = realm_with_avatars("Duplicator", "Sorcerer");
    let atlas = state.players[0].atlas.len();
    act(&mut state, 0, Action::AvatarDrawSite);
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert!(avatar(&state, 0).tapped);
    assert!(!offers(&state, 0).contains(&Action::AvatarDrawSite));

    let mut state = realm_with_avatars("Duplicator", "Sorcerer");
    state.sites[1] = None;
    state.players[0].hand.push(card("Valley"));
    let hand_idx = state.players[0].hand.iter().position(|&c| c == card("Valley")).unwrap() as u8;
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx, sq: 1 });
    assert_eq!(state.sites[1].unwrap().controller, 0);
    assert!(avatar(&state, 0).tapped);
}

// ---------------------------------------------------------------------------
// Bearer has "..." grants only the carrying unit the ability.
// ---------------------------------------------------------------------------

fn ability_offered(state: &GameState, player: u8, artifact: u16) -> bool {
    offers(state, player)
        .iter()
        .any(|action| matches!(action, Action::ActivateAbility { source_id, .. } if *source_id == artifact))
}

#[test]
fn bearer_granted_artifact_abilities_belong_to_the_carrying_unit_only() {
    for name in ["Holy Water", "Love Potion", "Spear of Destiny", "Rhongomyniad"] {
        let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
        // An enemy minion at square 2 gives Love Potion and Spear of Destiny a target.
        put(&mut state, "Foot Soldier", 1, 2);
        // Lying on the ground under the controller's Avatar, nobody bears it.
        let loose = put_artifact(&mut state, name, 0, 0, None);
        assert!(!ability_offered(&state, 0, loose), "{name} without a bearer");

        let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
        put(&mut state, "Foot Soldier", 1, 2);
        let ally = put(&mut state, "Foot Soldier", 0, 2);
        let carried = put_artifact(&mut state, name, 0, 2, Some(ally));
        assert!(ability_offered(&state, 0, carried), "{name} for its bearer's controller");
        assert!(!ability_offered(&state, 1, carried), "{name} for the opponent");

        // An enemy bearer gets the ability, not the artifact's owner.
        let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
        put(&mut state, "Foot Soldier", 0, 2);
        let enemy = put(&mut state, "Foot Soldier", 1, 2);
        let taken = put_artifact(&mut state, name, 0, 2, Some(enemy));
        assert!(!ability_offered(&state, 0, taken), "{name} for its owner without the bearer");
        state.active_player = 1;
        assert!(ability_offered(&state, 1, taken), "{name} for the enemy bearer");
    }
}

#[test]
fn reserved_collection_cast_is_complete_and_private_in_a_session() {
    use sorcery_engine::session::{Choice, Session, SubmitError};
    for (artifact, chosen) in [("Toolbox", "Bosk Troll"), ("Silver Bullet", "Kite Archer")] {
        let (mut state, bearer, source) = toolbox_realm(artifact);
        activate(&mut state, source);
        act(&mut state, 0, Action::DrawFromCollection { card: card(chosen) });
        let expected = collection_casts(&state, bearer);
        assert!(!expected.is_empty());
        let mut host = Session::from_study_state(state);
        let owner = 0u8.try_into().unwrap();
        let opponent = 1u8.try_into().unwrap();
        let request = host.decision(owner).unwrap();
        assert!(host.unrepresented_actions(&request).unwrap().is_empty());
        let view = request.observation();
        assert!(view.private_spells.iter().any(|p| p.caster == bearer && p.cards == [card(chosen)]));
        assert!(expected.iter().all(|a| view.visible_choices.contains(a)));
        let waiting = host.observe(opponent);
        assert!(waiting.private_spells.is_empty() && waiting.visible_choices.is_empty());
        let index = view.visible_choices.iter().position(|a| a == &expected[0]).unwrap();
        let reply = Choice::Visible(index);
        assert_eq!(host.submit(opponent, &request, reply), Err(SubmitError::WrongViewer));
        host.submit(owner, &request, reply).unwrap();
        assert!(host.observe(owner).private_spells.is_empty());
        assert_eq!(host.submit(owner, &request, reply), Err(SubmitError::Stale));
    }
}
