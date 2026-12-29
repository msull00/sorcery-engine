use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::geometry::occupies;
use sorcery_engine::effects::{EffectCtx, conjure_artifact_for, deal_damage_from_effect, summon_token_at};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format, CemeteryCard, SiteTarget};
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

/// Twenty sites cycling Stream, Stream, Valley, Spire. Player 1 owns square 14.
fn full_realm() -> GameState {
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
        let name = ["Stream", "Stream", "Valley", "Spire"][sq % 4];
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state.sites[14].as_mut().unwrap().controller = 1;
    let (a0, a1) = (state.players[0].avatar_unit_id, state.players[1].avatar_unit_id);
    unit_mut(&mut state, a0).sq = 0;
    unit_mut(&mut state, a1).sq = 14;
    state.players[0].hand.clear();
    state.players[1].hand.clear();
    set_mana(&mut state, 0, 20);
    set_mana(&mut state, 1, 20);
    state
}

/// The last `voids` squares have no site.
fn realm(voids: usize) -> GameState {
    let mut state = full_realm();
    for sq in 20 - voids..20 {
        state.sites[sq] = None;
    }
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

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &registry(), &mut Vec::new());
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn banished_or_dead(state: &GameState, name: &str) -> (bool, bool) {
    let gone = !state.units.iter().any(|u| u.card == card(name));
    (gone, state.players[0].cemetery.contains(&card(name)))
}

// --- Yog-Sothoth ---

fn cast_yog_action() -> Action {
    Action::CastMinion { hand_idx: 0, sq: 0, region: Region::Surface }
}

fn cast_yog(state: &mut GameState) -> Option<u16> {
    state.players[0].hand.insert(0, card("Yog-Sothoth"));
    set_mana(state, 0, 20);
    act(state, 0, cast_yog_action());
    state.units.iter().find(|u| u.card == card("Yog-Sothoth")).map(|u| u.id)
}

#[test]
fn yog_sothoth_is_cast_once_and_occupies_every_location_in_every_region() {
    let mut state = realm(5);
    state.players[0].hand.push(card("Yog-Sothoth"));
    let offered = actions(&state, 0);
    assert!(offered.contains(&cast_yog_action()), "{offered:?}");
    assert_eq!(offered.iter().filter(|a| matches!(a, Action::CastMinion { .. })).count(), 1);
    act(&mut state, 0, cast_yog_action());
    let id = state.units.iter().find(|u| u.card == card("Yog-Sothoth")).expect("on the realm").id;
    let yog = unit(&state, id);
    let terrain = state.terrain_masks();
    for sq in 0u8..20 {
        let here = 1u32 << sq;
        for (region, expected) in [
            (Region::Surface, (terrain.land | terrain.water) & here != 0),
            (Region::Underground, terrain.land & here != 0),
            (Region::Underwater, terrain.water & here != 0),
            (Region::Void, terrain.void & here != 0),
        ] {
            assert_eq!(occupies(&state, &yog, Loc { sq, region }), expected, "square {sq} {region:?}");
        }
    }
    assert!(!actions(&state, 0).iter().any(|a| matches!(a, Action::MoveUnit { unit_id, .. } | Action::MoveAndAttack { attacker_id: unit_id, .. } if *unit_id == id)));
}

#[test]
fn yog_sothoth_survives_in_the_void_while_five_voids_remain() {
    let mut state = realm(5);
    let id = cast_yog(&mut state).expect("five voids");
    settle(&mut state);
    assert!(alive(&state, id));
    assert_eq!(banished_or_dead(&state, "Yog-Sothoth"), (false, false));
}

#[test]
fn yog_sothoth_is_banished_the_moment_fewer_than_five_voids_remain() {
    let mut state = realm(4);
    cast_yog(&mut state);
    assert_eq!(banished_or_dead(&state, "Yog-Sothoth"), (true, false), "banished on entry, not killed");

    let mut state = realm(5);
    let id = cast_yog(&mut state).unwrap();
    state.sites[15] = Some(Site::played(card("Valley"), 0, 15));
    settle(&mut state);
    assert!(!alive(&state, id));
    assert_eq!(banished_or_dead(&state, "Yog-Sothoth"), (true, false));
}

#[test]
fn the_void_site_counts_as_a_void_for_yog_sothoth() {
    let mut state = realm(4);
    state.sites[15] = Some(Site::played(card("The Void"), 0, 15));
    let id = cast_yog(&mut state).expect("four empty squares and The Void make five voids");
    settle(&mut state);
    assert!(alive(&state, id));
}

#[test]
fn a_silenced_or_disabled_yog_sothoth_keeps_its_size_and_is_banished_from_the_void() {
    for silence in [true, false] {
        let mut state = realm(5);
        let id = cast_yog(&mut state).unwrap();
        if silence {
            unit_mut(&mut state, id).silenced = true;
        } else {
            unit_mut(&mut state, id).disabled = true;
        }
        settle(&mut state);
        assert_eq!(banished_or_dead(&state, "Yog-Sothoth"), (true, false), "silence: {silence}");
    }
}

#[test]
fn yog_sothoth_is_fought_at_any_location() {
    let mut state = realm(5);
    let id = cast_yog(&mut state).unwrap();
    let soldier = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    state.active_player = 1;
    let attack = Action::MoveAndAttack {
        attacker_id: soldier,
        dest: Loc { sq: 9, region: Region::Surface },
        target: sorcery_engine::engine::AttackTarget::Unit(id),
    };
    act(&mut state, 1, attack);
    assert!(!alive(&state, soldier));
    assert!(unit(&state, id).damage > 0);
}

#[test]
fn yog_sothoth_ignores_site_entry_bans_damage_and_disabling() {
    // Gnome Hollows keeps out 3-power units. Jormungand is the control.
    let mut state = realm(5);
    state.players[0].hand.push(card("Jormungand"));
    assert!(actions(&state, 0).contains(&cast_yog_action()), "Jormungand is castable without the ban");
    state.sites[5] = Some(Site::played(card("Gnome Hollows"), 0, 5));
    assert!(!actions(&state, 0).contains(&cast_yog_action()), "Jormungand is kept out");
    state.players[0].hand.clear();
    let id = cast_yog(&mut state).expect("Yog-Sothoth ignores Gnome Hollows");

    let mut gate = state.clone();
    gate.sites[5] = Some(Site::played(card("Planar Gate"), 0, 5));
    let idx = gate.unit_index(id).unwrap();
    // Yog already occupies the void safely. Use an independent keyword to observe site immunity.
    gate.sites[6] = Some(Site::played(card("Standing Stones"), 0, 6));
    assert!(!gate.unit_keywords(&gate.units[idx]).has(Keywords::SPELLCASTER));
    gate.units[idx].silenced = true;
    assert!(gate.unit_keywords(&gate.units[idx]).has(Keywords::SPELLCASTER));
    assert!(gate.unit_keywords(&gate.units[idx]).has(Keywords::VOIDWALK));
    gate.sites[5].as_mut().unwrap().silenced = true;
    assert!(!gate.unit_keywords(&gate.units[idx]).has(Keywords::VOIDWALK));

    let ctx = EffectCtx {
        source_card: card("Remote Desert"),
        source_unit: None,
        controller: 1,
        sq: 6,
        region: Region::Surface,
        target_unit: Some(id),
        target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(id, 3)]);
    assert_eq!(unit(&state, id).damage, 0, "site damage is ignored");

    let troll = put(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    state.sites[6] = None;
    state.players[0].hand.push(card("Babbling Brook"));
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(&mut state, avatar).tapped = false;
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    assert!(unit(&state, troll).is_disabled(), "an ordinary minion is disabled by Babbling Brook");
    assert!(!unit(&state, id).is_disabled(), "Yog-Sothoth is not");
}

#[test]
fn yog_sothoth_is_not_killed_by_sites_that_kill_other_minions() {
    // Controls: an ordinary minion cast onto a Bottomless Pit, or burrowed below a nearby Sea of Ash, dies.
    let mut state = realm(5);
    state.sites[5] = Some(Site::played(card("Bottomless Pit"), 0, 5));
    state.sites[6] = Some(Site::played(card("Sea of Ash"), 0, 6));
    state.players[0].hand.push(card("Apprentice Wizard"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 5, region: Region::Surface });
    while let Some(order) = actions(&state, 0).into_iter().find(|a| matches!(a, Action::OrderSummonSite { .. } | Action::OrderGenesis { .. })) {
        act(&mut state, 0, order);
    }
    settle(&mut state);
    let wizard: Vec<u16> = state.units.iter().filter(|u| u.card == card("Apprentice Wizard")).map(|u| u.id).collect();
    assert!(wizard.iter().all(|&id| !alive(&state, id)), "a Bottomless Pit kills an ordinary minion");
    let digger = put(&mut state, "Foot Soldier", 1, 7, Region::Underground);
    settle(&mut state);
    assert!(!alive(&state, digger), "Sea of Ash kills a minion below a nearby site");

    let id = cast_yog(&mut state).expect("Yog-Sothoth is cast");
    settle(&mut state);
    assert!(alive(&state, id), "Yog-Sothoth occupies the Pit and every nearby underground location, unharmed");
    assert_eq!(state.units.iter().filter(|u| u.card == card("Yog-Sothoth")).count(), 1);
}

#[test]
fn yog_sothoth_cannot_be_sacrificed_or_moved_by_site_abilities() {
    let mut state = realm(5);
    let id = cast_yog(&mut state).expect("Yog-Sothoth is cast");
    let temple = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    state.sites[7] = Some(Site::played(card("Temple of Moloch"), 0, 7));
    let offerings = actions(&state, 0);
    let sacrifice = |unit| Action::ActivateSite { sq: 7, target: SiteTarget::Offering(unit) };
    assert!(offerings.contains(&sacrifice(temple)), "the ordinary minion can be sacrificed");
    assert!(!offerings.contains(&sacrifice(id)), "Yog-Sothoth is not offered");

    state.sites[7] = Some(Site::played(card("Wuthering Heights"), 0, 7));
    let flights: Vec<_> = actions(&state, 0).into_iter().filter_map(|action| match action {
        Action::ActivateSite { sq: 7, target: SiteTarget::Move { unit_id, .. } } => Some(unit_id),
        _ => None,
    }).collect();
    assert!(flights.contains(&temple), "an ordinary minion can be flown");
    assert!(!flights.contains(&id), "Yog-Sothoth cannot be flown");
}

// --- Shared helpers for permanents ---

use sorcery_engine::engine::DeckChoice;
use sorcery_engine::state::Artifact;

fn put_artifact(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    id
}

fn pick_square(sq: u8) -> Action {
    Action::ChooseSquare { sq: Some(sq) }
}

fn artifact_named(state: &GameState, name: &str) -> Option<Artifact> {
    state.artifacts.iter().find(|a| a.card == card(name)).copied()
}

// --- Pendulum of Peril ---

#[test]
fn pendulum_of_peril_kills_its_location_and_an_adjacent_one_the_turns_player_chooses() {
    let mut state = realm(0);
    put_artifact(&mut state, "Pendulum of Peril", 0, 7, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let mine = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let chosen = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let spared = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 1, 10, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    let offered = actions(&state, 0);
    for sq in [2, 6, 8, 12] {
        assert!(offered.contains(&pick_square(sq)), "{offered:?}");
    }
    assert!(!offered.contains(&pick_square(7)) && !offered.contains(&pick_square(10)));
    assert!(actions(&state, 1).is_empty(), "only the turn's player chooses");
    act(&mut state, 0, pick_square(8));
    for id in [here, mine, chosen] {
        assert!(!alive(&state, id));
    }
    assert!(alive(&state, spared) && alive(&state, far));
    assert!(artifact_named(&state, "Pendulum of Peril").is_some());
    assert_eq!(state.active_player, 1, "the turn passed");
}

#[test]
fn pendulum_of_peril_also_triggers_at_the_end_of_the_opponents_turn() {
    let mut state = realm(0);
    put_artifact(&mut state, "Pendulum of Peril", 0, 7, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, pick_square(2));
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    let here = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let chosen = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    act(&mut state, 1, Action::EndTurn);
    assert!(actions(&state, 0).is_empty(), "the opponent's turn: its player chooses");
    assert!(actions(&state, 1).contains(&pick_square(12)));
    act(&mut state, 1, pick_square(12));
    assert!(!alive(&state, here) && !alive(&state, chosen));
    assert!(alive(&state, other));
}

#[test]
fn pendulum_of_peril_with_one_or_no_adjacent_location_does_not_ask() {
    let mut state = realm(0);
    state.sites[5] = None;
    put_artifact(&mut state, "Pendulum of Peril", 0, 0, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 0, Region::Surface);
    let only = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    assert!(!alive(&state, here) && !alive(&state, only), "square 1 is the one adjacent location");

    let mut state = realm(0);
    state.sites[1] = None;
    state.sites[5] = None;
    put_artifact(&mut state, "Pendulum of Peril", 0, 0, Region::Surface);
    let here = put(&mut state, "Foot Soldier", 1, 0, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    assert!(!alive(&state, here), "no adjacent surface location, so only its own location");
}

#[test]
fn pendulum_of_peril_underground_only_reaches_adjacent_underground_locations() {
    let mut state = realm(0);
    put_artifact(&mut state, "Pendulum of Peril", 0, 7, Region::Underground);
    let surface = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    let below = put(&mut state, "Foot Soldier", 1, 7, Region::Underground);
    let beside_surface = put(&mut state, "Foot Soldier", 1, 6, Region::Surface);
    let beside_below = put(&mut state, "Foot Soldier", 1, 6, Region::Underground);
    act(&mut state, 0, Action::EndTurn);
    let offered = actions(&state, 0);
    assert_eq!(offered.len(), 2, "squares 2 and 6 are the adjacent land sites: {offered:?}");
    assert!(offered.contains(&pick_square(6)));
    act(&mut state, 0, pick_square(6));
    assert!(!alive(&state, below) && !alive(&state, beside_below));
    assert!(alive(&state, surface) && alive(&state, beside_surface), "regions are respected");
}

// --- The Geistwood ---

fn hand_size(state: &GameState, player: u8) -> usize {
    state.players[usize::from(player)].hand.len()
}

fn kill(state: &mut GameState, id: u16) {
    sorcery_engine::effects::kill_minion(state, id);
    settle(state);
}

#[test]
fn geistwood_makes_a_dying_minions_genesis_a_deathrite() {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
    // Apprentice Wizard's Genesis draws a spell.
    let wizard = put(&mut state, "Apprentice Wizard", 0, 5, Region::Surface);
    let before = hand_size(&state, 0);
    kill(&mut state, wizard);
    assert_eq!(hand_size(&state, 0), before + 1, "the Genesis resolved as a Deathrite");
    assert!(state.players[0].cemetery.contains(&card("Apprentice Wizard")));
}

#[test]
fn geistwood_does_nothing_for_other_sites_vanilla_minions_or_a_silenced_site() {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
    let elsewhere = put(&mut state, "Apprentice Wizard", 0, 6, Region::Surface);
    let vanilla = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    let before = hand_size(&state, 0);
    kill(&mut state, elsewhere);
    kill(&mut state, vanilla);
    assert_eq!(hand_size(&state, 0), before);

    state.sites[5].as_mut().unwrap().silenced = true;
    let wizard = put(&mut state, "Apprentice Wizard", 0, 5, Region::Surface);
    kill(&mut state, wizard);
    assert_eq!(hand_size(&state, 0), before, "a silenced Geistwood grants nothing");
}

#[test]
fn geistwood_reaches_a_minion_burrowed_under_it_and_applies_to_either_players_minions() {
    let mut state = realm(0);
    state.sites[6] = Some(Site::played(card("The Geistwood"), 0, 6));
    let burrowed = put(&mut state, "Apprentice Wizard", 1, 6, Region::Underground);
    let before = hand_size(&state, 1);
    kill(&mut state, burrowed);
    assert_eq!(hand_size(&state, 1), before + 1, "here includes the site's subsurface, and it is anyone's minion");
}

#[test]
fn geistwood_lets_the_controller_order_the_printed_deathrite_and_the_genesis() {
    for genesis_first in [false, true] {
        let mut state = realm(0);
        state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
        let maiden = put(&mut state, "Maiden, Mother, Crone", 0, 5, Region::Surface);
        let (mine, theirs) = (state.players[0].avatar_unit_id, state.players[1].avatar_unit_id);
        unit_mut(&mut state, mine).life = 15;
        let life = |state: &GameState, id: u16| unit(state, id).life;
        let (my_before, their_before) = (life(&state, mine), life(&state, theirs));
        sorcery_engine::effects::kill_minion(&mut state, maiden);
        settle(&mut state);
        let offered = actions(&state, 0);
        let deathrite = Action::OrderDeathrite { unit_id: maiden };
        let genesis = Action::OrderSiteDeathTrigger { sq: 5, victim_id: maiden };
        assert!(offered.contains(&deathrite) && offered.contains(&genesis), "{offered:?}");
        act(&mut state, 0, if genesis_first { genesis } else { deathrite });
        if state.phase != Phase::Over {
            let rest = actions(&state, 0);
            if let Some(next) = rest.into_iter().find(|a| matches!(a, Action::OrderDeathrite { .. } | Action::OrderSiteDeathTrigger { .. })) {
                act(&mut state, 0, next);
            }
        }
        assert_eq!(life(&state, theirs), their_before - 3, "the printed Deathrite resolved");
        assert_eq!(life(&state, mine), my_before + 3, "the Genesis resolved as a Deathrite");
    }
}

#[test]
fn geistwood_fires_genesis_abilities_the_summon_path_handles_natively() {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
    let damion = put(&mut state, "Young Master Damion", 0, 5, Region::Surface);
    state.players[0].collection = [card("Ghoul"), card("Ghoul")].into_iter().collect();
    kill(&mut state, damion);
    let ghouls = state.units.iter().filter(|u| u.card == card("Ghoul") && u.controller == 0).count();
    assert_eq!(ghouls, 2, "Young Master Damion's Genesis summoned his Ghouls when he died");
}

#[test]
fn geistwood_echoes_a_genesis_that_asks_for_a_target() {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("The Geistwood"), 0, 5));
    let imp = put(&mut state, "Vile Imp", 0, 5, Region::Surface);
    let victim = put(&mut state, "Ogre Goons", 1, 6, Region::Surface);
    kill(&mut state, imp);
    act(&mut state, 0, Action::ChooseEntity { entity_id: Some(victim) });
    assert_eq!(unit(&state, victim).damage, 2);
}

// --- Battlefield and conjuring broken artifacts ---

fn play_battlefield(state: &mut GameState, sq: u8) {
    state.sites[usize::from(sq)] = None;
    state.players[0].hand.insert(0, card("Battlefield"));
    let avatar = state.players[0].avatar_unit_id;
    unit_mut(state, avatar).tapped = false;
    act(state, 0, Action::AvatarPlaySite { hand_idx: 0, sq });
}

fn cemetery_pick(owner: u8, index: u16) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner, index: usize::from(index) }) }
}

#[test]
fn battlefield_conjures_a_broken_weapon_or_armor_from_either_cemetery_here() {
    let mut state = realm(0);
    state.players[0].cemetery = [card("Excalibur"), card("Alabaster Box"), card("Foot Soldier")].into_iter().collect();
    state.players[1].cemetery = [card("Seven-League Boots")].into_iter().collect();
    play_battlefield(&mut state, 5);
    let offered = actions(&state, 0);
    assert!(offered.contains(&cemetery_pick(0, 0)) && offered.contains(&cemetery_pick(1, 0)), "{offered:?}");
    assert_eq!(offered.iter().filter(|a| matches!(a, Action::ChooseCemeteryCard { .. })).count(), 2,
        "a non-Weapon artifact and a minion are not offered");
    assert!(actions(&state, 1).is_empty());
    act(&mut state, 0, cemetery_pick(1, 0));
    let boots = artifact_named(&state, "Seven-League Boots").expect("conjured");
    assert_eq!((boots.sq, boots.region, boots.carried_by), (5, Region::Surface, None));
    assert_eq!((boots.owner, boots.controller), (1, 0), "its owner keeps the card, the conjurer controls it");
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.players[0].cemetery.to_vec(), vec![card("Excalibur"), card("Alabaster Box"), card("Foot Soldier")]);
}

#[test]
fn battlefield_takes_the_only_broken_weapon_and_does_nothing_without_one() {
    let mut state = realm(0);
    state.players[0].cemetery = [card("Bull Whip"), card("Bull Whip")].into_iter().collect();
    play_battlefield(&mut state, 5);
    assert!(artifact_named(&state, "Bull Whip").is_some(), "identical copies are one choice");
    assert_eq!(state.players[0].cemetery.to_vec(), vec![card("Bull Whip")], "only one copy left the cemetery");

    let mut state = realm(0);
    state.players[0].cemetery = [card("Alabaster Box")].into_iter().collect();
    play_battlefield(&mut state, 5);
    assert!(state.artifacts.is_empty());
    assert_eq!(state.players[0].cemetery.to_vec(), vec![card("Alabaster Box")]);
}

// --- Altar of Malachai ---

fn on_the_brink(state: &mut GameState, player: u8) -> u16 {
    let id = state.players[usize::from(player)].avatar_unit_id;
    let avatar = unit_mut(state, id);
    avatar.life = 0;
    avatar.deaths_door = true;
    avatar.door_turn = 0;
    id
}

fn strike_avatar(state: &mut GameState, id: u16) {
    let ctx = EffectCtx {
        source_card: card("Remote Desert"),
        source_unit: None,
        controller: 1,
        sq: 6,
        region: Region::Surface,
        target_unit: Some(id),
        target_sq: None,
    };
    deal_damage_from_effect(state, &ctx, [(id, 2)]);
}

fn altar_realm() -> (GameState, u16, u16) {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("Altar of Malachai"), 0, 5));
    let avatar = on_the_brink(&mut state, 0);
    let minion = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    (state, avatar, minion)
}

#[test]
fn altar_of_malachai_lets_you_sacrifice_a_minion_atop_it_instead_of_dying_once() {
    let (mut state, avatar, minion) = altar_realm();
    strike_avatar(&mut state, avatar);
    assert_eq!(state.phase, Phase::Main, "the blow waits for the offer");
    let offered = actions(&state, 0);
    assert!(offered.contains(&Action::ChooseEntity { entity_id: Some(minion) }));
    assert!(offered.contains(&Action::ChooseEntity { entity_id: None }));
    assert!(actions(&state, 1).is_empty());
    act(&mut state, 0, Action::ChooseEntity { entity_id: Some(minion) });
    assert!(state.unit_index(minion).is_none(), "sacrifice must settle in the same submission");
    assert_eq!(state.phase, Phase::Main);
    assert_eq!(state.winner, None, "you do not lose the game");
    assert!(!alive(&state, minion), "the minion was sacrificed");
    assert!(unit(&state, avatar).deaths_door, "the Avatar is still at Death's Door");

    // Once per game: the next blow ends it, with a fresh minion on the Altar.
    let again = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    strike_avatar(&mut state, avatar);
    assert!(actions(&state, 0).is_empty(), "the Altar is spent, nothing to offer ({again})");
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}

#[test]
fn altar_of_malachai_declined_lets_the_blow_land() {
    let (mut state, avatar, minion) = altar_realm();
    strike_avatar(&mut state, avatar);
    act(&mut state, 0, Action::ChooseEntity { entity_id: None });
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
    assert!(alive(&state, minion));
}

#[test]
fn altar_of_malachai_needs_a_minion_atop_it_that_you_control() {
    let mut state = realm(0);
    state.sites[5] = Some(Site::played(card("Altar of Malachai"), 0, 5));
    let avatar = on_the_brink(&mut state, 0);
    put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 5, Region::Surface);
    put(&mut state, "Foot Soldier", 0, 5, Region::Underground);
    strike_avatar(&mut state, avatar);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)), "no minion of yours atop the Altar");
}

#[test]
fn altar_of_malachai_belongs_to_its_controller_and_a_silenced_one_does_nothing() {
    let (mut state, _, _) = altar_realm();
    let enemy = on_the_brink(&mut state, 1);
    put(&mut state, "Foot Soldier", 1, 5, Region::Surface);
    let ctx = EffectCtx {
        source_card: card("Remote Desert"), source_unit: None, controller: 0, sq: 6,
        region: Region::Surface, target_unit: Some(enemy), target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(enemy, 2)]);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(0)), "the opponent has no Altar of their own");

    let (mut state, avatar, _) = altar_realm();
    state.sites[5].as_mut().unwrap().silenced = true;
    strike_avatar(&mut state, avatar);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}

// --- Koschei's Egg ---

fn cast_egg_on_avatar(state: &mut GameState, player: u8) -> u16 {
    state.players[usize::from(player)].hand.insert(0, card("Koschei's Egg"));
    set_mana(state, player, 20);
    let avatar = state.players[usize::from(player)].avatar_unit_id;
    act(state, player, Action::CastCarriedArtifact { hand_idx: 0, unit_id: avatar });
    state.artifacts.iter().find(|a| a.card == card("Koschei's Egg")).expect("the Egg entered").id
}

fn on_death_s_door(state: &mut GameState, player: u8) -> u16 {
    let id = state.players[usize::from(player)].avatar_unit_id;
    let avatar = unit_mut(state, id);
    avatar.life = 0;
    avatar.deaths_door = true;
    avatar.door_turn = 0;
    id
}

fn draw_if_asked(state: &mut GameState) {
    let player = state.active_player;
    if let Some(draw) = actions(state, player).into_iter().find(|a| matches!(a, Action::DrawChoice { .. })) {
        act(state, player, draw);
    }
}

/// End the active player's turn and the other player's, then start the first player's next turn.
fn end_turn_pair(state: &mut GameState) {
    let me = state.active_player;
    act(state, me, Action::EndTurn);
    if state.phase == Phase::Over {
        return;
    }
    draw_if_asked(state);
    let opponent = state.active_player;
    act(state, opponent, Action::EndTurn);
    if state.phase != Phase::Over {
        draw_if_asked(state);
    }
}

#[test]
fn koschei_s_egg_makes_its_avatar_bearer_immune_to_death_blows() {
    let mut state = realm(0);
    let egg = cast_egg_on_avatar(&mut state, 0);
    assert_eq!(state.artifacts.iter().find(|a| a.id == egg).unwrap().carried_by, Some(state.players[0].avatar_unit_id));
    let avatar = on_death_s_door(&mut state, 0);
    strike_avatar_from(&mut state, avatar, 1);
    assert_eq!((state.phase, state.winner), (Phase::Main, None), "the death blow does not end the game");
    let control = on_death_s_door(&mut state, 1);
    strike_avatar_from(&mut state, control, 0);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(0)), "the opponent has no Egg");
}

fn strike_avatar_from(state: &mut GameState, id: u16, attacker: u8) {
    let ctx = EffectCtx {
        source_card: card("Remote Desert"), source_unit: None, controller: attacker, sq: 6,
        region: Region::Surface, target_unit: Some(id), target_sq: None,
    };
    deal_damage_from_effect(state, &ctx, [(id, 2)]);
}

#[test]
fn koschei_s_egg_owner_loses_after_three_of_their_own_turns() {
    let mut state = realm(0);
    cast_egg_on_avatar(&mut state, 0);
    end_turn_pair(&mut state);
    end_turn_pair(&mut state);
    assert_eq!(state.phase, Phase::Main, "two of their turns, and the opponent's turns do not count");
    assert_eq!(state.active_player, 0);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)), "the third turn ends and the Egg's owner loses");
}

#[test]
fn koschei_s_egg_owner_loses_when_it_leaves_the_realm() {
    let mut state = realm(0);
    let egg = cast_egg_on_avatar(&mut state, 0);
    assert!(sorcery_engine::catalog::minion_conditions::banish_artifact_id(&mut state, egg));
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}

#[test]
fn koschei_s_egg_without_an_avatar_bearer_hides_no_soul() {
    let mut state = realm(0);
    let minion = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    state.players[0].hand.insert(0, card("Koschei's Egg"));
    set_mana(&mut state, 0, 20);
    act(&mut state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: minion });
    let avatar = on_death_s_door(&mut state, 0);
    strike_avatar_from(&mut state, avatar, 1);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)), "no soul in the Egg, so no immunity");
}

// --- False Idol ---

fn spells_in_hand(state: &GameState, player: u8) -> usize {
    state.players[usize::from(player)].hand.iter().filter(|c| c.def().card_type != sorcery_engine::cards::CardType::Site).count()
}

fn step(state: &mut GameState, player: u8, id: u16, sq: u8) {
    act(state, player, Action::MoveUnit { unit_id: id, dest: Loc { sq, region: Region::Surface } });
    assert!(unit(state, id).tapped, "moving taps the minion");
}

#[test]
fn false_idol_draws_the_tapping_minions_opponent_a_spell() {
    let mut state = realm(0);
    put_artifact(&mut state, "False Idol", 0, 7, Region::Surface);
    let nearby = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let adjacent = put(&mut state, "Foot Soldier", 0, 12, Region::Surface);
    let far = put(&mut state, "Foot Soldier", 0, 19, Region::Surface);
    let (mine, theirs) = (spells_in_hand(&state, 0), spells_in_hand(&state, 1));
    // The first look is taken when the Idol is already in the realm.
    act(&mut state, 0, Action::EndTurn);
    draw_if_asked(&mut state);
    act(&mut state, 1, Action::EndTurn);
    draw_if_asked(&mut state);
    let (mine, theirs) = (spells_in_hand(&state, 0).max(mine), spells_in_hand(&state, 1).max(theirs));
    step(&mut state, 0, far, 18);
    assert_eq!(spells_in_hand(&state, 1), theirs, "a far minion tapping does nothing");
    step(&mut state, 0, nearby, 8);
    assert_eq!(spells_in_hand(&state, 1), theirs + 1, "a nearby minion tapping draws its opponent a spell");
    assert_eq!(spells_in_hand(&state, 0), mine, "the tapping player does not draw");
    step(&mut state, 0, adjacent, 13);
    assert_eq!(spells_in_hand(&state, 1), theirs + 2, "an adjacent minion counts as nearby, one draw per tap");
}

#[test]
fn false_idol_looks_where_the_minion_was_when_it_tapped_to_move() {
    let mut state = realm(0);
    put_artifact(&mut state, "False Idol", 0, 7, Region::Surface);
    let leaving = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    let arriving = put(&mut state, "Foot Soldier", 0, 14, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    draw_if_asked(&mut state);
    act(&mut state, 1, Action::EndTurn);
    draw_if_asked(&mut state);
    let theirs = spells_in_hand(&state, 1);
    step(&mut state, 0, arriving, 13);
    assert_eq!(spells_in_hand(&state, 1), theirs, "it tapped 2 columns away, then moved nearby");
    step(&mut state, 0, leaving, 9);
    assert_eq!(spells_in_hand(&state, 1), theirs + 1, "it tapped nearby, then left");
}

#[test]
fn false_idol_sees_the_tap_of_a_minion_that_dies_attacking() {
    for defended in [false, true] {
        let mut state = realm(0);
        put_artifact(&mut state, "False Idol", 0, 7, Region::Surface);
        let attacker = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
        // It attacks the Giant, or a site the Giant defends.
        let giant = put(&mut state, "Siege Giant", 1, if defended { 13 } else { 8 }, Region::Surface);
        act(&mut state, 0, Action::EndTurn);
        draw_if_asked(&mut state);
        act(&mut state, 1, Action::EndTurn);
        draw_if_asked(&mut state);
        state.sites[8].as_mut().unwrap().controller = 1;
        let (mine, theirs) = (spells_in_hand(&state, 0), spells_in_hand(&state, 1));
        let target = if defended { sorcery_engine::engine::AttackTarget::Site } else { sorcery_engine::engine::AttackTarget::Unit(giant) };
        act(&mut state, 0, Action::MoveUnit { unit_id: attacker, dest: Loc { sq: 8, region: Region::Surface } });
        act(&mut state, 0, Action::ChooseMoveAttack { attacker_id: attacker, target: Some(target) });
        let mut extra = 0;
        while state.has_pending_response() {
            let options = actions(&state, 1);
            let defend = options.iter().copied().filter(|a| matches!(a, Action::Defend { units } if (*units != 0) == defended)).next();
            act(&mut state, 1, defend.expect("only the defence is left to choose"));
            extra += u8::from(defended);
        }
        assert_eq!(extra, u8::from(defended));
        assert!(state.unit_index(attacker).is_none(), "the Giant kills it");
        assert_eq!(spells_in_hand(&state, 1), theirs + 1, "the attacker tapped nearby");
        assert_eq!(spells_in_hand(&state, 0), mine + usize::from(extra), "so did the defender");
    }
}

#[test]
fn false_idol_ignores_minions_that_enter_tapped_and_draws_for_either_side() {
    let mut state = realm(0);
    put_artifact(&mut state, "False Idol", 1, 7, Region::Surface);
    let veteran = put(&mut state, "Foot Soldier", 0, 6, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    draw_if_asked(&mut state);
    act(&mut state, 1, Action::EndTurn);
    draw_if_asked(&mut state);
    let (mine, theirs) = (spells_in_hand(&state, 0), spells_in_hand(&state, 1));
    // A minion that arrives already tapped did not go from untapped to tapped.
    let arrival = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    unit_mut(&mut state, arrival).tapped = true;
    step(&mut state, 0, veteran, 7);
    assert_eq!(spells_in_hand(&state, 1), theirs + 1, "only the minion that tapped counts; the Idol's controller does not matter");
    assert_eq!(spells_in_hand(&state, 0), mine);
}

// --- Undertaker Engine ---

fn pick(id: Option<u16>) -> Action {
    Action::ChooseEntity { entity_id: id }
}

fn put_engine(state: &mut GameState, owner: u8, sq: u8) -> u16 {
    let id = put(state, "Foot Soldier", owner, sq, Region::Surface);
    unit_mut(state, id).card = card("Undertaker Engine");
    id
}

#[test]
fn undertaker_engine_is_cast_as_a_minion_automaton() {
    let mut state = realm(0);
    state.players[0].hand.push(card("Undertaker Engine"));
    act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface });
    let engine = state.units.iter().find(|u| u.card == card("Undertaker Engine")).expect("an automaton is a minion");
    assert_eq!((engine.sq, engine.controller, engine.is_avatar), (7, 0, false));
    assert!(state.artifacts.is_empty());
}

#[test]
fn undertaker_engine_burrows_and_unburrows_any_combination_at_its_site() {
    let mut state = realm(0);
    let engine = put_engine(&mut state, 0, 7);
    let mine = put(&mut state, "Cave Trolls", 0, 7, Region::Surface);
    let enemy = put(&mut state, "Cave Trolls", 1, 7, Region::Underground);
    let whip = put_artifact(&mut state, "Bull Whip", 1, 7, Region::Surface);
    let sunk_whip = put_artifact(&mut state, "Bull Whip", 0, 7, Region::Underground);
    let elsewhere = put(&mut state, "Foot Soldier", 0, 8, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    let offered = actions(&state, 0);
    for id in [engine, mine, enemy, whip, sunk_whip] {
        assert!(offered.contains(&pick(Some(id))), "{id} {offered:?}");
    }
    assert!(!offered.contains(&pick(Some(elsewhere))), "only things at this site");
    assert!(offered.contains(&pick(None)) && actions(&state, 1).is_empty());
    act(&mut state, 0, pick(Some(mine)));
    assert_eq!(unit(&state, mine).region, Region::Underground, "burrowed");
    assert!(!actions(&state, 0).contains(&pick(Some(mine))), "each is moved at most once");
    act(&mut state, 0, pick(Some(enemy)));
    assert_eq!(unit(&state, enemy).region, Region::Surface, "unburrowed, an enemy minion too");
    act(&mut state, 0, pick(Some(whip)));
    assert_eq!(state.artifacts.iter().find(|a| a.id == whip).unwrap().region, Region::Underground, "artifacts burrow");
    act(&mut state, 0, pick(Some(sunk_whip)));
    assert_eq!(state.artifacts.iter().find(|a| a.id == sunk_whip).unwrap().region, Region::Surface, "and unburrow");
    assert_eq!(unit(&state, mine).region, Region::Underground, "a minion with Burrowing stays burrowed");
    act(&mut state, 0, pick(Some(engine)));
    assert!(!alive(&state, engine), "burrowing forces a minion without Burrowing underground, where it cannot survive");
    assert_eq!(unit(&state, elsewhere).region, Region::Surface);
    assert_eq!(state.active_player, 1, "the turn ended");
}

#[test]
fn undertaker_engine_acts_only_at_the_end_of_its_controllers_turn_and_never_on_water() {
    let mut state = realm(0);
    put_engine(&mut state, 1, 7);
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    assert!(actions(&state, 1).iter().all(|a| !matches!(a, Action::ChooseEntity { .. })), "not the opponent's end of turn");
    assert_eq!(unit(&state, soldier).region, Region::Surface);

    let mut state = realm(0);
    put_engine(&mut state, 0, 0);
    let swimmer = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.active_player, 1, "a water site has no underground, so nothing to offer");
    assert_eq!(unit(&state, swimmer).region, Region::Surface);
}

#[test]
fn a_treasure_that_undertaker_engine_surfaces_draws_before_the_next_end_of_turn_choice() {
    let mut state = realm(0);
    let engine = put_engine(&mut state, 0, 7);
    let miner = put(&mut state, "Cave Trolls", 0, 7, Region::Underground);
    let treasure = put_artifact(&mut state, "Buried Treasure", 0, 7, Region::Underground);
    state.artifacts.iter_mut().find(|a| a.id == treasure).unwrap().carried_by = Some(miner);
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 12, Region::Surface);
    let whip = put_artifact(&mut state, "Bull Whip", 1, 18, Region::Surface);
    let hand = state.players[0].hand.len();
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 0, Action::OrderEndTrigger { source_id: engine });
    act(&mut state, 0, pick(Some(engine)));
    act(&mut state, 0, pick(Some(miner)));
    for _ in 0..10 {
        if state.active_player == 1 {
            break;
        }
        let player = if actions(&state, 0).is_empty() { 1 } else { 0 };
        let choice = *actions(&state, player).first().expect("someone can act");
        act(&mut state, player, choice);
    }
    assert_eq!(state.active_player, 1, "the turn ended");
    assert_eq!(state.players[0].hand.len(), hand + 2);
    assert!([13, 17].contains(&state.artifacts.iter().find(|a| a.id == whip).unwrap().sq), "the Rock pulled the Whip");
}

// --- Dwarven Forge ---

fn cast_artifact_at(state: &GameState, player: u8, sq: u8) -> Option<Action> {
    actions(state, player).into_iter().find(|a| {
        matches!(*a, Action::CastArtifact { hand_idx: 0, sq: at, region: Region::Surface } if at == sq)
    })
}

#[test]
fn dwarven_forge_lets_either_player_conjure_weapons_and_armor_there_for_one_less() {
    let mut state = realm(0);
    state.sites[14] = Some(Site::played(card("Dwarven Forge"), 1, 14));
    state.players[0].hand.insert(0, card("Poisonous Dagger"));
    set_mana(&mut state, 0, 2);
    assert!(cast_artifact_at(&state, 0, 13).is_some(), "own sites are always offered");
    let cast = cast_artifact_at(&state, 0, 14).expect("the opponent's Forge is offered");
    act(&mut state, 0, cast);
    assert_eq!(state.available_mana(0), 1, "the Dagger costs 2 minus 1");
    let dagger = state.artifacts.iter().find(|a| a.card == card("Poisonous Dagger")).expect("it entered");
    assert_eq!((dagger.sq, dagger.region), (14, Region::Surface));
}

#[test]
fn dwarven_forge_discounts_the_owner_too_and_only_for_weapons_and_armor() {
    let mut state = realm(0);
    state.sites[3] = Some(Site::played(card("Dwarven Forge"), 0, 3));
    state.players[0].hand.insert(0, card("Poisonous Dagger"));
    set_mana(&mut state, 0, 1);
    assert!(cast_artifact_at(&state, 0, 4).is_none(), "two mana are needed elsewhere");
    let cast = cast_artifact_at(&state, 0, 3).expect("one mana pays for the discounted Dagger");
    act(&mut state, 0, cast);
    assert_eq!(state.available_mana(0), 0);

    let mut state = realm(0);
    state.sites[14] = Some(Site::played(card("Dwarven Forge"), 1, 14));
    state.players[0].hand.insert(0, card("Rolling Boulder"));
    assert!(cast_artifact_at(&state, 0, 14).is_none(), "other artifacts are not offered at an enemy Forge");
    state.sites[14] = Some(Site::played(card("Valley"), 1, 14));
    state.players[0].hand[0] = card("Poisonous Dagger");
    assert!(cast_artifact_at(&state, 0, 14).is_none(), "an ordinary enemy site is not offered");
}

#[test]
fn a_rubble_dwarven_forge_has_no_effect() {
    let mut state = realm(0);
    state.sites[14] = Some(Site::played(card("Dwarven Forge"), 1, 14));
    state.sites[14].as_mut().unwrap().is_rubble = true;
    state.players[0].hand.insert(0, card("Poisonous Dagger"));
    assert!(cast_artifact_at(&state, 0, 14).is_none());
}

// --- Baldassare's Travels: Pirates, Sindbad, Krampus Crew ---

fn treasures_at(state: &GameState, sq: u8) -> usize {
    state.artifacts.iter().filter(|a| a.card == card("Treasure") && a.sq == sq && a.region == Region::Surface).count()
}

fn cast_from_hand(state: &mut GameState, name: &str, sq: u8) {
    state.players[0].hand.insert(0, card(name));
    act(state, 0, Action::CastMinion { hand_idx: 0, sq, region: Region::Surface });
}

#[test]
fn pirates_conjure_a_treasure_atop_the_only_enemy_site() {
    let mut state = realm(0);
    cast_from_hand(&mut state, "Pirates", 0);
    assert_eq!(treasures_at(&state, 14), 1, "the enemy owns only square 14");
    assert_eq!(state.artifacts.len(), 1);
}

#[test]
fn pirates_let_their_controller_choose_among_enemy_sites() {
    let mut state = realm(0);
    state.sites[13].as_mut().unwrap().controller = 1;
    cast_from_hand(&mut state, "Pirates", 0);
    assert!(state.artifacts.is_empty(), "nothing is conjured before the choice");
    let mut offers = actions(&state, 0).into_iter().filter(|a| matches!(a, Action::ChooseSquare { .. })).collect::<Vec<_>>();
    offers.sort_by_key(|a| format!("{a:?}"));
    assert_eq!(offers, [pick_square(13), pick_square(14)]);
    assert!(actions(&state, 1).iter().all(|a| !matches!(a, Action::ChooseSquare { .. })), "only the controller chooses");
    act(&mut state, 0, pick_square(13));
    assert_eq!((treasures_at(&state, 13), treasures_at(&state, 14)), (1, 0));
}

#[test]
fn pirates_without_an_enemy_site_conjure_nothing() {
    let mut state = realm(0);
    state.sites[14].as_mut().unwrap().controller = 0;
    cast_from_hand(&mut state, "Pirates", 0);
    assert!(state.artifacts.is_empty());
}

fn fire_realm() -> GameState {
    let mut state = realm(0);
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Arid Desert"), 0, sq as u8));
    }
    state
}

#[test]
fn sindbad_conjures_five_treasures_only_when_summoned_again() {
    let mut state = fire_realm();
    cast_from_hand(&mut state, "Sindbad", 0);
    assert!(state.artifacts.is_empty(), "the first summoning conjures nothing");
    let first = state.units.iter().find(|u| u.card == card("Sindbad")).unwrap().id;
    kill(&mut state, first);
    set_mana(&mut state, 0, 20);
    cast_from_hand(&mut state, "Sindbad", 1);
    assert_eq!(treasures_at(&state, 1), 5, "five Treasure tokens where he entered");
}

#[test]
fn sindbad_escapes_to_the_spellbook_instead_of_the_cemetery() {
    let mut state = fire_realm();
    cast_from_hand(&mut state, "Sindbad", 0);
    let id = state.units.iter().find(|u| u.card == card("Sindbad")).unwrap().id;
    let before = state.players[0].spellbook.len();
    kill(&mut state, id);
    assert!(!alive(&state, id));
    assert!(!state.players[0].cemetery.contains(&card("Sindbad")));
    assert_eq!(state.players[0].spellbook.len(), before + 1);
    assert!(state.players[0].spellbook.contains(&card("Sindbad")), "shuffled into the owner's spellbook");
}

fn carried_treasures(state: &mut GameState, count: usize) -> Vec<u16> {
    let avatar = state.players[0].avatar_unit_id;
    for _ in 0..count {
        conjure_artifact_for(state, "Treasure", 0, 0, Region::Surface, Some(avatar));
    }
    state.artifacts.iter().filter(|a| a.card == card("Treasure")).map(|a| a.id).collect()
}

#[test]
fn krampus_crew_saves_two_mana_for_each_carried_treasure_sacrificed() {
    let mut state = realm(0);
    state.players[0].hand.insert(0, card("Krampus Crew"));
    let cast = Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface };
    set_mana(&mut state, 0, 7);
    assert!(!actions(&state, 0).contains(&cast), "eight mana are needed with no sacrifice");
    let treasures = carried_treasures(&mut state, 2);
    set_mana(&mut state, 0, 3);
    assert!(!actions(&state, 0).contains(&cast), "two treasures save four, leaving four");
    set_mana(&mut state, 0, 4);
    assert!(actions(&state, 0).contains(&cast));
    act(&mut state, 0, cast);
    for id in treasures {
        act(&mut state, 0, Action::ChooseArtifact { artifact_id: Some(id) });
    }
    assert!(state.units.iter().any(|u| u.card == card("Krampus Crew")));
    assert!(state.artifacts.is_empty(), "both Treasures were sacrificed");
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn krampus_crew_cannot_sacrifice_uncarried_treasures() {
    let mut state = realm(0);
    conjure_artifact_for(&mut state, "Treasure", 0, 0, Region::Surface, None);
    conjure_artifact_for(&mut state, "Treasure", 0, 0, Region::Surface, None);
    state.players[0].hand.insert(0, card("Krampus Crew"));
    set_mana(&mut state, 0, 4);
    let cast = Action::CastMinion { hand_idx: 0, sq: 2, region: Region::Surface };
    assert!(!actions(&state, 0).contains(&cast), "nobody controls a Treasure lying on the ground");
}

// --- Buried Treasure and Sunken Treasure ---

fn cast_treasure(state: &mut GameState, name: &str) {
    state.players[0].hand.insert(0, card(name));
    let casts: Vec<Action> =
        actions(state, 0).into_iter().filter(|a| matches!(a, Action::CastArtifact { hand_idx: 0, .. })).collect();
    assert_eq!(casts.len(), 1, "one offer stands for the opponent's choice of site: {casts:?}");
    act(state, 0, casts[0]);
}

fn site_offers(state: &GameState, player: u8) -> Vec<u8> {
    let mut sqs: Vec<u8> = actions(state, player)
        .into_iter()
        .filter_map(|a| match a {
            Action::ChooseSquare { sq: Some(sq) } => Some(sq),
            _ => None,
        })
        .collect();
    sqs.sort_unstable();
    sqs
}

#[test]
fn buried_treasure_lies_under_an_allied_land_site_the_opponent_chooses() {
    let mut state = realm(0);
    cast_treasure(&mut state, "Buried Treasure");
    assert!(site_offers(&state, 0).is_empty(), "the caster does not choose");
    let offers = site_offers(&state, 1);
    assert!(!offers.is_empty() && offers.iter().all(|&sq| sq % 4 >= 2 && sq != 14), "allied land sites only: {offers:?}");
    act(&mut state, 1, pick_square(7));
    let treasure = artifact_named(&state, "Buried Treasure").expect("it entered");
    assert_eq!((treasure.sq, treasure.region, treasure.carried_by), (7, Region::Underground, None));
}

#[test]
fn sunken_treasure_lies_under_an_allied_water_site_the_opponent_chooses() {
    let mut state = realm(0);
    cast_treasure(&mut state, "Sunken Treasure");
    let offers = site_offers(&state, 1);
    assert!(!offers.is_empty() && offers.iter().all(|&sq| sq % 4 < 2), "allied water sites only: {offers:?}");
    act(&mut state, 1, pick_square(4));
    let treasure = artifact_named(&state, "Sunken Treasure").expect("it entered");
    assert_eq!((treasure.sq, treasure.region), (4, Region::Underwater));
}

#[test]
fn a_treasure_with_one_allied_site_of_its_kind_needs_no_choice() {
    let mut state = realm(0);
    for sq in 0..20 {
        if sq != 6 {
            state.sites[sq].as_mut().unwrap().controller = 1;
        }
    }
    state.sites[6] = Some(Site::played(card("Valley"), 0, 6));
    set_mana(&mut state, 0, 20);
    cast_treasure(&mut state, "Buried Treasure");
    let treasure = artifact_named(&state, "Buried Treasure").expect("it entered");
    assert_eq!((treasure.sq, treasure.region), (6, Region::Underground));
    assert!(site_offers(&state, 1).is_empty());
}

fn pick_up_and_surface(state: &mut GameState, name: &str, sq: u8, region: Region) -> (u16, u16) {
    let swimmer = if region == Region::Underwater { "Coral-Reef Kelpie" } else { "Cave Trolls" };
    let carrier = put(state, swimmer, 0, sq, region);
    let treasure = put_artifact(state, name, 0, sq, region);
    let pick = Action::PickUp { unit_id: carrier, artifact_id: treasure };
    assert!(actions(state, 0).contains(&pick), "the carrier can pick up the Treasure");
    act(state, 0, pick);
    (carrier, treasure)
}

#[test]
fn buried_treasure_carried_to_the_surface_is_sacrificed_and_draws_two_cards() {
    let mut state = realm(0);
    let (carrier, treasure) = pick_up_and_surface(&mut state, "Buried Treasure", 7, Region::Underground);
    assert!(state.artifacts.iter().any(|a| a.id == treasure), "carrying it underground resolves nothing");
    let hand = state.players[0].hand.len();
    act(&mut state, 0, Action::MoveUnit { unit_id: carrier, dest: Loc { sq: 7, region: Region::Surface } });
    assert!(!state.artifacts.iter().any(|a| a.id == treasure), "sacrificed");
    assert!(state.players[0].cemetery.contains(&card("Buried Treasure")));
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 0 });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), hand + 2);
}

#[test]
fn sunken_treasure_carried_to_the_surface_lets_its_controller_split_the_two_draws() {
    let mut state = realm(0);
    let (carrier, treasure) = pick_up_and_surface(&mut state, "Sunken Treasure", 4, Region::Underwater);
    let hand = state.players[0].hand.len();
    let atlas = state.players[0].atlas.len();
    act(&mut state, 0, Action::MoveUnit { unit_id: carrier, dest: Loc { sq: 4, region: Region::Surface } });
    assert!(!state.artifacts.iter().any(|a| a.id == treasure));
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 1 });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    assert_eq!(state.players[0].hand.len(), hand + 2);
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
}

#[test]
fn buried_treasure_resolves_before_the_attack_of_the_move_that_carried_it_up() {
    use sorcery_engine::engine::AttackTarget;
    let mut state = realm(0);
    let (carrier, treasure) = pick_up_and_surface(&mut state, "Buried Treasure", 7, Region::Underground);
    let victim = put(&mut state, "Foot Soldier", 1, 7, Region::Surface);
    act(&mut state, 0, Action::MoveAndAttack {
        attacker_id: carrier,
        dest: Loc { sq: 7, region: Region::Surface },
        target: AttackTarget::Unit(victim),
    });
    assert!(!state.artifacts.iter().any(|a| a.id == treasure), "sacrificed on reaching the surface");
    let asked: Vec<Action> = actions(&state, 0);
    assert!(
        asked.iter().any(|a| matches!(a, Action::DeclareDrawSplit { .. })),
        "the draw is declared before the attack goes ahead: {asked:?}"
    );
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 0 });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    act(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    settle(&mut state);
    assert!(unit(&state, carrier).tapped, "the attack then went ahead");
}

#[test]
fn battlefield_cannot_conjure_an_opponents_protected_armor() {
    let mut state = realm(0);
    for (sq, name) in [(16, "Wormelow Tump"), (17, "Valley"), (18, "Valley")] {
        state.sites[sq] = Some(Site::played(card(name), 1, sq as u8));
    }
    state.players[1].cemetery.push(card("Seven-League Boots"));
    play_battlefield(&mut state, 5);
    assert!(state.artifacts.is_empty());
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Seven-League Boots")]);
    assert!(!actions(&state, 0).contains(&cemetery_pick(1, 0)));
}

#[test]
fn both_broken_artifact_effects_require_one_access_payment_and_allow_declining() {
    for fiend in [false, true] {
        for pay in [true, false] {
            let mut state = realm(0);
            state.sites[19] = Some(Site::played(card("Bureau of Occult Control"), 1, 19));
            state.sites[2] = Some(Site::played(card("Active Volcano"), 0, 2));
            state.players[0].cemetery.push(card("Bull Whip"));
            state.players[1].cemetery.push(card("Seven-League Boots"));
            if fiend {
                cast_from_hand(&mut state, "Scavenging Fiend", 7);
            } else {
                play_battlefield(&mut state, 5);
            }
            let before = state.available_mana(0);
            let offers = actions(&state, 0);
            for accept in [false, true] {
                assert!(offers.contains(&Action::ChoosePayment { pay: accept }), "{fiend} {offers:?}");
            }
            assert!(!offers.contains(&cemetery_pick(1, 0)));
            act(&mut state, 0, Action::ChoosePayment { pay });
            if pay {
                assert!(actions(&state, 0).contains(&cemetery_pick(0, 0)));
                act(&mut state, 0, cemetery_pick(1, 0));
                let item = &state.artifacts[0];
                assert_eq!((item.owner, item.controller, item.sq), (1, 0, if fiend { 7 } else { 5 }));
            }
            assert_eq!(state.available_mana(0), before - if pay { 2 } else { 0 });
            assert_eq!(state.players[1].cemetery.len(), usize::from(!pay));
            assert_eq!(state.players[0].cemetery.len(), 1);
            assert_eq!(state.artifacts.len(), usize::from(pay));
        }
    }
}

#[test]
fn battlefield_charges_for_its_last_remaining_choice_and_never_overdraws_mana() {
    for budget in [1, 2] {
        let mut state = realm(0);
        state.sites[19] = Some(Site::played(card("Bureau of Occult Control"), 1, 19));
        state.players[0].cemetery.push(card("Bull Whip"));
        set_mana(&mut state, 0, budget);
        play_battlefield(&mut state, 5);
        assert!(state.artifacts.is_empty());
        let offers = actions(&state, 0);
        assert_eq!(offers.contains(&Action::ChoosePayment { pay: true }), budget == 2);
        if budget == 2 {
            act(&mut state, 0, Action::ChoosePayment { pay: true });
            assert_eq!(state.artifacts[0].card, card("Bull Whip"));
            assert_eq!(state.available_mana(0), 0);
        } else {
            assert_eq!(state.players[0].cemetery.as_slice(), &[card("Bull Whip")]);
        }
    }
}

#[test]
fn a_minion_banished_by_the_void_drops_what_it_carries() {
    // It walks onto The Void, or its site leaves.
    for walks in [true, false] {
        let mut state = full_realm();
        let steed = put(&mut state, "War Horse", 0, 6, Region::Surface);
        let hounds = put(&mut state, "Hounds of Ondaros", 0, 6, Region::Surface);
        unit_mut(&mut state, hounds).carried_by = Some(steed);
        let lance = put_artifact(&mut state, "Lance", 0, 6, Region::Surface);
        state.artifacts.iter_mut().for_each(|item| item.carried_by = Some(steed));
        let at = if walks {
            state.sites[7] = Some(Site::played(card("The Void"), 0, 7));
            let dest = Loc { sq: 7, region: Region::Surface };
            act(&mut state, 0, Action::MoveUnit { unit_id: steed, dest });
            dest
        } else {
            state.sites[6] = None;
            state.units.iter_mut().filter(|unit| unit.sq == 6).for_each(|unit| unit.region = Region::Void);
            state.artifacts.iter_mut().for_each(|item| item.region = Region::Void);
            settle(&mut state);
            Loc { sq: 6, region: Region::Void }
        };
        assert_eq!(state.players[0].banished.as_slice(), [card("War Horse")], "{walks}");
        let lance = state.artifacts.iter().find(|item| item.id == lance).expect("it drops");
        assert_eq!((lance.sq, lance.region, lance.carried_by), (at.sq, at.region, None));
        let hounds = unit(&state, hounds);
        assert_eq!((hounds.sq, hounds.region, hounds.carried_by), (at.sq, at.region, None));
    }
}
