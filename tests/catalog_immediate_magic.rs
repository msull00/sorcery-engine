use sorcery_engine::actions::expand_actions_without_hooks;
use sorcery_engine::cards::{Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CardinalDirection, DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn realm(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Elementalist").unwrap(),
        spellbook: vec![card_by_name("Zap!").unwrap(); 10],
        atlas: vec![card_by_name("Valley").unwrap(); 10],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name(spell).unwrap());
    state.gain_mana(0, 15);
    let pond = card_by_name("Pond").unwrap();
    let obs = card_by_name("Observatory").unwrap();
    let vol = card_by_name("Active Volcano").unwrap();
    let valley = card_by_name("Valley").unwrap();
    for (square, slot) in state.sites.iter_mut().enumerate() {
        let card = match square {
            0..=3 => pond,
            4..=6 => obs,
            7..=9 => vol,
            _ => valley,
        };
        *slot = Some(Site::played(card, 0, square as u8));
    }
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].sq = 0;
    let av1 = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[av1].sq = 19;
    state
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(
        state,
        player,
        action,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
}

fn cast(state: &mut GameState, target_sq: Option<u8>, target_unit: Option<u16>) {
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq,
        target_unit,
    };
    assert!(
        expand_actions_without_hooks(state, 0).contains(&action),
        "expected CastMagic({target_sq:?}, {target_unit:?}) to be legal"
    );
    apply(state, 0, action).unwrap();
}

fn cast_unit(state: &mut GameState, target_unit: u16) {
    let sq = state.units[state.unit_index(target_unit).unwrap()].sq;
    cast(state, Some(sq), Some(target_unit));
}

fn spawn_minion(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    summon_token_at(state, name, owner, sq, region).unwrap()
}

fn spawn_artifact(
    state: &mut GameState,
    name: &str,
    owner: u8,
    sq: u8,
    carried_by: Option<u16>,
) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card_by_name(name).unwrap(),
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

fn end_turn(state: &mut GameState) {
    apply(state, 0, Action::EndTurn).unwrap();
}

#[test]
fn consecrate_wards_site_and_transforms_into_consecrated_ground() {
    let mut state = realm("Consecrate");
    state.players[0]
        .collection
        .push(card_by_name("Consecrated Ground").unwrap());
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 6, Region::Surface).unwrap();
    state.sites[6] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 6));
    cast_unit(&mut state, ally);
    let form = card_by_name("Consecrated Ground").unwrap();
    let choose = Action::ChooseCard { card: Some(form) };
    let decline = Action::ChooseCard { card: None };
    assert_eq!(state.pending_choice_source(0, choose), card_by_name("Consecrate"));
    assert_eq!(state.pending_choice_source(1, choose), None);
    assert_eq!(state.sites[6].unwrap().card, card_by_name("Valley").unwrap());
    let mut skipped = state.clone();
    apply(&mut skipped, 0, decline).unwrap();
    assert_eq!(skipped.players[0].collection.as_slice(), [form]);
    assert_eq!(skipped.sites[6].unwrap().card, card_by_name("Valley").unwrap());
    assert!(skipped.players[1].banished.is_empty());
    assert!(apply(&mut state, 0, Action::ChooseCard { card: card_by_name("Pond") }).is_err());
    apply(&mut state, 0, choose).unwrap();
    assert_eq!(state.sites[6].unwrap().owner, 0);
    assert_eq!(state.players[1].banished.as_slice(), [card_by_name("Valley").unwrap()]);
    assert!(state.players[0].collection.is_empty());
    let site = state.sites[6].unwrap();
    assert!(site.ward);
    assert_eq!(site.card.def().name, "Consecrated Ground");
    assert_eq!(site.controller, 1);
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn critical_strike_doubles_and_stacks_multiplicatively() {
    let mut state = realm("Critical Strike");
    state.players[0]
        .hand
        .push(card_by_name("Critical Strike").unwrap());
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    cast(&mut state, None, None);
    cast(&mut state, None, None);
    sorcery_engine::engine::strike_unit(&mut state, ally, enemy);
    let idx = state.unit_index(enemy).unwrap();
    assert_eq!(state.units[idx].damage, 4);

    let enemy2 = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    sorcery_engine::engine::strike_unit(&mut state, ally, enemy2);
    let idx2 = state.unit_index(enemy2).unwrap();
    assert_eq!(state.units[idx2].damage, 1);
}

#[test]
fn critical_strike_doubles_a_strike_in_a_fight() {
    let mut state = realm("Critical Strike");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let index = state.unit_index(ally).unwrap();
    state.units[index].entered_turn = 0;
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    cast(&mut state, None, None);
    apply(&mut state, 0, Action::AttackUnit { attacker_id: ally, target_id: enemy }).unwrap();
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].damage, 2);
}

#[test]
fn gift_of_the_raven_heals_from_a_strike_in_a_fight_once() {
    let mut state = realm("Gift of the Raven");
    let ally = spawn_minion(&mut state, "Bosk Troll", 0, 1, Region::Surface);
    let index = state.unit_index(ally).unwrap();
    state.units[index].entered_turn = 0;
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].life = 10;
    cast(&mut state, None, Some(ally));
    apply(&mut state, 0, Action::AttackUnit { attacker_id: ally, target_id: enemy }).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, 13);
    let other = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    sorcery_engine::engine::strike_unit(&mut state, ally, other);
    assert_eq!(state.avatar_of(0).unwrap().life, 13);
}

#[test]
fn desecrate_strikes_site_and_transforms_into_desecrated_ground() {
    let mut state = realm("Desecrate");
    state.players[0]
        .collection
        .push(card_by_name("Desecrated Ground").unwrap());
    let evil = spawn_minion(&mut state, "Skeleton", 0, 6, Region::Surface);
    state.sites[6] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 6));
    let opp_life_before = state.avatar_of(1).unwrap().life;
    cast(&mut state, None, Some(evil));
    let form = card_by_name("Desecrated Ground").unwrap();
    let choose = Action::ChooseCard { card: Some(form) };
    let decline = Action::ChooseCard { card: None };
    assert_eq!(state.pending_choice_source(0, choose), card_by_name("Desecrate"));
    assert_eq!(state.pending_choice_source(1, choose), None);
    assert_eq!(state.sites[6].unwrap().card, card_by_name("Valley").unwrap());
    let mut skipped = state.clone();
    apply(&mut skipped, 0, decline).unwrap();
    assert_eq!(skipped.players[0].collection.as_slice(), [form]);
    assert_eq!(skipped.sites[6].unwrap().card, card_by_name("Valley").unwrap());
    assert!(skipped.players[1].banished.is_empty());
    assert!(apply(&mut state, 0, Action::ChooseCard { card: card_by_name("Pond") }).is_err());
    apply(&mut state, 0, choose).unwrap();
    assert_eq!(state.sites[6].unwrap().owner, 0);
    assert_eq!(state.players[1].banished.as_slice(), [card_by_name("Valley").unwrap()]);
    assert!(state.players[0].collection.is_empty());
    let site = state.sites[6].unwrap();
    assert_eq!(site.card.def().name, "Desecrated Ground");
    assert_eq!(site.controller, 1);
    assert_eq!(state.avatar_of(1).unwrap().life, opp_life_before - 1);
}

#[test]
fn feign_death_triggers_deathrite_grants_stealth_and_draws_spell() {
    let mut state = realm("Feign Death");
    let scarabs = spawn_minion(&mut state, "Sacred Scarabs", 0, 1, Region::Surface);
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    let sb_before = state.players[0].spellbook.len();
    cast(&mut state, None, Some(scarabs));
    let idx = state.unit_index(scarabs).unwrap();
    assert!(state.units[idx].stealth);
    assert_eq!(state.players[0].spellbook.len(), sb_before - 1);
    let _ = enemy;
}

#[test]
fn fire_harpoons_damages_pulls_from_adjacent_water_and_draws() {
    let mut state = realm("Fire Harpoons!");
    let target = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Underwater);
    cast(&mut state, None, Some(target));
    let idx = state.unit_index(target).unwrap();
    assert_eq!(state.units[idx].damage, 1);
    assert_eq!(state.units[idx].sq, 0);
    assert_eq!(state.units[idx].region, Region::Surface);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    assert_eq!(state.players[0].hand.len(), 1);
}

#[test]
fn frostbolt_deals_three_and_disables_adjacent_units() {
    let mut state = realm("Frostbolt");
    let target = spawn_minion(&mut state, "Bodach Bogeyman", 1, 2, Region::Surface);
    let adj_unit = summon_token_at(&mut state, "Foot Soldier", 1, 3, Region::Surface).unwrap();
    let avatar = state.players[1].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 7;
    cast(&mut state, None, None);
    apply(
        &mut state,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    )
    .unwrap();
    assert_eq!(state.units[state.unit_index(target).unwrap()].damage, 3);
    assert!(state.units[state.unit_index(target).unwrap()].is_disabled());
    assert!(state.units[state.unit_index(adj_unit).unwrap()].is_disabled());
    assert!(!state.avatar_of(1).unwrap().is_disabled(), "an Avatar can't be disabled");
}

#[test]
fn gift_of_the_raven_heals_on_strike_and_stacks_independently() {
    let mut state = realm("Gift of the Raven");
    state.players[0]
        .hand
        .push(card_by_name("Gift of the Raven").unwrap());
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].life = 10;
    let ally = spawn_minion(&mut state, "Sedge Crabs", 0, 1, Region::Surface);
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    cast(&mut state, None, Some(ally));
    cast(&mut state, None, Some(ally));
    sorcery_engine::engine::strike_unit(&mut state, ally, enemy);
    assert_eq!(state.avatar_of(0).unwrap().life, 16);
}

#[test]
fn ground_slam_strikes_site_and_damages_nearby_units() {
    let mut state = realm("Ground Slam");
    state.sites[6] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 6));
    let ally = spawn_minion(&mut state, "Sedge Crabs", 0, 6, Region::Surface);
    let nearby_enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 7, Region::Surface);
    let opp_life_before = state.avatar_of(1).unwrap().life;
    cast_unit(&mut state, ally);
    assert_eq!(state.avatar_of(1).unwrap().life, opp_life_before - 3);
    assert_eq!(
        state.units[state.unit_index(nearby_enemy).unwrap()].damage,
        2
    );
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 0);
}

#[test]
fn ground_slam_reaches_units_on_rubble() {
    let mut state = realm("Ground Slam");
    for sq in [6, 7] {
        state.sites[sq] = Some(Site { is_rubble: true, ..Site::played(card_by_name("Rubble").unwrap(), 1, sq as u8) });
    }
    let ally = spawn_minion(&mut state, "Sedge Crabs", 0, 6, Region::Surface);
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 7, Region::Surface);
    let life = state.avatar_of(1).unwrap().life;
    cast_unit(&mut state, ally);
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].damage, 2);
    assert_eq!(state.avatar_of(1).unwrap().life, life, "nobody controls it");
}

#[test]
fn ground_slam_is_fire_damage_from_a_magic() {
    let mut state = realm("Ground Slam");
    let ally = spawn_minion(&mut state, "Sedge Crabs", 0, 6, Region::Surface);
    let phoenix = spawn_minion(&mut state, "Askelon Phoenix", 1, 7, Region::Surface);
    cast_unit(&mut state, ally);
    let phoenix = state.units[state.unit_index(phoenix).unwrap()];
    assert_eq!((phoenix.damage, state.unit_attack(&phoenix)), (0, 5), "it gains 1 power instead");
}

#[test]
fn howl_from_beyond_deals_to_outer_voids_draws_voidwalk_or_monster_and_banishes_rest() {
    let mut state = realm("Howl from Beyond");
    for sq in [5, 9, 10] {
        state.sites[sq] = None;
    }
    let first = spawn_minion(&mut state, "Brown Bears", 0, 1, Region::Surface);
    let second = spawn_minion(&mut state, "Brown Bears", 0, 2, Region::Surface);
    spawn_artifact(&mut state, "Chains of Prometheus", 0, 0, None);
    let monster = card_by_name("Bodach Bogeyman").unwrap();
    let walker = card_by_name("The Ninth Legion").unwrap();
    let other = card_by_name("Zap!").unwrap();
    state.players[0].spellbook = vec![other, walker, other, monster].into();
    let observe = |s: &GameState| sorcery_engine::ecs::observation::observe(
        s, 1u8.try_into().unwrap(), &StaticScriptRegistry::build(),
    );
    cast(&mut state, None, None);
    let view = observe(&state);
    assert_eq!(view.players[0].revealed_hand, [monster]);
    assert_eq!(view.revealed_spells, [walker]);
    assert_eq!(state.players[0].banished.as_slice(), [other]);
    assert_eq!(state.players[0].spellbook.as_slice(), [other]);
    apply(&mut state, 0, Action::ChooseUnit { unit_id: first }).unwrap();
    assert!(state.units[state.unit_index(second).unwrap()].tapped);
    assert_eq!(state.players[0].hand, [monster, walker]);
    let view = observe(&state);
    assert_eq!(view.players[0].revealed_hand, [monster, walker]);
    assert!(view.revealed_spells.is_empty());
    assert!(!state.units.iter().any(|u| u.card == monster || u.card == walker));
}

#[test]
fn infiltrate_takes_control_and_reverts_when_stealth_is_lost() {
    let mut state = realm("Infiltrate");
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    cast(&mut state, None, Some(enemy));
    let idx = state.unit_index(enemy).unwrap();
    assert_eq!(state.units[idx].controller, 0);
    assert!(state.units[idx].tapped);
    assert!(state.units[idx].stealth);

    // Untap on next turn and attack enemy site to break Stealth and revert control.
    end_turn(&mut state);
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }).unwrap();
    state.sites[1] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 1));
    apply(&mut state, 0, Action::AttackSite { attacker_id: enemy, sq: 1 }).unwrap();
    let idx = state.unit_index(enemy).unwrap();
    assert!(!state.units[idx].stealth);
    assert_eq!(state.units[idx].controller, 1);
}

/// The storyline splits an event only when a card enters, leaves or moves. A tap does not, so the
/// caster controls the minion by the time the Idol acts, and its opponent is the player who lost it.
#[test]
fn infiltrate_near_false_idol_draws_for_the_player_who_lost_the_minion() {
    let mut state = realm("Infiltrate");
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    sorcery_engine::effects::conjure_artifact_for(&mut state, "False Idol", 0, 1, Region::Surface, None);
    let deck = |state: &GameState| [state.players[0].spellbook.len(), state.players[1].spellbook.len()];
    // The Idol sees the minion untapped first.
    end_turn(&mut state);
    apply(&mut state, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas }).unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    apply(&mut state, 0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas }).unwrap();
    state.gain_mana(0, 4);
    let [mine, theirs] = deck(&state);
    cast(&mut state, None, Some(enemy));
    assert_eq!(controller(&state, enemy), 0);
    assert_eq!(deck(&state), [mine, theirs - 1]);
}

fn controller(state: &GameState, id: u16) -> u8 {
    state.units[state.unit_index(id).unwrap()].controller
}

fn leave(state: &mut GameState, id: u16) {
    state.remove_unit(state.unit_index(id).unwrap());
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

/// Codex, Ordering Ongoing Effects: control that reads power applies after power, so after all other control.
#[test]
fn an_enemy_pied_piper_keeps_a_minion_that_infiltrate_or_betrayal_takes() {
    for spell in ["Infiltrate", "Betrayal"] {
        for owner in [0, 1] {
            let mut state = realm(spell);
            let soldier = summon_token_at(&mut state, "Foot Soldier", owner, 1, Region::Surface).unwrap();
            let piper = summon_token_at(&mut state, "Pied Piper of Hameln", 1, 12, Region::Surface).unwrap();
            assert_eq!(controller(&state, soldier), 1);
            cast(&mut state, None, Some(soldier));
            assert_eq!(controller(&state, soldier), 1, "{spell}, owner {owner}");

            let mut gone = state.clone();
            leave(&mut gone, piper);
            assert_eq!(controller(&gone, soldier), 0, "{spell}, owner {owner}");

            // The spell's control ends while the Piper still has the minion.
            if spell == "Betrayal" {
                end_turn(&mut state);
            } else {
                let index = state.unit_index(soldier).unwrap();
                state.units[index].stealth = false;
            }
            leave(&mut state, piper);
            assert_eq!(controller(&state, soldier), owner, "{spell}, owner {owner}");
        }
    }
}

/// King Arthur: "Players can't control cards owned by other players."
#[test]
fn infiltrate_takes_no_minion_from_its_owner_while_king_arthur_is_here() {
    let mut state = realm("Infiltrate");
    let soldier = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let arthur = summon_token_at(&mut state, "King Arthur", 0, 12, Region::Surface).unwrap();
    cast(&mut state, None, Some(soldier));
    assert_eq!(controller(&state, soldier), 1);
    leave(&mut state, arthur);
    assert_eq!(controller(&state, soldier), 0);
}

/// Codex, Timestamp Order: control effects apply from oldest to newest.
#[test]
fn king_of_the_realm_takes_turns_with_infiltrate_and_betrayal() {
    for spell in ["Infiltrate", "Betrayal"] {
        for owner in [0, 1] {
            let mut state = realm(spell);
            let mortal = summon_token_at(&mut state, "Foot Soldier", owner, 1, Region::Surface).unwrap();
            let king = summon_token_at(&mut state, "King of the Realm", 1, 12, Region::Surface).unwrap();
            assert_eq!(controller(&state, mortal), 1);
            cast(&mut state, None, Some(mortal));
            assert_eq!(controller(&state, mortal), 0, "{spell} is newer than the King");

            // A second King is newer than the spell, until it leaves.
            let mut newer = state.clone();
            leave(&mut newer, king);
            let second = summon_token_at(&mut newer, "King of the Realm", 1, 13, Region::Surface).unwrap();
            assert_eq!(controller(&newer, mortal), 1, "the second King is newer than {spell}");
            leave(&mut newer, second);
            assert_eq!(controller(&newer, mortal), 0, "{spell} still lasts");

            if spell == "Betrayal" {
                end_turn(&mut state);
            } else {
                let index = state.unit_index(mortal).unwrap();
                state.units[index].stealth = false;
                sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
            }
            assert_eq!(controller(&state, mortal), 1);
            leave(&mut state, king);
            assert_eq!(controller(&state, mortal), owner, "{spell}, owner {owner}");
        }
    }
}

/// `player` casts `spell` on `target`, on a turn when they have every site and the mana for it.
fn cast_as(state: &mut GameState, player: u8, spell: &str, target: u16) {
    state.active_player = player;
    for site in state.sites.iter_mut().flatten() {
        (site.owner, site.controller) = (player, player);
    }
    state.gain_mana(player, 10);
    state.players[usize::from(player)].hand = vec![card_by_name(spell).unwrap()];
    let action = expand_actions_without_hooks(state, player)
        .into_iter()
        .find(|action| matches!(action, Action::CastMagic { target_unit: Some(id), .. } if *id == target))
        .unwrap_or_else(|| panic!("{spell}"));
    apply(state, player, action).unwrap();
}

/// 2 effects that began with no card entering between them still have an order, on a King of the Realm too.
#[test]
fn the_newest_control_spell_wins_with_or_without_a_card_between() {
    for victim in ["Foot Soldier", "King of the Realm"] {
        for older in ["Mesmerism", "Betrayal"] {
            for newer in ["Mesmerism", "Infiltrate", "Betrayal"] {
                for between in [false, true] {
                    let mut state = realm(older);
                    for player in [0, 1] {
                        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
                        state.units[slot].sq = 1;
                    }
                    let id = summon_token_at(&mut state, victim, 1, 1, Region::Surface).unwrap();
                    cast_as(&mut state, 0, older, id);
                    assert_eq!(controller(&state, id), 0, "{older}");
                    if between {
                        summon_token_at(&mut state, "Foot Soldier", 0, 13, Region::Surface).unwrap();
                    }
                    cast_as(&mut state, 1, newer, id);
                    assert_eq!(controller(&state, id), 1, "{older}, then {newer} on {victim}, a card between: {between}");
                }
            }
        }
    }
}

/// Bane of Aventis and Seasoned Sellsword change control for good, dated like any other effect.
#[test]
fn lasting_control_from_an_ability_is_dated_too() {
    for (older, between) in [("Mesmerism", false), ("Mesmerism", true), ("King of the Realm", false)] {
        let mut state = realm("Mesmerism");
        let slot = state.unit_index(state.players[1].avatar_unit_id).unwrap();
        state.units[slot].sq = 1;
        let id = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
        if older == "Mesmerism" {
            cast_as(&mut state, 1, older, id);
        } else {
            summon_token_at(&mut state, older, 1, 13, Region::Surface).unwrap();
        }
        assert_eq!(controller(&state, id), 1);
        if between {
            summon_token_at(&mut state, "Wild Boars", 1, 13, Region::Surface).unwrap();
        }
        sorcery_engine::catalog::minion_conditions::set_unit_controller(&mut state, id, 0);
        assert_eq!(controller(&state, id), 0, "after {older}, a card between: {between}");
        summon_token_at(&mut state, "King of the Realm", 1, 13, Region::Surface).unwrap();
        assert_eq!(controller(&state, id), 1, "a newer King takes it back");
    }
}

/// Codex, Dependencies in Control Effects: a grant on the King applies before the King's own ability.
#[test]
fn infiltrating_a_king_of_the_realm_takes_its_mortals_too() {
    let mut state = realm("Infiltrate");
    let mortal = summon_token_at(&mut state, "Foot Soldier", 1, 13, Region::Surface).unwrap();
    let king = summon_token_at(&mut state, "King of the Realm", 1, 1, Region::Surface).unwrap();
    cast(&mut state, None, Some(king));
    assert_eq!((controller(&state, king), controller(&state, mortal)), (0, 0));
}

/// FAQ, Infiltrate: "Once the infiltrated minion no longer has stealth, you lose control of it."
#[test]
fn infiltrate_reverts_when_an_ability_breaks_stealth() {
    for hit in [false, true] {
        let mut state = realm("Infiltrate");
        let enemy = summon_token_at(&mut state, "Pudge Butcher", 1, 1, Region::Surface).unwrap();
        if hit { summon_token_at(&mut state, "Ten-tonne Slug", 1, 1, Region::Surface).unwrap(); }
        cast(&mut state, None, Some(enemy));
        end_turn(&mut state);
        for (player, action) in [
            (1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }),
            (1, Action::EndTurn),
            (0, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook }),
            (0, Action::ActivateAbility { source_id: enemy, ability: sorcery_engine::engine::Activation::LaunchProjectile }),
            (0, Action::ChooseDirection { direction: sorcery_engine::grid::CardinalDirection::West }),
        ] {
            apply(&mut state, player, action).unwrap();
        }
        apply(&mut state, 0, Action::ChooseTarget { target_id: None }).unwrap();
        let unit = state.units[state.unit_index(enemy).unwrap()];
        assert_eq!((unit.stealth, unit.controller, unit.tapped), (false, 1, true), "{hit}");
    }
}

#[test]
fn into_the_abyss_submerges_or_pulls_into_adjacent_void() {
    let mut state = realm("Into the Abyss");
    let swimmer = spawn_minion(&mut state, "Tide Naiads", 1, 1, Region::Surface);
    cast(&mut state, Some(1), Some(swimmer));
    assert_eq!(
        state.units[state.unit_index(swimmer).unwrap()].region,
        Region::Underwater
    );

    let mut state2 = realm("Into the Abyss");
    state2.sites[6] = None;
    let victim = spawn_minion(&mut state2, "The Ninth Legion", 1, 5, Region::Surface);
    cast(&mut state2, Some(6), Some(victim));
    let idx = state2.unit_index(victim).unwrap();
    assert_eq!(state2.units[idx].sq, 6);
    assert_eq!(state2.units[idx].region, Region::Void);
}

// Codex, Oversized Units: "all parts of it move that direction. If any part of it cannot move in the chosen direction,
// then it cannot move in that direction at all."
#[test]
fn into_the_abyss_pulls_an_oversized_minion_1_step_or_not_at_all() {
    // The Giant covers 5, 6, 10 and 11. The void on 12 is next to 11, so all of it moves east.
    for (name, at, void, lands) in [("Mountain Giant", 5, 12, 6), ("Jormungand", 0, 6, 0)] {
        let mut state = realm("Into the Abyss");
        state.sites[void] = None;
        let victim = spawn_minion(&mut state, name, 1, at, Region::Surface);
        let index = state.unit_index(victim).unwrap();
        let before = state.units[index];
        state.players[0].hand.truncate(1);
        let caster_id = state.players[0].avatar_unit_id;
        let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(void as u8), target_unit: Some(victim) };
        assert!(expand_actions_without_hooks(&state, 0).contains(&action));
        apply(&mut state, 0, action).unwrap();
        match state.unit_index(victim) {
            Some(index) => assert_eq!((state.units[index].sq, state.units[index].region), (lands, before.region)),
            // A Giant that's partly in the void doesn't survive there.
            None => assert_eq!(name, "Mountain Giant"),
        }
    }
}

// The Giant covers 5, 6, 10 and 11, and has more than 3 power.
#[test]
fn into_the_abyss_does_not_pull_an_oversized_minion_where_a_part_cannot_go() {
    for (void, sites) in [(12usize, &[(7usize, "Gnome Hollows")][..]), (15, &[(10, "Great Wall"), (11, "Great Wall")])] {
        for blocked in [true, false] {
            let mut state = realm("Into the Abyss");
            state.sites[void] = None;
            if blocked {
                for &(sq, name) in sites {
                    state.sites[sq] = Some(Site::played(card_by_name(name).unwrap(), 0, sq as u8));
                }
            }
            let giant = spawn_minion(&mut state, "Mountain Giant", 1, 5, Region::Surface);
            cast(&mut state, Some(void as u8), Some(giant));
            let stays = state.unit_index(giant).is_some_and(|index| state.units[index].sq == 5);
            assert_eq!(stays, blocked, "void {void}");
        }
    }
}

#[test]
fn kiss_of_judas_prevents_defense_and_draws_when_attacked() {
    let mut state = realm("Kiss of Judas");
    let av1_id = state.players[1].avatar_unit_id;
    let av1_idx = state.unit_index(av1_id).unwrap();
    state.units[av1_idx].sq = 1;
    let defender = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let attacker = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let att_idx = state.unit_index(attacker).unwrap();
    state.units[att_idx].entered_turn = 1;
    let _ = defender;
    cast(&mut state, None, Some(av1_id));
    let sb_before = state.players[0].spellbook.len();
    let atlas_before = state.players[0].atlas.len();
    let life = state.avatar_of(1).unwrap().life;
    let attack = Action::AttackUnit { attacker_id: attacker, target_id: av1_id };
    for copies in 1..=2 {
        let mut branch = state.clone();
        if copies == 2 {
            branch.players[0].hand.push(card_by_name("Kiss of Judas").unwrap());
            cast(&mut branch, None, Some(av1_id));
        }
        apply(&mut branch, 0, attack).unwrap();
        for i in 0..copies {
            assert_eq!(branch.avatar_of(1).unwrap().life, life);
            let sites = u8::from(i == 0);
            let declare = Action::DeclareDrawSplit { sites };
            assert!(expand_actions_without_hooks(&branch, 1).is_empty());
            assert!(apply(&mut branch, 1, declare).is_err());
            assert_eq!(branch.pending_declared_draw_source(), card_by_name("Kiss of Judas"));
            apply(&mut branch, 0, declare).unwrap();
            let deck = if sites == 1 { DeckChoice::Atlas } else { DeckChoice::Spellbook };
            apply(&mut branch, 0, Action::DrawChoice { deck }).unwrap();
        }
        assert_eq!(branch.players[0].spellbook.len(), sb_before - (copies - 1));
        assert_eq!(branch.players[0].atlas.len(), atlas_before - 1);
        assert_eq!(branch.avatar_of(1).unwrap().life, life - 1);
        assert!(!branch.is_combat_pending());
        assert_eq!(branch.players[0].cemetery.iter()
            .filter(|c| c.def().name == "Kiss of Judas").count(), copies);
    }
}

#[test]
fn magic_missiles_shoots_three_one_damage_projectiles() {
    let mut state = realm("Magic Missiles");
    let target = spawn_minion(&mut state, "Sedge Crabs", 1, 2, Region::Surface);
    cast(&mut state, None, None);
    apply(
        &mut state,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    )
    .unwrap();
    assert!(state.unit_index(target).is_none());
}

#[test]
fn necronomiconcert_draws_per_distinct_nearby_undead_and_instrument() {
    let mut state = realm("Necronomiconcert");
    spawn_minion(&mut state, "Skeleton", 0, 1, Region::Surface);
    spawn_minion(&mut state, "Skeleton", 0, 1, Region::Surface);
    for name in ["Drums of Doom", "Golden Harp", "Horn of Caerleon", "Panpipes of Pnom", "Drums of Doom", "Toolbox"] {
        spawn_artifact(&mut state, name, 0, 5, None);
    }
    cast(&mut state, None, None);
    apply(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    for _ in 0..5 {
        apply(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook }).unwrap();
    }
    assert_eq!(state.players[0].hand.len(), 5);
}

#[test]
fn allied_grants_stack_and_suppress_new_sleep_without_erasing_it() {
    let mut state = realm("Onslaught");
    state.players[0].hand.extend([card_by_name("Onslaught").unwrap(), card_by_name("Slumbering Giantess").unwrap()]);
    cast(&mut state, None, None);
    cast(&mut state, None, None);
    apply(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface }).unwrap();
    let giant = state.units.iter().find(|u| u.card == card_by_name("Slumbering Giantess").unwrap()).unwrap();
    assert!(giant.is_asleep());
    assert!(!giant.is_disabled());
    assert_eq!(state.unit_attack(giant), 7);
    assert!(state.unit_keywords(giant).has(Keywords::CHARGE));
    let id = giant.id;
    end_turn(&mut state);
    let giant = &state.units[state.unit_index(id).unwrap()];
    assert!(giant.is_asleep());
    assert!(giant.is_disabled());
    assert_eq!(state.unit_attack(giant), 5);
}

#[test]
fn onslaught_buffs_power_grants_charge_and_suppresses_disables_and_silence() {
    let mut state = realm("Onslaught");
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    {
        let idx = state.unit_index(ally).unwrap();
        state.units[idx].disabled = true;
        state.units[idx].silenced = true;
    }
    cast(&mut state, None, None);
    let idx = state.unit_index(ally).unwrap();
    assert!(!state.units[idx].is_disabled());
    assert!(!state.units[idx].silenced);
    assert_eq!(state.unit_attack(&state.units[idx]), 2);
    assert!(state.unit_keywords(&state.units[idx]).has(Keywords::CHARGE));

    end_turn(&mut state);
    let idx = state.unit_index(ally).unwrap();
    assert!(state.units[idx].is_disabled());
    assert_eq!(state.unit_attack(&state.units[idx]), 1);
}

/// The same order as for House Arn Bannerman (Codex, Ordering Ongoing Effects).
#[test]
fn onslaught_adds_nothing_to_a_minion_pied_piper_takes() {
    let mut state = realm("Onslaught");
    let skeleton = summon_token_at(&mut state, "Skeleton", 1, 1, Region::Surface).unwrap();
    summon_token_at(&mut state, "Pied Piper of Hameln", 0, 0, Region::Surface).unwrap();
    cast(&mut state, None, None);
    let skeleton = &state.units[state.unit_index(skeleton).unwrap()];
    assert_eq!(skeleton.controller, 0);
    assert_eq!(state.unit_attack(skeleton), 1);
    assert!(!state.unit_keywords(skeleton).has(Keywords::CHARGE));
}

#[test]
fn revealed_draws_resolve_triggers_before_maximum_damage() {
    let mut state = realm("Searing Truth");
    let target = state.players[1].avatar_unit_id;
    let first = spawn_minion(&mut state, "Brown Bears", 1, 0, Region::Surface);
    let second = spawn_minion(&mut state, "Brown Bears", 1, 1, Region::Surface);
    spawn_artifact(&mut state, "Chains of Prometheus", 0, 0, None);
    let revealed = [card_by_name("Twist of Fate").unwrap(), card_by_name("Sleep").unwrap()];
    state.players[1].spellbook.extend(revealed.iter().rev().copied());
    let before = state.players[1].hand.len();
    let seen = |s: &GameState| {
        sorcery_engine::ecs::observation::observe(
            s, 0u8.try_into().unwrap(), &StaticScriptRegistry::build(),
        ).players[1].revealed_hand.clone()
    };
    cast(&mut state, None, Some(target));
    assert_eq!(state.players[1].hand.len(), before + 1);
    assert_eq!(seen(&state), revealed[..1]);
    assert_eq!(state.avatar_of(1).unwrap().life, 20);
    apply(&mut state, 0, Action::ChooseUnit { unit_id: first }).unwrap();
    // Only one minion remains untapped, so the second trigger resolves automatically.
    for id in [first, second] {
        assert!(state.units[state.unit_index(id).unwrap()].tapped);
    }
    assert_eq!(state.players[1].hand.len(), before + 2);
    assert_eq!(seen(&state), revealed);
    assert_eq!(state.avatar_of(1).unwrap().life, 18);
    assert!(!state.has_pending_response());
}

#[test]
fn revealed_draws_respect_ward_on_target_and_damage_and_empty_spellbooks() {
    for player in [0, 1] {
        let mut state = realm("Searing Truth");
        let target = state.players[player].avatar_unit_id;
        let index = state.unit_index(target).unwrap();
        state.units[index].ward = true;
        state.players[player].spellbook = vec![card_by_name("Sleep").unwrap(); 2].into();
        cast(&mut state, None, Some(target));
        assert_eq!(state.players[player].spellbook.len(), 2 * player);
        assert!(!state.units[index].ward);
        assert_eq!(state.units[index].life, 20);
    }
    let mut state = realm("Searing Truth");
    let target = state.players[1].avatar_unit_id;
    state.players[1].spellbook = vec![card_by_name("Zap!").unwrap()].into();
    cast(&mut state, None, Some(target));
    assert_eq!(state.phase, Phase::Over);
    assert!(state.decked_out);
    assert_eq!(state.winner, Some(0));
    assert_eq!(state.avatar_of(1).unwrap().life, 20);
}

#[test]
fn searing_truth_draws_two_and_deals_higher_cost_damage() {
    let mut state = realm("Searing Truth");
    let av1_id = state.players[1].avatar_unit_id;
    state.players[1].spellbook.push(card_by_name("Zap!").unwrap());
    state.players[1]
        .spellbook
        .push(card_by_name("Fireball").unwrap());
    let life_before = state.avatar_of(1).unwrap().life;
    cast(&mut state, None, Some(av1_id));
    let fireball_cost = i16::from(card_by_name("Fireball").unwrap().def().cost.unwrap());
    assert_eq!(
        state.avatar_of(1).unwrap().life,
        life_before - fireball_cost
    );
}

#[test]
fn shield_wall_reduces_damage_by_nearby_allies_until_next_turn() {
    let mut state = realm("Shield Wall");
    let defender = spawn_minion(&mut state, "Sedge Crabs", 0, 1, Region::Surface);
    summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    cast(&mut state, None, None);
    let enemy = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    sorcery_engine::engine::strike_unit(&mut state, enemy, defender);
    // Avatar at 0 (nearby 1) + Foot Soldier at 1 = 2 other allies nearby => 3 - 2 = 1 damage!
    assert_eq!(state.units[state.unit_index(defender).unwrap()].damage, 1);
}

#[test]
fn next_strike_modifiers_cover_the_whole_group_once() {
    let mut state = realm("Critical Strike");
    for spell in ["Gift of the Raven", "Spin Attack", "Spin Attack"] {
        state.players[0].hand.push(card_by_name(spell).unwrap());
    }
    let caster = state.players[0].avatar_unit_id;
    let index = state.unit_index(caster).unwrap();
    state.units[index].life = 8;
    let source = spawn_minion(&mut state, "Foot Soldier", 0, 1, Region::Surface);
    let targets = [0, 1].map(|_| spawn_minion(&mut state, "Ancient Dragon", 1, 1, Region::Surface));
    let hidden = state.unit_index(targets[1]).unwrap();
    state.units[hidden].stealth = true;
    cast(&mut state, None, None);
    cast(&mut state, None, Some(source));
    for expected in [2, 3] {
        cast_unit(&mut state, source);
        assert!(!state.has_pending_response());
        for id in targets {
            assert_eq!(state.units[state.unit_index(id).unwrap()].damage, expected);
        }
        assert_eq!(state.avatar_of(0).unwrap().life, 12);
    }
}

#[test]
fn spin_attack_strikes_each_enemy_at_location() {
    let mut state = realm("Spin Attack");
    let ally = spawn_minion(&mut state, "Sedge Crabs", 0, 1, Region::Surface);
    let e1 = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    let e2 = spawn_minion(&mut state, "Sedge Crabs", 1, 1, Region::Surface);
    cast_unit(&mut state, ally);
    assert!(state.unit_index(e1).is_none());
    assert!(state.unit_index(e2).is_none());
}

#[test]
fn telekinesis_snatches_nearby_artifact() {
    let mut state = realm("Telekinesis");
    let enemy = summon_token_at(&mut state, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let art = spawn_artifact(&mut state, "Sword and Shield", 1, 1, Some(enemy));
    cast(&mut state, None, Some(art));
    let av0_id = state.players[0].avatar_unit_id;
    let a = state.artifacts.iter().find(|a| a.id == art).unwrap();
    assert_eq!(a.carried_by, Some(av0_id));
    assert_eq!(a.sq, 0);
}

#[test]
fn only_opposing_targeting_breaks_a_minions_ward() {
    for player in [0, 1] {
        let mut state = realm("Trial by Water");
        let id = spawn_minion(&mut state, "Tide Naiads", player, 1, Region::Surface);
        let index = state.unit_index(id).unwrap();
        state.units[index].ward = true;
        cast(&mut state, None, Some(id));
        let minion = &state.units[state.unit_index(id).unwrap()];
        assert_eq!(minion.region, if player == 0 { Region::Underwater } else { Region::Surface });
        assert_eq!(minion.ward, player == 0);
    }
}

#[test]
fn trial_by_water_submerges_minion_nearby_ally() {
    let mut state = realm("Trial by Water");
    let _ally = summon_token_at(&mut state, "Foot Soldier", 0, 1, Region::Surface).unwrap();
    let enemy = spawn_minion(&mut state, "Tide Naiads", 1, 2, Region::Surface);
    cast(&mut state, None, Some(enemy));
    assert_eq!(
        state.units[state.unit_index(enemy).unwrap()].region,
        Region::Underwater
    );
}

// Codex, Burrowing or Submerging Oversized Units: the effect "will fail unless the oversized unit occupies only one
// type of site".
#[test]
fn trial_by_water_fails_on_an_oversized_minion_partly_on_land() {
    for (land, region) in [(true, Region::Surface), (false, Region::Underwater)] {
        let mut state = realm("Trial by Water");
        if !land {
            for sq in [6, 7] {
                state.sites[sq] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq as u8));
            }
        }
        let giant = spawn_minion(&mut state, "Mountain Giant", 1, 1, Region::Surface);
        cast(&mut state, None, Some(giant));
        assert!(state.units.iter().all(|unit| unit.id != giant || unit.region == region), "land {land}");
        assert!(land == state.unit_index(giant).is_some(), "it drowns only when it submerges");
    }
}

#[test]
fn exchanging_zero_life_arrives_once_and_protects_against_an_immediate_death_blow() {
    use sorcery_engine::effects::deal_damage_to_unit_id;
    let mut state = realm("Twist of Fate");
    let caster = state.players[0].avatar_unit_id;
    let victim = state.players[1].avatar_unit_id;
    let opposing = state.unit_index(victim).unwrap();
    state.units[opposing].life = 8;
    deal_damage_to_unit_id(&mut state, caster, 20);
    cast(&mut state, None, None);
    for p in [0, 1] {
        let a = state.avatar_of(p).unwrap();
        assert_eq!((a.life, a.deaths_door, a.door_turn), (0, true, state.turn));
    }
    deal_damage_to_unit_id(&mut state, victim, 1);
    assert_eq!(state.phase, Phase::Main);
    end_turn(&mut state);
    deal_damage_to_unit_id(&mut state, victim, 1);
    assert_eq!(state.winner, Some(0));
}

#[test]
fn twist_of_fate_exchanges_life_totals_for_difference_cost() {
    let mut state = realm("Twist of Fate");
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    let av1 = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[av0].life = 14;
    state.units[av1].life = 20;
    let mana_before = state.available_mana(0);
    cast(&mut state, None, None);
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
    assert_eq!(state.avatar_of(1).unwrap().life, 14);
    assert_eq!(state.available_mana(0), mana_before - 6);
}

#[test]
fn the_only_opponent_is_still_a_target() {
    let mut base = realm("Twist of Fate");
    let caster_id = base.players[0].avatar_unit_id;
    let target = base.players[1].avatar_unit_id;
    let cast = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
    let i = base.unit_index(target).unwrap();
    let before = base.avatar_of(0).unwrap().life;
    base.units[i].life = before - 2;
    base.units[i].ward = true;
    let mana = base.available_mana(0);
    let mut far = base.clone();
    far.units[i].region = Region::Void;
    let sq = far.units[i].sq;
    far.sites[usize::from(sq)] = None;
    assert!(!expand_actions_without_hooks(&far, 0).contains(&cast));
    assert!(apply(&mut far, 0, cast).is_err());
    assert!(far.units[i].ward);
    assert_eq!(far.players[0].hand.len(), 1);
    assert!(expand_actions_without_hooks(&base, 0).contains(&cast));
    apply(&mut base, 0, cast).unwrap();
    assert_eq!(base.available_mana(0), mana - 2);
    assert!(!base.units[i].ward);
    assert_eq!(base.avatar_of(0).unwrap().life, before);
    assert_eq!(base.units[i].life, before - 2);
}

#[test]
fn difference_price_rejects_extra_bindings_and_requotes_before_payment() {
    let mut base = realm("Twist of Fate");
    let caster_id = base.players[0].avatar_unit_id;
    let target = base.players[1].avatar_unit_id;
    let cast = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
    let mana = base.available_mana(0);
    let first = base.unit_index(caster_id).unwrap();
    let second = base.unit_index(target).unwrap();
    base.units[first].life = 1;
    base.units[second].life = 1 + mana as i16;
    assert!(expand_actions_without_hooks(&base, 0).contains(&cast));
    for bad in [
        Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(19), target_unit: None },
        Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(target) },
        Action::CastMagicWithX { hand_idx: 0, caster_id, x: 0 },
    ] {
        let mut branch = base.clone();
        assert!(!expand_actions_without_hooks(&branch, 0).contains(&bad));
        assert!(apply(&mut branch, 0, bad).is_err(), "accepted {bad:?}");
        assert_eq!(branch.available_mana(0), mana);
        assert_eq!(branch.players[0].hand, base.players[0].hand);
        assert_eq!(branch.units[first].life, 1);
    }
    let mut exact = base.clone();
    apply(&mut exact, 0, cast).unwrap();
    assert_eq!(exact.available_mana(0), 0);
    base.units[second].life += 1;
    assert!(!expand_actions_without_hooks(&base, 0).contains(&cast));
    assert!(apply(&mut base, 0, cast).is_err());
    assert_eq!(base.available_mana(0), mana);
    assert_eq!(base.players[0].hand.len(), 1);
}
