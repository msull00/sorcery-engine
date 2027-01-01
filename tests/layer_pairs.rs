//! Pairs of ongoing effects that `verification/fixtures/layer-order.txt` marks for
//! review: the later effect changes something the earlier one has read. The
//! rules are in the Codex entry "Ordering Ongoing Effects - The Layer System".
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::{deal_damage_from, kill_unit_id, summon_token_at};
use sorcery_engine::engine::{Action, Activation, DeckSpec, apply_action_with, check_state_based_with, create_game_in_format};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};

const HERE: u8 = 7;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatars: [&str; 2], active: u8) -> GameState {
    let deck = |avatar| DeckSpec { avatar: card(avatar), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(avatars[0]), deck(avatars[1])], 1, active, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for (player, sq) in [(0, 0), (1, 19)] {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
        state.players[player].spellbook = vec![card("Zap!"); 5].into();
    }
    state
}

fn settle(state: &mut GameState) {
    check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut vec![]);
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    let id = summon_token_at(state, name, player, sq, Region::Surface).unwrap();
    let slot = state.unit_index(id).unwrap();
    state.units[slot].entered_turn = 1;
    settle(state);
    id
}

fn set_power(state: &mut GameState, id: u16, power: i16) {
    let slot = state.unit_index(id).unwrap();
    state.units[slot].power_mod += (power - state.unit_attack(&state.units[slot])) as i8;
    settle(state);
}

fn controller(state: &GameState, id: u16) -> Option<u8> {
    state.unit_index(id).map(|slot| state.units[slot].controller)
}

fn moves(state: &GameState, id: u16) -> Vec<u8> {
    let player = controller(state, id).unwrap();
    let mut squares: Vec<u8> = expand_actions_with(state, player, &StaticScriptRegistry::build())
        .into_iter()
        .filter_map(|action| match action {
            Action::MoveUnit { unit_id, dest } if unit_id == id => Some(dest.sq),
            _ => None,
        })
        .collect();
    squares.sort_unstable();
    squares.dedup();
    squares
}

fn carry(state: &mut GameState, name: &str, bearer: u16) -> u16 {
    let unit = state.units[state.unit_index(bearer).unwrap()];
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card(name), owner: unit.controller, controller: unit.controller, sq: unit.sq,
        region: Region::Surface, carried_by: Some(bearer), tapped: false, facing: 0,
    });
    settle(state);
    id
}

/// Player 0 gains control of `id`, on square 1, through the real card.
fn take(state: &mut GameState, effect: &str, id: u16) {
    let registry = StaticScriptRegistry::build();
    match effect {
        "Puppet Master" => {
            let slot = state.unit_index(id).unwrap();
            state.units[slot].tapped = true;
            supply(state, effect);
            let summon = Action::CastMinion { hand_idx: 0, sq: 1, region: Region::Surface };
            apply_action_with::<false, _>(state, 0, summon, &registry, &mut vec![]).unwrap();
            // Keep Pied Piper from taking the Puppet Master itself.
            let master = state.units.iter().find(|unit| unit.card == card(effect)).unwrap().id;
            set_power(state, master, 3);
        }
        "Love Potion" => {
            let bearer = put(state, "Bosk Troll", 0, 1);
            let source_id = carry(state, effect, bearer);
            let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: Some(id) };
            apply_action_with::<false, _>(state, 0, Action::ActivateAbility { source_id, ability }, &registry, &mut vec![]).unwrap();
        }
        _ => {
            let sites = supply(state, effect);
            let caster_id = state.players[0].avatar_unit_id;
            let cast = expand_actions_with(state, 0, &registry).into_iter().find(|action| {
                matches!(action, Action::CastMagic { caster_id: caster, target_unit, .. }
                    if *caster == caster_id && *target_unit == Some(id))
            });
            apply_action_with::<false, _>(state, 0, cast.expect(effect), &registry, &mut vec![]).unwrap();
            state.sites = sites;
        }
    }
    settle(state);
}

/// Put a card in player 0's hand with the mana and threshold to cast it.
fn supply(state: &mut GameState, name: &str) -> [Option<Site>; 20] {
    let sites = state.sites;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card(["Spire", "Valley", "Stream", "Wasteland"][sq % 4]), 0, sq as u8));
    }
    state.gain_mana(0, 20);
    state.players[0].hand = vec![card(name)];
    sites
}

/// Pied Piper takes this minion once its power is low enough.
fn weak(state: &mut GameState, name: &str, owner: u8, sq: u8) -> u16 {
    let id = put(state, name, owner, sq);
    set_power(state, id, 1);
    id
}

const PIPER: &str = "Pied Piper of Hameln";

/// Layer 5 is over when Pied Piper takes a minion, so grants to "allies" went
/// to the previous side, like House Arn Bannerman's power in the Codex.
#[test]
fn abilities_granted_to_allies_follow_the_controller_before_pied_piper() {
    for team in [0, 1] {
        for (source, minion) in [
            ("Dwarven Digging Team", "Foot Soldier"),
            ("Highgate Guide", "Foot Soldier"),
            ("Rebecks", "Mountain Giant"),
        ] {
            let mut state = realm(["Sorcerer", "Sorcerer"], 0);
            put(&mut state, source, team, 8);
            let id = weak(&mut state, minion, 1, HERE);
            put(&mut state, PIPER, 0, 13);
            assert_eq!(controller(&state, id), Some(0));
            let keywords = state.unit_keywords(&state.units[state.unit_index(id).unwrap()]);
            let granted = match source {
                "Dwarven Digging Team" => keywords.has(Keywords::BURROWING),
                "Rebecks" => keywords.has(Keywords::CHARGE),
                _ => {
                    // One damage from a site kills it unless the Guide protects it.
                    deal_damage_from(&mut state, card("Valley"), [(id, 1)]);
                    settle(&mut state);
                    state.unit_index(id).is_some()
                }
            };
            assert_eq!(granted, team == 1, "{source} controlled by player {team}");
        }
    }
}

/// These limit a move when it is made, so they look at who controls the unit then.
#[test]
fn limits_on_enemy_movement_follow_the_current_controller() {
    for blocker in ["Bailey", "Maze Minotaur"] {
        for owner in [0, 1] {
            let mut state = realm(["Sorcerer", "Sorcerer"], 0);
            let id = put(&mut state, "Foot Soldier", 1, HERE);
            put(&mut state, PIPER, 0, 0);
            let free = moves(&state, id);
            if blocker == "Bailey" {
                let bearer = put(&mut state, "Bosk Troll", owner, 8);
                carry(&mut state, "Bailey", bearer);
            } else {
                put(&mut state, blocker, owner, 11);
            }
            assert_eq!(moves(&state, id) == free, owner == 0, "{blocker} of player {owner}");
        }
    }
}

#[test]
fn great_wall_and_ruler_of_thul_follow_the_current_controller() {
    for owner in [0, 1] {
        // The border between squares 7 and 12 is the top border of 7 for player 0 and of 12 for player 1.
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        let id = put(&mut state, "Foot Soldier", 1, HERE);
        put(&mut state, PIPER, 0, 0);
        assert!(moves(&state, id).contains(&12));
        let sq = [HERE, 12][usize::from(owner)];
        state.sites[usize::from(sq)] = Some(Site::played(card("Great Wall"), owner, sq));
        assert_eq!(moves(&state, id).contains(&12), owner == 0, "Great Wall of player {owner}");

        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        let id = put(&mut state, "Foot Soldier", 1, 2);
        put(&mut state, PIPER, 0, 0);
        assert!(!moves(&state, id).contains(&17));
        put(&mut state, "Ruler of Thul", owner, 10);
        assert_eq!(moves(&state, id).contains(&17), owner == 0, "Ruler of Thul of player {owner}");
    }
}

#[test]
fn mask_of_mayhem_makes_the_current_controller_attack() {
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    put(&mut state, "Foot Soldier", 1, HERE);
    put(&mut state, "Bosk Troll", 1, HERE);
    let bearer = put(&mut state, "Bosk Troll", 1, 13);
    carry(&mut state, "Mask of Mayhem", bearer);
    let can_end = |state: &GameState| expand_actions_with(state, 0, &StaticScriptRegistry::build()).contains(&Action::EndTurn);
    assert!(can_end(&state));
    put(&mut state, PIPER, 0, 0);
    assert!(!can_end(&state), "the soldier now has to attack for player 0");
}

/// What a minion provides counts for whoever controls it when mana or
/// threshold is counted.
#[test]
fn provided_threshold_and_sites_follow_the_current_controller() {
    for name in ["Blacksmith Family", "Castle Servants", "Common Cottagers", "Fisherman's Family"] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        let total = |state: &GameState, player| {
            let have = state.thresholds_of(player);
            have.air + have.earth + have.fire + have.water
        };
        let before = [0, 1].map(|player| total(&state, player));
        let id = weak(&mut state, name, 1, HERE);
        assert_eq!([0, 1].map(|player| total(&state, player)), [before[0], before[1] + 1]);
        put(&mut state, PIPER, 0, 13);
        assert_eq!(controller(&state, id), Some(0));
        assert_eq!([0, 1].map(|player| total(&state, player)), [before[0] + 1, before[1]], "{name}");
    }

    // The Empyrean asks whether its player controls a nearby Angel, so it waits for control to settle.
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    state.sites[usize::from(HERE)] = Some(Site::played(card("The Empyrean"), 0, HERE));
    let id = weak(&mut state, "Avenging Angel", 1, 8);
    assert_eq!(state.thresholds_of(0).fire, 0);
    put(&mut state, PIPER, 0, 13);
    assert_eq!(controller(&state, id), Some(0));
    assert_eq!(state.thresholds_of(0).fire, 1);

    // Control of the site depends on control of the bearer.
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    let bearer = put(&mut state, "Foot Soldier", 1, HERE);
    carry(&mut state, "Land Deed", bearer);
    assert_eq!(state.sites[usize::from(HERE)].unwrap().controller, 1);
    put(&mut state, PIPER, 0, 13);
    assert_eq!(state.sites[usize::from(HERE)].unwrap().controller, 0);
}

/// Every other control effect is in layer 4. Pied Piper waits for layer 6, and
/// King Arthur stops everyone from controlling cards they do not own.
#[test]
fn pied_piper_and_king_arthur_override_every_other_control_effect() {
    for effect in ["Infiltrate", "Betrayal", "Mesmerism", "Puppet Master", "Love Potion"] {
        for (rival, sq) in [(PIPER, 18), ("King Arthur", 18)] {
            for rival_first in [false, true] {
                let mut state = realm(["Sorcerer", "Sorcerer"], 0);
                let id = put(&mut state, "Foot Soldier", 1, 1);
                if rival_first {
                    put(&mut state, rival, 1, sq);
                }
                take(&mut state, effect, id);
                if !rival_first {
                    assert_eq!(controller(&state, id), Some(0), "{effect}");
                    put(&mut state, rival, 1, sq);
                }
                assert_eq!(controller(&state, id), Some(1), "{effect} against {rival}, rival first: {rival_first}");
                if effect == "Puppet Master" && rival == PIPER && rival_first {
                    // Pied Piper took the Master before its Genesis, so it worked for player 1.
                    continue;
                }
                let rival_id = state.units.iter().find(|unit| unit.card == card(rival)).unwrap().id;
                kill_unit_id(&mut state, rival_id);
                settle(&mut state);
                assert_eq!(controller(&state, id), Some(0), "{effect} resumes without {rival}");
            }
        }
    }
}

/// Effects in layer 4 apply in timestamp order.
#[test]
fn the_newer_of_a_king_and_a_direct_control_effect_wins() {
    for effect in ["Infiltrate", "Betrayal", "Mesmerism", "Puppet Master", "Love Potion"] {
        for king_first in [false, true] {
            let mut state = realm(["Sorcerer", "Sorcerer"], 0);
            let id = put(&mut state, "Amazon Warriors", 1, 1);
            if king_first {
                put(&mut state, "King of the Realm", 1, 18);
            }
            take(&mut state, effect, id);
            if !king_first {
                put(&mut state, "King of the Realm", 1, 18);
            }
            assert_eq!(controller(&state, id), Some(u8::from(!king_first)), "{effect}, King first: {king_first}");
        }
    }
}

/// A control effect ends without disturbing who controlled the unit before.
#[test]
fn temporary_control_returns_a_unit_to_its_original_side() {
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    let id = put(&mut state, "Amazon Warriors", 1, 1);
    let king = put(&mut state, "King of the Realm", 1, 18);
    take(&mut state, "Betrayal", id);
    apply_action_with::<false, _>(&mut state, 0, Action::EndTurn, &StaticScriptRegistry::build(), &mut vec![]).unwrap();
    assert_eq!(controller(&state, id), Some(1));
    kill_unit_id(&mut state, king);
    settle(&mut state);
    assert_eq!(controller(&state, id), Some(1));
}

/// Types are settled in layer 2, before any control effect. A Mortal of
/// Corruptor's player is Undead, and stays Undead when the enemy takes it.
#[test]
fn corruptors_types_follow_the_controller_before_every_control_effect() {
    for effect in ["Infiltrate", "Betrayal", "Mesmerism", "Puppet Master", "Love Potion"] {
        for corrupted in [0, 1] {
            let mut avatars = ["Sorcerer"; 2];
            avatars[corrupted] = "Corruptor";
            let mut state = realm(avatars, 0);
            let id = put(&mut state, "Amazon Warriors", 1, 1);
            take(&mut state, effect, id);
            assert_eq!(controller(&state, id), Some(0));
            let power = |state: &GameState| state.unit_attack(&state.units[state.unit_index(id).unwrap()]);
            let before = power(&state);
            // Other Undead have +1 power.
            put(&mut state, "Returned King", 0, 0);
            assert_eq!(power(&state) - before, i16::from(corrupted == 1), "{effect}, Corruptor is player {corrupted}");
        }
    }
}

/// Bound Spirit checks for an allied Spellcaster just after layer 5.
#[test]
fn bound_spirit_checks_for_allies_before_pied_piper() {
    for caster_side in [0, 1] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        put(&mut state, "Apprentice Wizard", caster_side, 8);
        let id = weak(&mut state, "Bound Spirit", 1, HERE);
        put(&mut state, PIPER, 0, 0);
        assert_eq!(controller(&state, id), Some(0));
        let disabled = state.units[state.unit_index(id).unwrap()].is_disabled();
        assert_eq!(disabled, caster_side == 0);
    }
}

#[test]
fn mortals_follow_the_current_controller_of_king_of_the_realm() {
    let mut state = realm(["Sorcerer"; 2], 0);
    let king = put(&mut state, "King of the Realm", 1, 1);
    let mine = put(&mut state, "Amazon Warriors", 0, 12);
    let theirs = put(&mut state, "Amazon Warriors", 1, 11);
    let troll = put(&mut state, "Bosk Troll", 1, 10);
    let sides = |s: &GameState| [king, mine, theirs, troll].map(|id| controller(s, id).unwrap());
    assert_eq!(sides(&state), [1, 1, 1, 1]);

    let mut direct = state.clone();
    take(&mut direct, "Mesmerism", king);
    assert_eq!(sides(&direct), [0, 0, 0, 1]);

    // The Piper is himself a Mortal. He needs an independent control effect.
    let piper = put(&mut state, PIPER, 0, 1);
    set_power(&mut state, king, 1);
    assert_eq!(controller(&state, piper), Some(1));
    assert_eq!(sides(&state), [1, 1, 1, 1]);
    take(&mut state, "Mesmerism", piper);
    assert_eq!(sides(&state), [0, 0, 0, 1]);
    kill_unit_id(&mut state, piper);
    settle(&mut state);
    assert_eq!(sides(&state), [1, 1, 1, 1]);
}

/// Pied Piper acts after layer 6 and Kings in layer 4, but a King's effect
/// depends on who controls him. His subjects follow him, as they do after
/// Mesmerism in the Codex.
#[test]
fn subjects_follow_a_king_taken_by_pied_piper() {
    for piper_first in [false, true] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        if piper_first {
            put(&mut state, PIPER, 0, 13);
        }
        let mine = put(&mut state, "Skeleton", 0, 12);
        let theirs = put(&mut state, "Skeleton", 1, 11);
        let bystander = put(&mut state, "Bosk Troll", 1, 10);
        let king = put(&mut state, "Returned King", 1, HERE);
        let piper = if piper_first {
            state.units.iter().find(|unit| unit.card == card(PIPER)).unwrap().id
        } else {
            put(&mut state, PIPER, 0, 13)
        };
        let sides = |state: &GameState| [king, mine, theirs, bystander].map(|id| controller(state, id).unwrap());
        assert_eq!(sides(&state), [1, 1, 1, 1], "the King gives the Skeletons two power");
        set_power(&mut state, king, 1);
        for _ in 0..3 {
            settle(&mut state);
            assert_eq!(sides(&state), [0, 0, 0, 1]);
        }
        let mut stronger = state.clone();
        set_power(&mut stronger, king, 3);
        assert_eq!(sides(&stronger), [1, 1, 1, 1]);
        kill_unit_id(&mut state, piper);
        settle(&mut state);
        assert_eq!(sides(&state), [1, 1, 1, 1]);
    }
}

/// The other control effects keep their timestamps after the King changes sides.
#[test]
fn newer_control_effects_still_win_after_pied_piper_takes_a_king() {
    for king_first in [false, true] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        put(&mut state, PIPER, 1, 18);
        let subject = put(&mut state, "Skeleton", 1, 1);
        set_power(&mut state, subject, 3);
        let king = |state: &mut GameState| put(state, "Returned King", 0, 0);
        let id = if king_first { king(&mut state) } else { 0 };
        take(&mut state, "Mesmerism", subject);
        let king = if king_first { id } else { king(&mut state) };
        assert_eq!(controller(&state, subject), Some(0));
        set_power(&mut state, king, 1);
        assert_eq!(controller(&state, king), Some(1));
        assert_eq!(controller(&state, subject), Some(u8::from(!king_first)), "King first: {king_first}");
    }
}

/// The Bogeyman carries enemies, so he drops a minion that changes sides. The
/// Hyperparasite carries any minion. Disabled lasts exactly as long as carried.
#[test]
fn a_carried_minion_is_disabled_exactly_while_it_is_carried() {
    for (carrier, keeps_allies) in [("Bodach Bogeyman", false), ("Hyperparasite", true)] {
        for effect in ["King of the Realm", PIPER, "Mesmerism", "Betrayal"] {
            let mut state = realm(["Sorcerer", "Sorcerer"], 0);
            let holder = put(&mut state, carrier, 0, 1);
            let rider = put(&mut state, "Sir Balin", 1, 1);
            set_power(&mut state, rider, 1);
            let slot = state.unit_index(rider).unwrap();
            state.units[slot].carried_by = Some(holder);
            settle(&mut state);
            let held = |state: &GameState| {
                let rider = &state.units[state.unit_index(rider).unwrap()];
                (rider.carried_by.is_some(), rider.is_disabled())
            };
            assert_eq!(held(&state), (true, true), "{carrier}");
            if ["Mesmerism", "Betrayal"].contains(&effect) { take(&mut state, effect, rider) } else { put(&mut state, effect, 0, 12); }
            assert_eq!(controller(&state, rider), Some(0), "{carrier}, {effect}");
            assert_eq!(held(&state), (keeps_allies, keeps_allies), "{carrier}, {effect}");
        }
    }
}

/// The Poltergeist's ability gave the artifact to whoever used it.
#[test]
fn pied_piper_does_not_take_what_a_poltergeist_animated() {
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 7);
    let bearer = put(&mut state, "Foot Soldier", 1, 6);
    let artifact = carry(&mut state, "Sword and Shield", bearer);
    let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: Some(artifact) };
    apply_action_with::<false, _>(&mut state, 0, Action::ActivateAbility { source_id: ghost, ability }, &StaticScriptRegistry::build(), &mut vec![]).unwrap();
    assert_eq!(controller(&state, artifact), Some(0));
    set_power(&mut state, ghost, 1);
    set_power(&mut state, artifact, 5);
    put(&mut state, PIPER, 1, 18);
    assert_eq!((controller(&state, ghost), controller(&state, artifact)), (Some(1), Some(0)));
}

#[test]
fn factory_restores_the_conjurer_after_betrayal_and_possession_end() {
    for king in [false, true] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 1);
        let ghost = put(&mut state, "Grösse Poltergeist", 1, 2);
        sorcery_engine::effects::conjure_artifact_for(
            &mut state,
            "Sword and Shield",
            0,
            1,
            Region::Surface,
            None,
        );
        let id = state.artifacts[0].id;
        let possession = Action::activate(
            ghost,
            Activation::Printed {
                slot: 0,
                target_sq: None,
                target_unit: Some(id),
            },
        );
        sorcery_engine::engine::apply_action_without_hooks(&mut state, 1, possession).unwrap();
        assert_eq!(controller(&state, id), Some(1));
        state.active_player = 0;
        supply(&mut state, "Betrayal");
        state.sites[6] = Some(Site::played(card("Infusion Factory"), 0, 6));
        settle(&mut state);
        let arthur = if king {
            Some(put(&mut state, "King Arthur", 0, 9))
        } else {
            let cast = expand_actions_with(&state, 0, &StaticScriptRegistry::build())
                .into_iter()
                .find(|a| matches!(a, Action::CastMagic { target_unit: Some(target), .. } if *target == id))
                .expect("Betrayal can target the Automaton");
            sorcery_engine::engine::apply_action_without_hooks(&mut state, 0, cast).unwrap();
            None
        };
        assert_eq!(controller(&state, id), Some(0));
        kill_unit_id(&mut state, ghost);
        settle(&mut state);
        assert_eq!(controller(&state, id), Some(0));
        if let Some(arthur) = arthur {
            kill_unit_id(&mut state, arthur);
            settle(&mut state);
        } else {
            sorcery_engine::engine::apply_action_without_hooks(&mut state, 0, Action::EndTurn)
                .unwrap();
        }
        assert_eq!(controller(&state, id), Some(0));
    }
}

#[test]
fn possession_of_a_factory_automaton_survives_king_arthur_leaving() {
    let mut state = realm(["Sorcerer", "Sorcerer"], 0);
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 2);
    let king = put(&mut state, "King Arthur", 0, 9);
    state.sites[6] = Some(Site::played(card("Infusion Factory"), 0, 6));
    sorcery_engine::effects::conjure_artifact_for(
        &mut state,
        "Sword and Shield",
        1,
        1,
        Region::Surface,
        None,
    );
    let id = state.artifacts[0].id;
    state.artifacts[0].owner = 0;
    settle(&mut state);
    assert_eq!(controller(&state, id), Some(0));
    let possession = Action::activate(
        ghost,
        Activation::Printed {
            slot: 0,
            target_sq: None,
            target_unit: Some(id),
        },
    );
    sorcery_engine::engine::apply_action_without_hooks(&mut state, 0, possession).unwrap();
    assert_eq!(controller(&state, id), Some(0));
    kill_unit_id(&mut state, king);
    settle(&mut state);
    assert_eq!(controller(&state, id), Some(0));
}

#[test]
fn poltergeist_and_mesmerism_follow_activation_order_at_a_factory() {
    for possession_first in [false, true] {
        let mut state = realm(["Sorcerer", "Sorcerer"], 0);
        let ghost = put(&mut state, "Grösse Poltergeist", 1, 2);
        supply(&mut state, "Mesmerism");
        state.sites[6] = Some(Site::played(card("Infusion Factory"), 0, 6));
        sorcery_engine::effects::conjure_artifact_for(
            &mut state,
            "Sword and Shield",
            1,
            1,
            Region::Surface,
            None,
        );
        let id = state.artifacts[0].id;
        settle(&mut state);
        let possession = Action::activate(
            ghost,
            Activation::Printed {
                slot: 0,
                target_sq: None,
                target_unit: Some(id),
            },
        );
        let mesmerism = expand_actions_with(&state, 0, &StaticScriptRegistry::build())
            .into_iter()
            .find(
                |a| matches!(a, Action::CastMagic {target_unit: Some(target), ..} if *target == id),
            )
            .unwrap();
        let mut actions = [(0, mesmerism), (1, possession)];
        if possession_first {
            actions.reverse();
        }
        for (player, action) in actions {
            state.active_player = player;
            sorcery_engine::engine::apply_action_without_hooks(&mut state, player, action).unwrap();
            settle(&mut state);
            assert_eq!(controller(&state, id), Some(player));
        }
        // Movement and a cloned branch must keep the original activation time.
        let mut moved = state.clone();
        for sq in [13, 1] {
            sorcery_engine::effects::move_unit_to(&mut moved, id, sq, Region::Surface);
            settle(&mut moved);
            assert_eq!(controller(&moved, id), controller(&state, id));
        }
        for branch in [&mut state, &mut moved] {
            kill_unit_id(branch, ghost);
            settle(branch);
            assert_eq!(controller(branch, id), Some(0));
        }
    }
}
