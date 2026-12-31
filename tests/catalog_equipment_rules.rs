use sorcery_engine::session::Player;
use sorcery_engine::engine::{LaunchCost, PowerGain};
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, CastSource, DeckChoice, DeckSpec, Penalty, apply_action_with, create_game_in_format, ResponseTarget, Activation};
use sorcery_engine::grid::{CardinalDirection, Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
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
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for owner in 0..2 {
        state.players[owner].spellbook = vec![card("Firebolts"); 10].into();
    }
    for (owner, sq) in [(0, 0), (1, 19)] {
        let avatar = state.players[owner].avatar_unit_id;
        let slot = state.unit_index(avatar).unwrap();
        state.units[slot].sq = sq;
    }
    state
}

fn realm() -> GameState {
    realm_with_avatars("Sorcerer", "Sorcerer")
}

fn put(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, owner, sq, region).unwrap();
    let idx = state.unit_index(id).unwrap();
    state.units[idx].entered_turn = 1;
    id
}

fn put_automaton(state: &mut GameState, name: &str, owner: u8, sq: u8, region: Region) -> u16 {
    let id = put(state, "Foot Soldier", owner, sq, region);
    let idx = state.unit_index(id).unwrap();
    state.units[idx].card = card(name);
    id
}

fn put_artifact(
    state: &mut GameState,
    name: &str,
    owner: u8,
    sq: u8,
    carried_by: Option<u16>,
) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    let a = Artifact {
        id,
        card: card(name),
        owner,
        controller: owner,
        sq,
        region: Region::Surface,
        carried_by,
        tapped: false,
        facing: 0,
    };
    state.artifacts.push(a);
    id
}

fn act(state: &mut GameState, player: u8, action: Action) {
    let reg = StaticScriptRegistry::build();
    assert!(
        expand_actions_with(state, player, &reg).contains(&action),
        "expected legal action {action:?}"
    );
    apply_action_with::<false, _>(state, player, action, &reg, &mut Vec::new()).unwrap();
}

fn next_turn(state: &mut GameState, player: u8) {
    act(state, player, Action::EndTurn);
    act(
        state,
        1 - player,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    );
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

#[test]
fn iron_shackles_conjures_to_enemy_minion_and_disables_bearer() {
    let mut state = realm();
    let enemy = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    state.players[0].hand.push(card("Iron Shackles"));
    state.gain_mana(0, 10);

    act(
        &mut state,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: enemy,
        },
    );
    assert!(unit(&state, enemy).is_disabled());
}

#[test]
fn just_a_rock_casts_to_artifact_bearer_and_banishes_existing_artifact() {
    let mut state = realm();
    let enemy = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    put_artifact(&mut state, "Sword and Shield", 1, 2, Some(enemy));
    let other = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);
    let untouched = put_artifact(&mut state, "Flaming Sword", 1, 3, Some(other));
    state.players[0].hand.push(card("Just a Rock"));
    state.gain_mana(0, 10);

    act(
        &mut state,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: enemy,
        },
    );
    assert!(state.players[1].banished.contains(&card("Sword and Shield")));
    assert_eq!(state.artifacts.len(), 2);
    assert!(state.artifacts.iter().any(|a| a.id == untouched && a.carried_by == Some(other)));
    assert!(state.artifacts.iter().any(|a| a.card == card("Just a Rock") && a.carried_by == Some(enemy)));
}

#[test]
fn the_round_table_casts_only_to_back_row_and_draws_on_knight_summon() {
    let mut state = realm();
    state.players[0].atlas.push(card("Pond"));
    let reg = StaticScriptRegistry::build();
    state.players[0].hand.push(card("The Round Table"));
    state.gain_mana(0, 10);

    // Square 6 is row 1 (not player 0's back row 0..5)
    assert!(!expand_actions_with(&state, 0, &reg).contains(&Action::CastArtifact {
        hand_idx: 0,
        sq: 6,
        region: Region::Surface,
    }));
    act(
        &mut state,
        0,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    );

    state.sites[0] = Some(Site::played(card("Windmill"), 0, 0));
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.sites[3] = Some(Site::played(card("Pillar of Zeiros"), 0, 3));
    state.sites[4] = Some(Site::played(card("Pillar of Zeiros"), 0, 4));
    state.players[0].spellbook.push(card("Firebolts"));
    state.players[0].hand.push(card("Sir Galahad"));
    state.gain_mana(0, 10);
    act(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    );
    assert!(state.players[0].hand.is_empty());
    assert!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 0 }));
    assert!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 1 }));
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 1 });
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Atlas });
    assert_eq!(state.players[0].hand, vec![card("Pond")]);
}

#[test]
fn key_to_the_city_provides_mana_and_ignores_site_abilities() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let base_mana = state.available_mana(0);
    put_artifact(&mut state, "Key to the City", 0, 2, Some(foot));
    assert_eq!(state.available_mana(0), base_mana + 1);
}

#[test]
fn silencing_equipment_keeps_marks_unless_modifications_are_also_blocked() {
    for (name, disabled, keep) in [
        ("Magnetic Muzzle", false, true),
        ("Tabula Rasa", false, false),
        ("Iron Shackles", true, false),
    ] {
        let mut state = realm();
        let id = put(&mut state, "Apprentice Wizard", 0, 2, Region::Surface);
        let slot = state.unit_index(id).unwrap();
        state.units[slot].ward = true;
        state.units[slot].stealth = true;
        state.players[0].hand.push(card(name));
        state.gain_mana(0, 10);
        act(&mut state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: id });
        let bearer = unit(&state, id);
        assert_eq!(bearer.is_disabled(), disabled, "{name}");
        assert!(bearer.silenced || disabled, "{name}");
        assert_eq!((bearer.ward, bearer.stealth), (keep, keep), "{name}");
    }
}

#[test]
fn magnetic_muzzle_silences_bearer_blocks_drop_and_attaches_when_abandoned() {
    let mut state = realm();
    let reg = StaticScriptRegistry::build();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    state.players[0].hand.push(card("Magnetic Muzzle"));
    state.gain_mana(0, 10);
    act(
        &mut state,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: foot,
        },
    );
    let muzzle = state.artifacts[0].id;

    assert!(unit(&state, foot).silenced);
    assert!(!expand_actions_with(&state, 0, &reg).contains(&Action::Drop {
        unit_id: foot,
        artifact_id: muzzle,
    }));

    // The active player chooses among legal bearers, including enemy minions.
    state.artifacts[0].carried_by = None;
    let mut multiple = state.clone();
    let enemy = put(&mut multiple, "Foot Soldier", 1, 3, Region::Surface);
    act(&mut multiple, 0, Action::EndTurn);
    let choose = |unit_id| Action::ChooseBearer { artifact_id: muzzle, unit_id };
    assert!(expand_actions_with(&multiple, 0, &reg).contains(&choose(foot)));
    assert!(!expand_actions_with(&multiple, 1, &reg).contains(&choose(enemy)));
    let mut stale = multiple.clone();
    stale.artifacts[0].carried_by = Some(foot);
    let before = format!("{stale:?}");
    assert!(apply_action_with::<false, _>(&mut stale, 0, choose(enemy), &reg, &mut Vec::new()).is_err());
    assert_eq!(format!("{stale:?}"), before);
    act(&mut multiple, 0, choose(enemy));
    assert_eq!(multiple.artifacts[0].carried_by, Some(enemy));
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.artifacts[0].carried_by, Some(foot));
}

#[test]
fn makeshift_barricade_prevents_damage_to_allies_and_breaks_at_three_or_more() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    put_artifact(&mut state, "Makeshift Barricade", 0, 2, None);

    // 2 damage is prevented and barricade survives
    let ctx = sorcery_engine::effects::EffectCtx {
        source_card: card("Firebolts"),
        source_unit: None,
        controller: 1,
        sq: 2,
        region: Region::Surface,
        target_unit: Some(foot),
        target_sq: None,
    };
    sorcery_engine::effects::deal_damage_from_effect(&mut state, &ctx, [(foot, 2)]);
    assert_eq!(unit(&state, foot).damage, 0);
    assert_eq!(state.artifacts.len(), 1);

    // 3 damage is prevented and barricade breaks
    sorcery_engine::effects::deal_damage_from_effect(&mut state, &ctx, [(foot, 3)]);
    assert_eq!(unit(&state, foot).damage, 0);
    assert!(state.artifacts.is_empty());
    assert!(state.players[0].cemetery.contains(&card("Makeshift Barricade")));
}

#[test]
fn golden_harp_reduces_nearby_strike_damage_to_two() {
    let mut state = realm();
    let attacker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let idx = state.unit_index(attacker).unwrap();
    state.units[idx].power_mod = 4; // 5 power
    let defender = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let didx = state.unit_index(defender).unwrap();
    state.units[didx].power_mod = 5; // survives 2 damage
    put_artifact(&mut state, "Golden Harp", 1, 2, None);

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: defender,
        },
    );
    assert_eq!(unit(&state, defender).damage, 2);
}

/// FAQ, Mask of Mayhem: "The strike occurs at the location of the unit being struck."
#[test]
fn mask_of_mayhem_doubles_a_ranged_strike_only_where_it_lands() {
    for (mask, factor) in [(1, 1), (4, 2)] {
        let mut state = realm();
        // An Avatar at 2 shoots a defender at 3. The Mask is near only 1 of them.
        let avatar = state.players[0].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].sq = 2;
        put_artifact(&mut state, "Truesight Crossbow", 0, 2, Some(avatar));
        let power = state.unit_attack(&state.units[index]);
        let defender = put(&mut state, "Amazon Warriors", 1, 3, Region::Surface);
        put_artifact(&mut state, "Mask of Mayhem", 0, mask, None);
        act(&mut state, 0, Action::ShootRanged { unit_id: avatar, direction: CardinalDirection::East });
        assert_eq!(unit(&state, defender).damage, power * factor, "mask at {mask}");
    }
}

/// Every strike counts, not only one in a fight.
#[test]
fn grim_guisarme_and_golden_harp_change_a_ranged_strike() {
    for (name, holder, damage) in [("Grim Guisarme", Some(true), 2), ("Grim Guisarme", Some(false), 2), ("Golden Harp", None, 2)] {
        let mut state = realm();
        let shooter = put(&mut state, "Sling Pixies", 0, 2, Region::Surface);
        let defender = put(&mut state, "Amazon Warriors", 1, 3, Region::Surface);
        if holder.is_none() {
            let index = state.unit_index(shooter).unwrap();
            state.units[index].power_mod = 3;
        }
        let bearer = holder.map(|shoots| if shoots { shooter } else { defender });
        put_artifact(&mut state, name, 0, if holder == Some(false) { 3 } else { 2 }, bearer);
        act(&mut state, 0, Action::ShootRanged { unit_id: shooter, direction: CardinalDirection::East });
        assert_eq!(unit(&state, defender).damage, damage, "{name} {holder:?}");
    }
}

#[test]
fn mask_of_mayhem_doubles_nearby_strike_damage_and_forces_attacks() {
    let mut state = realm();
    let reg = StaticScriptRegistry::build();
    let attacker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let defender = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let didx = state.unit_index(defender).unwrap();
    state.units[didx].power_mod = 4;
    put_artifact(&mut state, "Mask of Mayhem", 0, 2, None);

    // Cannot end turn while nearby minion can attack
    assert!(!expand_actions_with(&state, 0, &reg).contains(&Action::EndTurn));

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: defender,
        },
    );
    // 1 power * 2 = 2 damage
    assert_eq!(unit(&state, defender).damage, 2);
    assert!(expand_actions_with(&state, 0, &reg).contains(&Action::EndTurn));
}

// Codex, Mandatory Actions: whether a unit can attack depends on its range of motion, and the attack
// comes before anything else. FAQ, Mask of Mayhem: a minion that moves away from the Mask during
// that action doesn't have to attack.
#[test]
fn mask_of_mayhem_forces_an_attack_the_minion_can_walk_to() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    put_artifact(&mut state, "Mask of Mayhem", 0, 6, None);
    let offers = state.actions(Player::P0);
    let walk = |sq| Action::MoveUnit { unit_id: soldier, dest: Loc { sq, region: Region::Surface } };
    assert!(offers.contains(&walk(8)), "it can attack there");
    assert!(!offers.contains(&walk(6)), "still near the Mask with nothing to attack");
    assert!(offers.iter().all(|a| matches!(a, Action::MoveUnit { unit_id, .. } if *unit_id == soldier)), "{offers:?}");
}

#[test]
fn mask_of_mayhem_measures_range_to_the_struck_unit() {
    // The striker is at square 0 and its target at square 3, three squares apart.
    for (mask, expected) in [(0, 1), (1, 1), (2, 2), (3, 2)] {
        let mut state = realm();
        let striker = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
        let target = put(&mut state, "Bosk Troll", 1, 3, Region::Surface);
        put_artifact(&mut state, "Mask of Mayhem", 0, mask, None);
        sorcery_engine::engine::strike_unit(&mut state, striker, target);
        assert_eq!(unit(&state, target).damage, expected, "mask at square {mask}");
    }
}

#[test]
fn hemogolem_heals_on_strike_and_deals_taken_damage_to_controller() {
    let mut state = realm();
    let av0 = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[av0].life = 15;
    let golem = put_automaton(&mut state, "Hemogolem", 0, 2, Region::Surface);
    let defender = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let didx = state.unit_index(defender).unwrap();
    state.units[didx].power_mod = 1; // 2 power

    act(
        &mut state,
        0,
        Action::AttackUnit {
            attacker_id: golem,
            target_id: defender,
        },
    );
    // Golem (4 power) deals 4 -> heals p0 from 15 to 19; defender (2 power) deals 2 -> p0 loses 2 -> 17
    assert_eq!(state.avatar_of(0).unwrap().life, 17);
}

#[test]
fn clay_golem_deathrite_plays_top_site_to_adjacent_void_or_rubble() {
    let mut state = realm();
    state.sites[3] = None; // adjacent void
    state.players[0].atlas.push(card("Valley"));
    let golem = put_automaton(&mut state, "Clay Golem", 0, 2, Region::Surface);

    sorcery_engine::effects::kill_unit_id(&mut state, golem);
    sorcery_engine::engine::check_state_based_with::<false, _>(
        &mut state,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    );
    assert!(state.sites[3].is_some());
}

#[test]
fn purge_juggernaut_start_of_turn_taps_moves_and_kills_minions_there() {
    let mut state = realm();
    let jugg = put_automaton(&mut state, "Purge Juggernaut", 0, 2, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);

    next_turn(&mut state, 0);
    act(&mut state, 1, Action::EndTurn);
    let choose = |sq| Action::ChooseDestination { dest: sorcery_engine::grid::Loc { sq, region: Region::Surface } };
    let mut stale = state.clone();
    let index = stale.unit_index(jugg).unwrap();
    stale.units[index].sq = 7;
    let before = format!("{stale:?}");
    let reg = StaticScriptRegistry::build();
    assert!(apply_action_with::<false, _>(&mut stale, 0, choose(3), &reg, &mut Vec::new()).is_err());
    assert_eq!(format!("{stale:?}"), before);
    let mut empty = state.clone();
    act(&mut empty, 0, choose(1));
    assert!(empty.unit_index(victim).is_some());
    assert_eq!(unit(&empty, jugg).sq, 1);
    act(&mut state, 0, choose(3));
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });

    assert!(unit(&state, jugg).tapped);
    assert_eq!(unit(&state, jugg).sq, 3);
    assert!(state.unit_index(victim).is_none());
}

#[test]
fn merlins_staff_grants_spellcaster_and_power_per_magic_cast() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    put_artifact(&mut state, "Merlin's Staff", 0, 2, Some(foot));
    assert!(state.unit_keywords(unit(&state, foot)).has(Keywords::SPELLCASTER));

    state.players[0].hand.push(card("Arc Lightning"));
    state.sites[2] = Some(Site::played(card("Windmill"), 0, 2));
    state.sites[3] = Some(Site::played(card("Windmill"), 0, 3));
    state.gain_mana(0, 10);
    let enemy = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);

    act(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 0,
            caster_id: foot,
            target_sq: Some(3),
            target_unit: Some(enemy),
        },
    );
    assert_eq!(state.unit_power(unit(&state, foot)), 2);
}

#[test]
fn rhongomyniad_grants_first_strike_and_throws_piercing_projectile() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let spear = put_artifact(&mut state, "Rhongomyniad", 0, 2, Some(foot));
    assert!(state.unit_keywords(unit(&state, foot)).has(Keywords::STRIKE_FIRST));

    let e1 = put(&mut state, "Foot Soldier", 1, 3, Region::Surface);
    let e2 = put(&mut state, "Foot Soldier", 1, 4, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: spear,
            ability: Activation::Aim(CardinalDirection::East),
        },
    );
    assert!(state.unit_index(e1).is_none());
    assert!(state.unit_index(e2).is_none());
    assert!(state.artifacts[0].carried_by.is_none());
}

// Codex, Piercing Projectile: it hits 1 unit at each location, may hit an enemy where it starts, and
// stops at a region border. FAQ, Rhongomyniad: it's left in the final location along its path.
#[test]
fn rhongomyniad_hits_one_unit_a_location_and_lands_at_the_border() {
    let mut state = realm();
    state.sites[3] = None;
    let foot = put(&mut state, "Foot Soldier", 0, 0, Region::Surface);
    let spear = put_artifact(&mut state, "Rhongomyniad", 0, 0, Some(foot));
    let near = put(&mut state, "Foot Soldier", 1, 0, Region::Surface);
    let first = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let second = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let beyond = put(&mut state, "Foot Soldier", 1, 4, Region::Surface);
    act(&mut state, 0, Action::ActivateAbility {
        source_id: spear,
        ability: Activation::Aim(CardinalDirection::East),
    });
    act(&mut state, 0, Action::ChooseProjectileHit { unit_id: second });

    assert!(state.unit_index(near).is_none());
    assert!(state.unit_index(first).is_some());
    assert!(state.unit_index(second).is_none());
    assert!(state.unit_index(beyond).is_some());
    let thrown = state.artifacts.iter().find(|a| a.id == spear).unwrap();
    assert_eq!((thrown.sq, thrown.region, thrown.carried_by), (2, Region::Surface, None));
    assert!(unit(&state, foot).tapped);
}

#[test]
fn pile_of_skulls_banishes_cemetery_card_to_summon_skeleton_once_per_turn() {
    let mut state = realm();
    let pile = put_artifact(&mut state, "Pile of Skulls", 0, 2, None);
    state.players[0].cemetery.push(card("Foot Soldier"));
    state.players[0].cemetery.push(card("Zap!"));
    state.players[1].cemetery.push(card("Foot Soldier"));
    let choices = state.actions(Player::P0);
    for (owner, index) in [(0, 0), (0, 1), (1, 0)] {
        assert!(choices.contains(&Action::activate(pile, Activation::BanishFromCemetery { owner, index })));
    }

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: pile,
            ability: Activation::BanishFromCemetery { owner: 0, index: 0 },
        },
    );
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Zap!")]);
    assert!(state.players[0].banished.contains(&card("Foot Soldier")));
    assert!(!state.actions(Player::P0).contains(&Action::activate(
        pile, Activation::BanishFromCemetery { owner: 1, index: 0 },
    )));
    assert!(state.units.iter().any(|u| u.card.def().name == "Skeleton" && u.sq == 2));
}

// A loose carriable artifact has no controller. The Avatar holds
// Hemogoblet so the same player can use it after the sacrifice.
fn carried_goblet(state: &mut GameState) -> u16 {
    let avatar = state.players[0].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 2;
    put_artifact(state, "Hemogoblet", 0, 2, Some(avatar))
}

#[test]
fn hemogoblet_sacrifices_minion_and_empties_for_mana_or_life() {
    let mut state = realm();
    let goblet = carried_goblet(&mut state);
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let base_mana = state.available_mana(0);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: goblet,
            ability: Activation::StorePower { unit_id: foot },
        },
    );
    assert!(state.unit_index(foot).is_none());

    next_turn(&mut state, 0);
    next_turn(&mut state, 1);

    let mut heal = state.clone();
    let avatar = heal.unit_index(heal.players[0].avatar_unit_id).unwrap();
    heal.units[avatar].life -= 2;
    let life = heal.units[avatar].life;
    act(&mut heal, 0, Action::activate(goblet, Activation::SpendPower(PowerGain::Life)));
    assert_eq!(heal.units[avatar].life, life + 1);
    act(&mut state, 0, Action::activate(goblet, Activation::SpendPower(PowerGain::Mana)));
    assert_eq!(state.available_mana(0), base_mana + 1);
}

#[test]
fn holy_water_throws_projectile_to_banish_evil_or_ward_non_evil() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let water = put_artifact(&mut state, "Holy Water", 0, 2, Some(foot));
    let ally = put(&mut state, "Foot Soldier", 0, 3, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: water,
            ability: Activation::Aim(CardinalDirection::East),
        },
    );
    assert!(unit(&state, ally).ward);
    assert!(state.players[0].cemetery.contains(&card("Holy Water")));
}

#[test]
fn holy_water_banishes_an_evil_bearer_and_leaves_its_lance() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let water = put_artifact(&mut state, "Holy Water", 0, 2, Some(foot));
    let demon = put(&mut state, "Lesser Blood Demon", 1, 3, Region::Surface);
    let lance = put_artifact(&mut state, "Lance", 1, 3, Some(demon));
    act(&mut state, 0, Action::ActivateAbility {
        source_id: water,
        ability: Activation::Aim(CardinalDirection::East),
    });
    assert_eq!(state.players[1].banished.as_slice(), [card("Lesser Blood Demon")]);
    let dropped = state.artifacts.iter().find(|item| item.id == lance).unwrap();
    assert_eq!((dropped.sq, dropped.carried_by), (3, None));
}

#[test]
fn holy_water_hits_the_first_unit_and_the_thrower_picks_among_several() {
    let throw = |state: &mut GameState, water: u16| {
        act(state, 0, Action::ActivateAbility { source_id: water, ability: Activation::Aim(CardinalDirection::East) });
    };
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
    let water = put_artifact(&mut state, "Holy Water", 0, 5, Some(foot));
    let ally = put(&mut state, "Foot Soldier", 0, 7, Region::Surface);
    let demon = put(&mut state, "Lesser Blood Demon", 1, 7, Region::Surface);
    let sword = put_artifact(&mut state, "Lance", 1, 7, Some(demon));

    // An Avatar stops the projectile, and Holy Water does nothing to it.
    let mut blocked = state.clone();
    let slot = blocked.unit_index(blocked.players[1].avatar_unit_id).unwrap();
    blocked.units[slot].sq = 6;
    throw(&mut blocked, water);
    assert!(!unit(&blocked, ally).ward && blocked.unit_index(demon).is_some());
    assert!(!blocked.units[blocked.unit_index(blocked.players[1].avatar_unit_id).unwrap()].ward);

    throw(&mut state, water);
    let mut warded = state.clone();
    act(&mut warded, 0, Action::ChooseProjectileHit { unit_id: ally });
    assert!(unit(&warded, ally).ward && warded.unit_index(demon).is_some());
    act(&mut state, 0, Action::ChooseProjectileHit { unit_id: demon });
    assert!(!unit(&state, ally).ward && state.unit_index(demon).is_none());
    assert_eq!(state.players[1].banished.as_slice(), [card("Lesser Blood Demon")]);
    let sword = state.artifacts.iter().find(|item| item.id == sword).expect("it drops");
    assert_eq!((sword.sq, sword.carried_by), (7, None));
}

fn check(state: &mut GameState) {
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

#[test]
fn an_avatar_bearing_tabula_rasa_or_a_muzzle_is_not_silenced() {
    for name in ["Tabula Rasa", "Magnetic Muzzle"] {
        let mut state = realm();
        state.players[0].hand.push(card("Valley"));
        state.sites[1] = None;
        let avatar = state.players[0].avatar_unit_id;
        put_artifact(&mut state, name, 0, 0, Some(avatar));
        check(&mut state);
        assert!(!unit(&state, avatar).silenced, "{name}");
        assert!(
            state.actions(Player::P0).iter().any(|action| matches!(action, Action::AvatarPlaySite { .. })),
            "{name} leaves an Avatar its abilities"
        );
        state.players[0].hand.push(card("Bosk Troll"));
        state.gain_mana(0, 10);
        assert!(
            state.actions(Player::P0).iter().any(|action| matches!(action, Action::CastMinion { .. })),
            "{name} leaves an Avatar its spells"
        );
        let foot = put(&mut state, "Foot Soldier", 0, 5, Region::Surface);
        put_artifact(&mut state, name, 0, 5, Some(foot));
        check(&mut state);
        assert!(unit(&state, foot).silenced, "{name}");
    }
}

#[test]
fn love_potion_steals_enemy_minion_until_bearer_leaves_realm() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let potion = put_artifact(&mut state, "Love Potion", 0, 2, Some(foot));
    let enemy = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: potion,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
        },
    );
    assert_eq!(unit(&state, enemy).controller, 0);

    sorcery_engine::effects::kill_unit_id(&mut state, foot);
    sorcery_engine::engine::check_state_based_with::<false, _>(
        &mut state,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    );
    assert_eq!(unit(&state, enemy).controller, 1);
}

#[test]
fn spear_of_destiny_teleports_to_any_minion_and_kills_it() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let spear = put_artifact(&mut state, "Spear of Destiny", 0, 2, Some(foot));
    let enemy = put(&mut state, "Foot Soldier", 1, 18, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: spear,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
        },
    );
    assert!(state.unit_index(enemy).is_none());
    assert_eq!(state.artifacts[0].sq, 18);
    assert!(state.artifacts[0].carried_by.is_none());
}

#[test]
fn thirteen_treasures_of_britain_draws_and_teleports_when_picked_up() {
    let mut state = realm();
    state.players[0].atlas.push(card("Pond"));
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let treasures = put_artifact(&mut state, "13 Treasures of Britain", 0, 2, None);
    state.sites[0] = Some(Site::played(card("Windmill"), 0, 0));
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.sites[3] = Some(Site::played(card("Pillar of Zeiros"), 0, 3));
    state.sites[4] = Some(Site::played(card("Pillar of Zeiros"), 0, 4));
    state.players[0].spellbook.push(card("Firebolts"));

    act(
        &mut state,
        0,
        Action::PickUp {
            unit_id: foot,
            artifact_id: treasures,
        },
    );
    assert_eq!(state.artifacts[0].carried_by, Some(foot));
    assert!(state.players[0].hand.is_empty());
    assert!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 0 }));
    assert!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 1 }));
    act(&mut state, 0, Action::DeclareDrawSplit { sites: 1 });
    act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Atlas });
    assert_eq!(state.players[0].hand, vec![card("Pond")]);
    assert!(state.artifacts[0].carried_by.is_none());
}

#[test]
fn tombstone_wardens_animates_during_opponents_turn_as_five_power_airborne_angel() {
    let mut state = realm();
    put_artifact(&mut state, "Tombstone Wardens", 0, 2, None);

    next_turn(&mut state, 0);
    let warden = state
        .units
        .iter()
        .find(|u| u.card.def().name == "Tombstone Wardens")
        .copied()
        .unwrap();
    assert_eq!(state.unit_power(&warden), 5);
    assert!(state.unit_keywords(&warden).has(Keywords::AIRBORNE));

    next_turn(&mut state, 1);
    assert!(!state.units.iter().any(|u| u.card.def().name == "Tombstone Wardens"));
    assert!(state.artifacts.iter().any(|a| a.card.def().name == "Tombstone Wardens"));
}

#[test]
fn corpse_catapult_taps_two_allies_and_banishes_corpse_for_area_damage() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let helper = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let catapult = put_artifact(&mut state, "Corpse Catapult", 0, 2, Some(bearer));
    state.players[0].cemetery.push(card("Amazon Warriors")); // 5 power
    let enemy = put(&mut state, "Foot Soldier", 1, 5, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: catapult,
            ability: Activation::LaunchAt { helper_id: helper, sq: 5, cost: LaunchCost::Banish { owner: 0 }, index: 0 },
        },
    );
    assert!(unit(&state, bearer).tapped);
    assert!(unit(&state, helper).tapped);
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn payload_trebuchet_taps_two_allies_and_discards_for_cost_damage() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let helper = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let treb = put_artifact(&mut state, "Payload Trebuchet", 0, 2, Some(bearer));
    state.players[0].hand.push(card("Arc Lightning")); // cost 4
    let enemy = put(&mut state, "Foot Soldier", 1, 5, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: treb,
            ability: Activation::LaunchAt { helper_id: helper, sq: 5, cost: LaunchCost::Discard, index: 0 },
        },
    );
    assert!(unit(&state, bearer).tapped);
    assert!(unit(&state, helper).tapped);
    assert!(state.players[0].hand.is_empty());
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn red_rock_of_ravannis_blocks_carrying_and_pulls_artifacts_at_turn_end() {
    let mut state = realm();
    let reg = StaticScriptRegistry::build();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 2, None);
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let sword = put_artifact(&mut state, "Sword and Shield", 0, 4, None);

    // Cannot pick up at Red Rock's site
    let rock = state.artifacts[0].id;
    assert!(!expand_actions_with(&state, 0, &reg).contains(&Action::PickUp {
        unit_id: foot,
        artifact_id: rock,
    }));

    // Sword at sq 4 is pulled one step toward sq 2 -> sq 3
    act(&mut state, 0, Action::EndTurn);
    let moved_sword = state.artifacts.iter().find(|a| a.id == sword).unwrap();
    assert_eq!(moved_sword.sq, 3);
}

#[test]
fn red_rock_pulls_automatons_unless_immune_to_forced_movement() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let names = [
        "Clay Golem", "Crave Golem", "Driftwood Marrows", "Hemogolem", "I Am Colossus!",
        "Kairos the Archivist", "Purge Juggernaut", "Undertaker Engine", "Wicker Manikin",
    ];
    let ids = names.map(|name| {
        let owner = u8::from(name == "Undertaker Engine");
        put_automaton(&mut state, name, owner, 5, Region::Surface)
    });
    let talus = put_automaton(&mut state, "Iron Man Talus", 1, 0, Region::Surface);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, talus).sq, 0);
    assert_eq!(ids.map(|id| unit(&state, id).sq), [6; 9]);
}

#[test]
fn red_rock_chooses_one_step_for_an_automaton_and_its_equipment() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 1, 7, None);
    let golem = put_automaton(&mut state, "Clay Golem", 0, 0, Region::Surface);
    let other = put_automaton(&mut state, "Hemogolem", 0, 14, Region::Surface);
    put_artifact(&mut state, "Sword and Shield", 0, 14, Some(other));
    let step = |sq| Action::ChooseStep { dest: Some(Loc { sq, region: Region::Surface }) };
    act(&mut state, 0, Action::EndTurn);
    let reg = StaticScriptRegistry::build();
    assert_eq!(expand_actions_with(&state, 1, &reg), vec![step(1), step(5)]);
    act(&mut state, 1, step(5));
    assert_eq!(expand_actions_with(&state, 1, &reg), vec![step(9), step(13)]);
    act(&mut state, 1, step(13));
    assert_eq!(unit(&state, golem).sq, 5);
    assert_eq!(unit(&state, other).sq, 13);
    assert_eq!((state.artifacts[1].sq, state.artifacts[1].carried_by), (13, Some(other)));
}

#[test]
fn red_rock_pulls_animated_artifacts_even_when_they_change_back() {
    let mut state = realm();
    put_artifact(&mut state, "Tombstone Wardens", 0, 9, None);
    next_turn(&mut state, 0);
    put_artifact(&mut state, "Red Rock of Ravannis", 1, 7, None);
    state.sites[0] = Some(Site::played(card("Infusion Factory"), 0, 0));
    let sword = put_artifact(&mut state, "Sword and Shield", 0, 5, None);
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(unit(&state, sword).sq, 5);
    let wardens = card("Tombstone Wardens");
    assert!(state.units.iter().any(|u| u.card == wardens && u.sq == 9));
    act(&mut state, 1, Action::EndTurn);
    assert!(state.artifacts.iter().any(|a| a.id == sword && a.sq == 6));
    assert!(state.artifacts.iter().any(|a| a.card == wardens && a.sq == 8));
}

#[test]
fn red_rock_pulls_the_artifact_animated_by_poltergeist() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let sword = put_artifact(&mut state, "Sword and Shield", 1, 5, None);
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 5, Region::Surface);
    act(&mut state, 0, Action::ActivateAbility {
        source_id: ghost,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(sword) },
    });
    assert_eq!(unit(&state, sword).sq, 5);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, sword).sq, 6);
    assert_eq!(unit(&state, ghost).sq, 5);
}

fn freeze_automaton(state: &mut GameState, player: u8, id: u16) {
    let caster_id = state.players[player as usize].avatar_unit_id;
    let pond = if player == 0 { 1 } else { 18 };
    state.sites[pond] = Some(Site::played(card("Pond"), player, pond as u8));
    state.players[player as usize].hand.clear();
    state.players[player as usize].hand.push(card("Freeze"));
    state.gain_mana(player, 1);
    act(state, player, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: Some(id),
    });
    assert!(unit(state, id).is_disabled());
}

#[test]
fn red_rock_pulls_a_frozen_factory_automaton() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    state.sites[0] = Some(Site::played(card("Infusion Factory"), 0, 0));
    let sword = put_artifact(&mut state, "Sword and Shield", 1, 5, None);
    sorcery_engine::engine::check_state_based(&mut state);
    freeze_automaton(&mut state, 0, sword);
    act(&mut state, 0, Action::EndTurn);
    assert!(state.artifacts.iter().any(|a| a.id == sword && a.sq == 6));
}

#[test]
fn red_rock_pulls_a_frozen_poltergeist_automaton() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let sword = put_artifact(&mut state, "Sword and Shield", 1, 5, None);
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 5, Region::Surface);
    act(&mut state, 0, Action::ActivateAbility {
        source_id: ghost,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(sword) },
    });
    freeze_automaton(&mut state, 0, sword);
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, sword).sq, 6);
    assert_eq!(unit(&state, ghost).sq, 5);
}

#[test]
fn red_rock_pulls_frozen_tombstone_wardens() {
    let mut state = realm();
    put_artifact(&mut state, "Tombstone Wardens", 0, 14, None);
    next_turn(&mut state, 0);
    put_artifact(&mut state, "Red Rock of Ravannis", 1, 12, None);
    let wardens = card("Tombstone Wardens");
    let id = state.units.iter().find(|u| u.card == wardens).unwrap().id;
    freeze_automaton(&mut state, 1, id);
    act(&mut state, 1, Action::EndTurn);
    assert!(state.artifacts.iter().any(|a| a.card == wardens && a.sq == 13));
}

#[test]
fn red_rock_pulls_equipment_once_and_respects_forced_movement_immunity() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let carrier = put(&mut state, "Bosk Troll", 1, 5, Region::Surface);
    put_artifact(&mut state, "Sword and Shield", 1, 5, Some(carrier));
    put_artifact(&mut state, "Bull Whip", 1, 5, Some(carrier));
    let dragon = put(&mut state, "Talamh Dreig", 0, 9, Region::Surface);
    put_artifact(&mut state, "Flaming Sword", 0, 9, Some(dragon));
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, dragon).sq, 9);
    let sword = state.artifacts[3];
    assert_eq!((sword.sq, sword.carried_by), (8, None));
    assert_eq!(unit(&state, carrier).sq, 6);
    for gear in &state.artifacts[1..3] {
        assert_eq!((gear.sq, gear.carried_by), (6, Some(carrier)));
    }
}

// Codex, Move: "If there are multiple equally short paths, the controller chooses."
#[test]
fn red_rocks_controller_picks_between_equally_near_steps() {
    let step = |sq| Action::ChooseStep { dest: Some(Loc { sq, region: Region::Surface }) };
    for (carrier_to, loose_to) in [(1, 13), (5, 9), (5, 13)] {
        let mut state = realm();
        put_artifact(&mut state, "Red Rock of Ravannis", 1, 7, None);
        let carrier = put(&mut state, "Bosk Troll", 0, 0, Region::Surface);
        let sword = put_artifact(&mut state, "Sword and Shield", 0, 0, Some(carrier));
        let whip = put_artifact(&mut state, "Bull Whip", 0, 0, Some(carrier));
        let loose = put_artifact(&mut state, "Flaming Sword", 0, 14, None);
        act(&mut state, 0, Action::EndTurn);
        let reg = StaticScriptRegistry::build();
        assert_eq!(expand_actions_with(&state, 1, &reg), vec![step(1), step(5)], "the Rock's controller picks for the bearer once");
        act(&mut state, 1, step(carrier_to));
        assert_eq!(expand_actions_with(&state, 1, &reg), vec![step(9), step(13)]);
        act(&mut state, 1, step(loose_to));
        let at = |id| state.artifacts.iter().find(|a| a.id == id).map(|a| (a.sq, a.carried_by)).unwrap();
        assert_eq!(unit(&state, carrier).sq, carrier_to);
        assert_eq!((at(sword), at(whip)), ((carrier_to, Some(carrier)), (carrier_to, Some(carrier))));
        assert_eq!(at(loose), (loose_to, None));
    }
}

#[test]
fn red_rock_applies_tied_steps_to_the_same_artifacts_in_any_storage_order() {
    let mut base = realm();
    put_artifact(&mut base, "Red Rock of Ravannis", 0, 6, None);
    let helmet = put_artifact(&mut base, "Goswhit Helmet", 0, 12, None);
    let core = put_artifact(&mut base, "Amethyst Core", 0, 12, None);
    let mut reverse = base.clone();
    reverse.artifacts.reverse();
    for mut state in [base, reverse] {
        act(&mut state, 0, Action::EndTurn);
        for sq in [7, 11] {
            act(&mut state, 0, Action::ChooseStep { dest: Some(Loc { sq, region: Region::Surface }) });
        }
        let at = |id| state.artifacts.iter().find(|a| a.id == id).unwrap().sq;
        assert_eq!((at(helmet), at(core)), (7, 11));
    }
}

#[test]
fn red_rock_resolves_site_entry_and_cannot_pull_through_the_void() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    state.sites[6] = Some(Site::played(card("Bottomless Pit"), 0, 6));
    state.sites[8] = None;
    let carrier = put(&mut state, "Bosk Troll", 1, 5, Region::Surface);
    put_artifact(&mut state, "Sword and Shield", 1, 5, Some(carrier));
    put_artifact(&mut state, "Bull Whip", 1, 9, None);
    act(&mut state, 0, Action::EndTurn);
    assert!(state.unit_index(carrier).is_none());
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Bosk Troll")]);
    let sword = state.artifacts[1];
    assert_eq!((sword.sq, sword.carried_by), (6, None));
    assert_eq!(state.artifacts[2].sq, 9);
}

#[test]
fn red_rock_waits_for_the_opposing_bearer_to_resolve_troll_bridge() {
    use sorcery_engine::engine::HandChoice;
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    state.sites[6] = Some(Site::played(card("Troll Bridge"), 0, 6));
    let carrier = put(&mut state, "Bosk Troll", 1, 5, Region::Surface);
    put_artifact(&mut state, "Bull Whip", 1, 5, Some(carrier));
    let turn = state.turn;
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.turn, turn);
    assert_eq!(state.action_player(), 1);
    assert_eq!(unit(&state, carrier).sq, 6);
    act(&mut state, 1, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert!(state.unit_index(carrier).is_none());
    assert_eq!(state.turn, turn + 1);
    assert_eq!(state.artifacts[1].carried_by, None);
    assert_eq!(state.artifacts[1].sq, 6);
}

#[test]
fn red_rock_uses_connected_edges_without_crossing_regions() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 5, None);
    put_artifact(&mut state, "Magellan Globe", 1, 9, None);
    put_artifact(&mut state, "Bull Whip", 1, 9, None);
    state.artifacts[2].region = Region::Underground;
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(state.artifacts[1].sq, 5);
    assert_eq!(state.artifacts[2].sq, 9);
}

#[test]
fn red_rock_stops_carrying_even_when_an_item_cannot_be_dropped() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let carrier = put(&mut state, "Bosk Troll", 1, 6, Region::Surface);
    put_artifact(&mut state, "Blade of Thorns", 1, 6, Some(carrier));
    let underground = put(&mut state, "Cave Trolls", 1, 7, Region::Underground);
    put_artifact(&mut state, "Bull Whip", 1, 7, Some(underground));
    state.artifacts[2].region = Region::Underground;
    act(&mut state, 0, Action::EndTurn);
    assert_eq!(unit(&state, carrier).sq, 7);
    let blade = state.artifacts[1];
    assert_eq!((blade.sq, blade.carried_by), (7, None));
    assert_eq!(state.artifacts[2].carried_by, Some(underground));
}

#[test]
fn red_rock_only_blocks_picking_up_artifacts_at_its_location() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let above = put(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let below = put(&mut state, "Cave Trolls", 0, 7, Region::Underground);
    let whip = put_artifact(&mut state, "Bull Whip", 0, 7, None);
    let sword = put_artifact(&mut state, "Sword and Shield", 0, 7, None);
    state.artifacts[2].region = Region::Underground;
    let choices = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(!choices.contains(&Action::PickUp { unit_id: above, artifact_id: whip }));
    act(&mut state, 0, Action::PickUp { unit_id: below, artifact_id: sword });
    assert_eq!(state.artifacts[2].carried_by, Some(below));
}

#[test]
fn red_rock_allows_carrying_minions_at_its_location() {
    let mut state = realm();
    put_artifact(&mut state, "Red Rock of Ravannis", 0, 7, None);
    let carrier = put(&mut state, "Bodach Bogeyman", 0, 7, Region::Surface);
    let victim = put(&mut state, "Foot Soldier", 1, 8, Region::Surface);
    let units = 1 << state.unit_index(victim).unwrap();
    act(&mut state, 0, Action::PickUpCargo { unit_id: carrier, artifacts: 0, units });
    assert_eq!(unit(&state, victim).carried_by, Some(carrier));
}

#[test]
fn the_immortal_throne_counts_a_site_as_a_card_that_costs_0() {
    let mut state = realm();
    put_artifact(&mut state, "The Immortal Throne", 0, 0, None);
    for sq in [11, 12, 13] {
        state.sites[sq] = None;
    }
    state.players[0].hand = vec![card("Pond"), card("Pond")];
    state.players[0].spellbook = vec![card("Firebolts"); 3].into();
    for draws in [true, false] {
        state.units.iter_mut().for_each(|unit| unit.tapped = false);
        let play = state.actions(Player::P0).into_iter()
            .find(|action| matches!(action, Action::AvatarPlaySite { .. })).expect("a site to play");
        act(&mut state, 0, play);
        assert_eq!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 0 }), draws, "level 0, then level 1");
        if draws {
            act(&mut state, 0, Action::DeclareDrawSplit { sites: 0 });
            act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
        }
    }
}

// The Throne's draw waits for the player. The site play has to go on after it.
#[test]
fn a_site_play_finishes_after_the_immortal_throne_draws() {
    let draw = |state: &mut GameState| {
        act(state, 0, Action::DeclareDrawSplit { sites: 0 });
        act(state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
        assert!(!state.has_pending_response());
    };
    let ready = |avatar| {
        let mut state = realm();
        put_artifact(&mut state, "The Immortal Throne", 0, 0, None);
        let at = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[at].card = card(avatar);
        state.players[0].spellbook = vec![card("Firebolts"); 5].into();
        for sq in [1, 11, 12, 13] {
            state.sites[sq] = None;
        }
        (state, at)
    };

    let (mut state, at) = ready("Pathfinder");
    state.players[0].atlas.push(card("Pond"));
    let play = state.actions(Player::P0).into_iter()
        .find(|action| matches!(action, Action::AvatarPlayAtlasSite { .. })).expect("a site to play");
    let Action::AvatarPlayAtlasSite { sq } = play else { unreachable!() };
    assert_ne!(state.units[at].sq, sq);
    act(&mut state, 0, play);
    draw(&mut state);
    assert_eq!(state.units[at].sq, sq, "Pathfinder moves to the site he played");

    let (mut state, _) = ready("Battlemage");
    state.players[0].hand = vec![card("Reed Cord Measurer"), card("Pond"), card("Reed Cord Measurer"), card("Pond")];
    state.gain_mana(0, 20);
    let sq = state.sites.iter().flatten().find(|site| site.controller == 0).unwrap().sq;
    for _ in 0..2 {
        state.artifacts.clear();
        put_artifact(&mut state, "The Immortal Throne", 0, 0, None);
        act(&mut state, 0, Action::CastMinion { hand_idx: 0, sq, region: Region::Surface });
        let play = state.actions(Player::P0).into_iter()
            .find(|action| matches!(action, Action::AvatarPlaySite { .. })).expect("a site to play");
        act(&mut state, 0, play);
        draw(&mut state);
    }
}

#[test]
fn the_immortal_throne_counts_the_site_that_sow_the_earth_plays() {
    let mut state = realm();
    put_artifact(&mut state, "The Immortal Throne", 0, 0, None);
    state.sites[7] = None;
    state.players[0].atlas.push(card("Pond"));
    state.players[0].spellbook = vec![card("Firebolts"); 3].into();
    state.players[0].hand = vec![card("Sow the Earth")];
    state.gain_mana(0, 9);
    act(&mut state, 0, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
    assert_eq!(state.sites[7].unwrap().card, card("Pond"));
    assert!(state.actions(Player::P0).contains(&Action::DeclareDrawSplit { sites: 0 }));
}

#[test]
fn the_immortal_throne_levels_up_on_matching_cost_and_wins_at_eight() {
    let mut state = realm();
    state.players[1].atlas.push(card("Pond"));
    state.sites[0] = Some(Site::played(card("Pillar of Zeiros"), 0, 0));
    state.sites[1] = Some(Site::played(card("Pillar of Zeiros"), 0, 1));
    state.sites[2] = Some(Site::played(card("Pillar of Zeiros"), 1, 2));
    state.sites[3] = Some(Site::played(card("Pillar of Zeiros"), 1, 3));
    put_artifact(&mut state, "The Immortal Throne", 0, 0, None);
    state.players[1].spellbook = vec![card("Firebolts"); 10].into();
    state.sites[4] = Some(Site::played(card("Active Volcano"), 0, 4));
    state.sites[5] = Some(Site::played(card("Windmill"), 0, 5));
    let guests = ["Wild Boars", "Bosk Troll", "Ogre Goons", "Brown Bears",
        "Amazon Warriors", "Wyvern", "Highland Clansmen"];
    state.players[0].hand.extend(guests.map(card));
    state.gain_mana(0, 35);
    state.players[1].hand.push(card("Valor")); // cost 0
    let attacker = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let defender = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let p1_avatar = state.players[1].avatar_unit_id;

    act(
        &mut state,
        0,
        Action::AttackSite {
            attacker_id: attacker,
            sq: 2,
        },
    );
    let def_idx = state.unit_index(defender).unwrap();
    act(
        &mut state,
        1,
        Action::Defend {
            units: 1 << def_idx,
        },
    );
    act(
        &mut state,
        1,
        Action::CastResponse { source: CastSource::Hand(0), caster_id: p1_avatar, target: ResponseTarget::Defender(defender) },
    );
    assert!(state.players[1].hand.is_empty());
    assert!(state.actions(Player::P1).contains(&Action::DeclareDrawSplit { sites: 0 }));
    assert!(state.actions(Player::P1).contains(&Action::DeclareDrawSplit { sites: 1 }));
    act(&mut state, 1, Action::DeclareDrawSplit { sites: 0 });
    act(&mut state, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
    assert_eq!(state.players[1].hand, vec![card("Firebolts")]);
    for guest in guests {
        let index = state.players[0].hand.iter().position(|&id| id == card(guest)).unwrap();
        act(&mut state, 0, Action::CastMinion { hand_idx: index.try_into().unwrap(), sq: 6, region: Region::Surface });
        assert_eq!(state.winner, None);
        act(&mut state, 0, Action::DeclareDrawSplit { sites: 0 });
        act(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
    assert_eq!(state.players[0].hand, vec![card("Firebolts"); 7]);
    assert_eq!(state.winner, Some(0));
    assert_eq!(state.phase, Phase::Over);
    for player in 0..=1 {
        assert!(state.actions(Player::try_from(player).unwrap()).is_empty());
    }
}

#[test]
fn avatar_of_fire_casts_fire_sites_in_hand_as_fireballs() {
    let mut state = realm_with_avatars("Avatar of Fire", "Sorcerer");
    state.sites[1] = Some(Site::played(card("Active Volcano"), 0, 1)); // FF
    state.players[0].hand.push(card("Active Volcano"));
    state.gain_mana(0, 10);
    let p0_avatar = state.players[0].avatar_unit_id;
    let enemy = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);

    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: p0_avatar, target_sq: None, target_unit: None,
    };
    assert!(!state.actions(Player::P0).contains(&cast));
    assert_eq!(sorcery_engine::cards::named::Fireball, card("Fireball"));
    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: p0_avatar,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert!(state.actions(Player::P0).contains(&cast));
    act(&mut state, 0, cast);
    act(
        &mut state,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    );
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn frost_mage_encases_nearby_minion_with_thresholds_and_prevents_damage() {
    let mut state = realm_with_avatars("Frost Mage", "Sorcerer");
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.sites[2] = Some(Site::played(card("Windmill"), 0, 2));
    state.sites[3] = Some(Site::played(card("Stream"), 0, 3));
    state.sites[4] = Some(Site::played(card("Stream"), 0, 4));
    state.gain_mana(0, 10);
    let p0_avatar = state.players[0].avatar_unit_id;
    let enemy = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: p0_avatar,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
        },
    );
    assert!(unit(&state, enemy).is_disabled());

    let ctx = sorcery_engine::effects::EffectCtx {
        source_card: card("Firebolts"),
        source_unit: None,
        controller: 0,
        sq: 1,
        region: Region::Surface,
        target_unit: Some(enemy),
        target_sq: None,
    };
    sorcery_engine::effects::deal_damage_from_effect(&mut state, &ctx, [(enemy, 3)]);
    assert_eq!(unit(&state, enemy).damage, 0);

    // Expires at start of Frost Mage's next turn
    next_turn(&mut state, 0);
    next_turn(&mut state, 1);
    assert!(!unit(&state, enemy).is_disabled());
}

#[test]
fn flamecaller_banishes_dead_fire_minions_to_shoot_sum_fire_projectile() {
    let mut state = realm_with_avatars("Flamecaller", "Sorcerer");
    let p0_avatar = state.players[0].avatar_unit_id;
    state.players[0].cemetery.push(card("Vile Imp")); // 1 F
    state.players[0].cemetery.push(card("Ignis Rex")); // 3 F
    let enemy = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);

    act(&mut state, 0, Action::activate(p0_avatar, Activation::Aim(CardinalDirection::East)));
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn sorcerer_taps_to_draw_spell() {
    let mut state = realm_with_avatars("Sorcerer", "Sorcerer");
    let p0_avatar = state.players[0].avatar_unit_id;
    state.sites[0] = Some(Site::played(card("Windmill"), 0, 0));
    state.sites[1] = Some(Site::played(card("Windmill"), 0, 1));
    state.sites[3] = Some(Site::played(card("Pillar of Zeiros"), 0, 3));
    state.sites[4] = Some(Site::played(card("Pillar of Zeiros"), 0, 4));
    state.players[0].spellbook.push(card("Firebolts"));

    let draw = Action::ActivateAbility {
        source_id: p0_avatar,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    };
    let mut direct = state.clone();
    assert!(direct.actions(Player::P0).contains(&draw));
    direct.apply(Player::P0, draw).unwrap();
    assert!(!direct.actions(Player::P0).contains(&draw));
    act(&mut state, 0, draw);
    assert_eq!(format!("{direct:?}"), format!("{state:?}"));
    assert!(unit(&state, p0_avatar).tapped);
    assert_eq!(state.players[0].hand, vec![card("Firebolts")]);
}

#[test]
fn necromancer_pays_one_to_summon_skeleton_once_per_turn() {
    let mut state = realm_with_avatars("Necromancer", "Sorcerer");
    let p0_avatar = state.players[0].avatar_unit_id;
    let base_mana = state.available_mana(0);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: p0_avatar,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
        },
    );
    assert_eq!(state.available_mana(0), base_mana - 1);
    assert!(state.units.iter().any(|u| u.card.def().name == "Skeleton" && u.sq == 0));
}

#[test]
fn savior_pays_one_to_ward_minion_summoned_this_turn() {
    let mut state = realm_with_avatars("Savior", "Sorcerer");
    let p0_avatar = state.players[0].avatar_unit_id;
    state.gain_mana(0, 2);
    let ally = summon_token_at(&mut state, "Foot Soldier", 0, 2, Region::Surface).unwrap();

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: p0_avatar,
            ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(ally) },
        },
    );
    assert!(unit(&state, ally).ward);
}

#[test]
fn waveshaper_floods_site_near_water_body_and_taps_non_submerged() {
    let mut state = realm_with_avatars("Waveshaper", "Sorcerer");
    state.sites[0] = Some(Site::played(card("Stream"), 0, 0));
    let p0_avatar = state.players[0].avatar_unit_id;
    let enemy = put(&mut state, "Foot Soldier", 1, 1, Region::Surface);
    let oversized = put(&mut state, "Mountain Giant", 1, 0, Region::Surface);

    act(
        &mut state,
        0,
        Action::ActivateAbility {
            source_id: p0_avatar,
            ability: Activation::Printed { slot: 0, target_sq: Some(1), target_unit: None },
        },
    );
    assert!(unit(&state, enemy).tapped);
    assert!(unit(&state, oversized).tapped, "part of it is there");
}

#[test]
fn witch_curses_enemy_avatar_for_spell_cost_life_loss_or_power() {
    let mut state = realm_with_avatars("Witch", "Sorcerer");
    let witch = state.players[0].avatar_unit_id;
    let enemy = state.players[1].avatar_unit_id;

    act(
        &mut state,
        0,
        Action::activate(witch, Activation::ApplyPenalty {
            target_id: enemy,
            penalty: Penalty::LifeLoss,
        }),
    );
    assert_eq!(state.avatar_of(1).unwrap().life, 18);
}

#[test]
fn wardens_preserve_both_forms_when_ids_run_out() {
    let mut state = realm();
    put_artifact(&mut state, "Tombstone Wardens", 0, 2, None);
    put_artifact(&mut state, "Tombstone Wardens", 0, 3, None);
    let original = state.artifacts.last().unwrap().id;
    state.next_id = u16::MAX;
    next_turn(&mut state, 0);
    assert!(state.artifacts.iter().any(|a| a.id == original));
    next_turn(&mut state, 1);
    assert_eq!(unit(&state, u16::MAX).sq, 2);
}

#[test]
fn launch_choices_preserve_helper_payment_and_square_order_in_both_seats() {
    for player in [0u8, 1] {
        for name in ["Corpse Catapult", "Payload Trebuchet"] {
            let mut state = realm();
            state.active_player = player;
            let [bearer, first, tired, last] =
                [(); 4].map(|_| put(&mut state, "Foot Soldier", player, 7, Region::Surface));
            let tired_slot = state.unit_index(tired).unwrap();
            state.units[tired_slot].tapped = true;
            let rival = put(&mut state, "Foot Soldier", 1 - player, 7, Region::Surface);
            let source = put_artifact(&mut state, name, player, 7, Some(bearer));
            let own = &mut state.players[player as usize];
            own.cemetery
                .extend(["Bosk Troll", "Zap!", "Bosk Troll"].map(card));
            own.hand.extend(["Valley", "Steppe", "Valley"].map(card));
            state.players[(1 - player) as usize]
                .cemetery
                .push(card("Root Spider"));

            let banish = LaunchCost::Banish { owner: player };
            let discard = LaunchCost::Discard;
            let (costs, wrong) = if name == "Corpse Catapult" {
                (
                    [
                        (banish, 0),
                        (banish, 2),
                        (LaunchCost::Banish { owner: 1 - player }, 0),
                    ],
                    discard,
                )
            } else {
                ([(discard, 0), (discard, 1), (discard, 2)], banish)
            };
            let launch = |helper_id, cost, index, sq| {
                Action::activate(
                    source,
                    Activation::LaunchAt {
                        helper_id,
                        cost,
                        index,
                        sq,
                    },
                )
            };
            let mut expected = Vec::new();
            for helper in [first, last] {
                for (cost, index) in costs {
                    for sq in (0..15).chain(16..19) {
                        expected.push(launch(helper, cost, index, sq));
                    }
                }
            }
            let offered: Vec<_> = state.actions(Player::try_from(player).unwrap()).into_iter().filter(|a| {
                matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == source)
            }).collect();
            assert_eq!(offered, expected);
            for action in offered {
                state.clone().apply(Player::try_from(player).unwrap(), action).unwrap();
            }

            let before = format!("{state:?}");
            let cost = costs[0].0;
            for illegal in [
                launch(bearer, cost, 0, 7),
                launch(tired, cost, 0, 7),
                launch(rival, cost, 0, 7),
                launch(first, cost, usize::MAX, 7),
                launch(first, wrong, 0, 7),
                launch(first, cost, 0, 15),
                launch(first, cost, 0, u8::MAX),
                launch(first, LaunchCost::Banish { owner: 2 }, 0, 7),
                Action::activate(
                    source,
                    Activation::WithUnit {
                        unit_id: first,
                        target_id: rival,
                    },
                ),
            ] {
                assert!(state.apply(Player::try_from(player).unwrap(), illegal).is_err());
                assert_eq!(format!("{state:?}"), before);
            }
        }
    }
}

#[test]
fn launch_preserves_helper_and_cost_independently_of_the_destination() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let other = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let helper = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let source = put_artifact(&mut state, "Corpse Catapult", 0, 2, Some(bearer));
    state.players[0].cemetery.push(card("Foot Soldier"));
    state.players[1].cemetery.extend([card("Amazon Warriors"), card("Zap!"), card("Foot Soldier")]);
    let enemy = put(&mut state, "Bosk Troll", 1, 5, Region::Surface);
    let launch = |helper_id, owner, index| Action::activate(source, Activation::LaunchAt {
        helper_id, sq: 5, cost: LaunchCost::Banish { owner }, index,
    });
    let choices = state.actions(Player::P0);
    for ally in [other, helper] {
        for (owner, index) in [(0, 0), (1, 0), (1, 2)] {
            assert!(choices.contains(&launch(ally, owner, index)));
        }
    }
    for invalid in [
        launch(bearer, 1, 0),
        launch(helper, 1, 1),
        launch(helper, 2, 0),
        Action::activate(source, Activation::LaunchAt {
            helper_id: helper, sq: 5, cost: LaunchCost::Discard, index: 0,
        }),
    ] {
        assert!(state.apply(Player::P0, invalid).is_err());
        assert_eq!(state.actions(Player::P0), choices);
    }
    act(&mut state, 0, launch(helper, 1, 0));
    assert!(unit(&state, bearer).tapped && unit(&state, helper).tapped);
    assert!(!unit(&state, other).tapped);
    assert!(state.unit_index(enemy).is_none());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Foot Soldier")]);
    assert_eq!(state.players[1].banished.as_slice(), [card("Amazon Warriors")]);
}

#[test]
fn elemental_projectile_uses_swapped_payment_and_fire_prevention_at_impact() {
    for (victim, damage, gain) in [
        ("Brown Bears", 4, 0),
        ("Ignis Rex", 0, 0),
        ("Askelon Phoenix", 0, 1),
        ("Lava Salamander", 4, 0),
    ] {
        let mut state = realm_with_avatars("Flamecaller", "Sorcerer");
        state.sites[5] = Some(Site::played(card("Mismanaged Mortuary"), 0, 5));
        let source = state.players[0].avatar_unit_id;
        let shot = Action::activate(source, Activation::Aim(CardinalDirection::East));
        state.players[0].cemetery.push(card("Vile Imp"));
        assert!(!state.actions(Player::P0).contains(&shot));
        let enemy = put(&mut state, victim, 1, 2, Region::Surface);
        let slot = state.unit_index(enemy).unwrap();
        state.units[slot].power_mod = 5;
        state.players[1].cemetery.extend([
            card("Vile Imp"), card("Blink"), card("Bosk Troll"), card("Ignis Rex"),
        ]);
        act(&mut state, 0, shot);
        assert_eq!(unit(&state, enemy).damage, damage, "{victim}");
        assert_eq!(unit(&state, enemy).temp_power, gain, "{victim}");
        assert!(unit(&state, source).tapped);
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Vile Imp")]);
        assert_eq!(state.players[1].cemetery.as_slice(), [card("Blink"), card("Bosk Troll")]);
        assert_eq!(state.players[1].banished, [card("Vile Imp"), card("Ignis Rex")]);
    }
}

#[test]
fn elemental_projectile_obeys_copse_and_cannot_hit_through_it() {
    let mut state = realm_with_avatars("Flamecaller", "Sorcerer");
    state.sites[1] = Some(Site::played(card("Impenetrable Copse"), 1, 1));
    let source = state.players[0].avatar_unit_id;
    state.players[0].cemetery.push(card("Vile Imp"));
    let enemy = put(&mut state, "Brown Bears", 1, 2, Region::Surface);
    act(&mut state, 0, Action::activate(source, Activation::Aim(CardinalDirection::East)));
    assert_eq!(unit(&state, enemy).damage, 0);
    assert_eq!(state.players[0].banished, [card("Vile Imp")]);
    assert!(state.players[0].cemetery.is_empty());
}

#[test]
fn frost_mage_pays_before_ward_and_can_freeze_a_warded_ally() {
    for controller in [1, 0] {
        let mut state = realm_with_avatars("Frost Mage", "Sorcerer");
        for (sq, site) in [(1, "Windmill"), (2, "Windmill"), (3, "Stream"), (4, "Stream")] {
            state.sites[sq] = Some(Site::played(card(site), 0, sq as u8));
        }
        state.gain_mana(0, 10);
        let avatar = state.players[0].avatar_unit_id;
        let target = put(&mut state, "Foot Soldier", controller, 1, Region::Surface);
        let index = state.unit_index(target).unwrap();
        state.units[index].ward = true;
        let action = Action::activate(avatar, Activation::Printed {
            slot: 0, target_sq: None, target_unit: Some(target),
        });
        let mana = state.available_mana(0);
        act(&mut state, 0, action);
        assert_eq!(state.available_mana(0), mana - 2);
        assert!(!state.actions(Player::P0).contains(&action));
        assert_eq!(state.units[index].is_disabled(), controller == 0);
        if controller == 1 {
            assert!(!state.units[index].ward);
        }
    }
}

fn offered_fire_site() -> (GameState, Action) {
    let mut state = realm_with_avatars("Avatar of Fire", "Sorcerer");
    state.sites[1] = Some(Site::played(card("Active Volcano"), 0, 1));
    state.players[0].hand.push(card("Active Volcano"));
    state.gain_mana(0, 10);
    let caster_id = state.players[0].avatar_unit_id;
    let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None };
    assert!(!state.actions(Player::P0).contains(&action));
    act(&mut state, 0, Action::activate(caster_id, Activation::Printed {
        slot: 0, target_sq: None, target_unit: None,
    }));
    assert!(state.actions(Player::P0).contains(&action));
    (state, action)
}

#[test]
fn transformed_hand_site_offers_use_the_cast_spell_for_the_policy_and_host() {
    let (state, action) = offered_fire_site();
    let view = sorcery_engine::ecs::observation::observe_for_policy(
        &state, 0u8.try_into().unwrap(), &StaticScriptRegistry::build(),
    );
    assert!(view.visible_choices.contains(&action));
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 0, action), Some(card("Fireball")));
    assert_eq!(state.players[0].hand.as_slice(), &[card("Active Volcano")]);
}

#[test]
fn a_site_cast_as_magic_keeps_its_physical_identity_after_the_projectile() {
    let (mut state, action) = offered_fire_site();
    let target = put(&mut state, "Foot Soldier", 1, 2, Region::Surface);
    let before = state.available_mana(0);
    act(&mut state, 0, action);
    assert_eq!(state.available_mana(0), before - 4);
    assert!(state.players[0].hand.is_empty());
    assert!(state.players[0].cemetery.is_empty());
    act(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::East });
    assert!(state.unit_index(target).is_none());
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Active Volcano")]);
}

#[test]
fn alternate_spell_offers_deduplicate_by_payment_card_and_return_it_on_a_miss() {
    let (mut state, _) = offered_fire_site();
    state.players[0].hand.extend([
        card("Fireball"), card("Active Volcano"), card("River of Flame"), card("Valley"),
    ]);
    let cast = |hand_idx| Action::CastMagic {
        hand_idx,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    };
    let offers = state.actions(Player::P0);
    for idx in 0..5 {
        assert_eq!(offers.contains(&cast(idx)), matches!(idx, 0 | 1 | 3));
    }
    let river = cast(3);
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 0, river), Some(card("Fireball")));
    act(&mut state, 0, river);
    act(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::West });
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("River of Flame")]);
    assert_eq!(state.players[0].hand.as_slice(), &[
        card("Active Volcano"), card("Fireball"), card("Active Volcano"), card("Valley"),
    ]);
}

#[test]
fn site_spellcaster_can_launch_the_site_in_hand_as_a_spell() {
    let (mut state, _) = offered_fire_site();
    state.sites[7] = Some(Site::played(card("River of Flame"), 0, 7));
    let cast = Action::CastSiteMagic {
        hand_idx: 0, sq: 7, region: Region::Underground, target_sq: None,
    };
    assert!(state.actions(Player::P0).contains(&cast));
    assert_eq!(sorcery_engine::engine::offered_spell(&state, 0, cast), Some(card("Fireball")));
    act(&mut state, 0, cast);
    act(&mut state, 0, Action::ChooseDirection { direction: CardinalDirection::East });
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Active Volcano")]);
}

#[test]
fn thrown_artifact_lands_at_the_chosen_portion_of_an_oversized_minion() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let spear = put_artifact(&mut state, "Spear of Destiny", 0, 2, Some(foot));
    let giant = put(&mut state, "Mountain Giant", 1, 6, Region::Surface);
    let throw = |sq, region| Action::activate(spear, Activation::UnitAt {
        unit_id: giant,
        at: sorcery_engine::grid::Loc { sq, region },
    });
    let offers = state.actions(Player::P0);
    for sq in [6, 7, 11, 12] {
        assert!(offers.contains(&throw(sq, Region::Surface)));
        let mut branch = state.clone();
        act(&mut branch, 0, throw(sq, Region::Surface));
        assert!(branch.unit_index(giant).is_none());
        assert!(unit(&branch, foot).tapped);
        let item = &branch.artifacts[0];
        assert_eq!((item.sq, item.region, item.carried_by), (sq, Region::Surface, None));
    }
    for illegal in [
        throw(8, Region::Surface),
        throw(255, Region::Surface),
        throw(6, Region::Underground),
        Action::activate(spear, Activation::Printed {
            slot: 0, target_sq: None, target_unit: Some(giant),
        }),
    ] {
        assert!(!offers.contains(&illegal));
        assert!(state.apply(Player::P0, illegal).is_err());
    }
    assert!(!unit(&state, foot).tapped);
    assert_eq!(state.artifacts[0].carried_by, Some(foot));
}

#[test]
fn ward_prevents_control_but_the_bearer_still_sacrifices_the_potion() {
    let mut state = realm();
    let foot = put(&mut state, "Foot Soldier", 0, 2, Region::Surface);
    let potion = put_artifact(&mut state, "Love Potion", 0, 2, Some(foot));
    let target = put(&mut state, "Bosk Troll", 1, 2, Region::Surface);
    let i = state.unit_index(target).unwrap();
    state.units[i].ward = true;
    act(&mut state, 0, Action::activate(potion, Activation::Printed {
        slot: 0,
        target_sq: None,
        target_unit: Some(target),
    }));
    assert_eq!(unit(&state, target).controller, 1);
    assert!(!unit(&state, target).ward);
    assert!(state.players[0].cemetery.contains(&card("Love Potion")));
    assert!(state.artifacts.is_empty());
}

#[test]
fn hemogoblet_sacrifices_through_ward_and_records_effective_power_when_filled() {
    let mut state = realm();
    let goblet = carried_goblet(&mut state);
    let victim = put(&mut state, "Bosk Troll", 0, 2, Region::Surface);
    let i = state.unit_index(victim).unwrap();
    state.units[i].ward = true;
    state.units[i].temp_power = 2;
    let fill = Action::activate(goblet, Activation::StorePower { unit_id: victim });
    act(&mut state, 0, fill);
    assert!(state.unit_index(victim).is_none());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Bosk Troll")]);
    next_turn(&mut state, 0);
    next_turn(&mut state, 1);
    let mana = state.available_mana(0);
    act(&mut state, 0, Action::activate(goblet, Activation::SpendPower(PowerGain::Mana)));
    assert_eq!(state.available_mana(0), mana + 5);
}

#[test]
fn a_sacrificed_prince_still_resolves_his_deathrite() {
    for other_mortal in [false, true] {
        let mut state = realm();
        let goblet = carried_goblet(&mut state);
        let prince = put(&mut state, "Crown Prince", 0, 2, Region::Surface);
        if other_mortal {
            put(&mut state, "Foot Soldier", 0, 3, Region::Surface);
        }
        act(&mut state, 0, Action::activate(goblet, Activation::StorePower { unit_id: prince }));
        assert!(state.unit_index(prince).is_none());
        let p = &state.players[0];
        assert_eq!(p.hand.contains(&card("Crown Prince")), other_mortal);
        assert_eq!(p.cemetery.contains(&card("Crown Prince")), !other_mortal);
    }
}

#[test]
fn hostile_equipment_breaks_ward_and_lands_unattached_at_its_target() {
    let mut s = realm();
    let id = put(&mut s, "Foot Soldier", 1, 7, Region::Surface);
    let slot = s.unit_index(id).unwrap();
    s.units[slot].ward = true;
    s.players[0].hand.push(card("Iron Shackles"));
    s.gain_mana(0, 10);
    let before = s.available_mana(0);
    let action = Action::CastCarriedArtifact { hand_idx: 0, unit_id: id };
    assert!(s.actions(Player::P0).contains(&action));
    s.apply(Player::P0, action).unwrap();
    assert_eq!(s.available_mana(0), before - 3);
    assert!(!unit(&s, id).ward);
    assert!(!unit(&s, id).is_disabled());
    assert!(s.players[0].hand.is_empty());
    assert_eq!(s.artifacts.len(), 1);
    let a = s.artifacts[0];
    assert_eq!((a.carried_by, a.sq, a.region), (None, 7, Region::Surface));
}

#[test]
fn targeted_conjuring_needs_a_spellcaster_in_the_bearers_region() {
    let mut s = realm();
    let id = put(&mut s, "Bosk Troll", 1, 7, Region::Underground);
    s.players[0].hand.push(card("Iron Shackles"));
    s.gain_mana(0, 10);
    let action = Action::CastCarriedArtifact { hand_idx: 0, unit_id: id };
    assert!(!s.actions(Player::P0).contains(&action));
    assert!(s.apply(Player::P0, action).is_err());
    let caster = put(&mut s, "Apprentice Wizard", 0, 8, Region::Underground);
    let slot = s.unit_index(caster).unwrap();
    s.units[slot].extra_keywords.0 |= sorcery_engine::cards::Keywords::BURROWING;
    let from_below = Action::CastSpell {
        caster_id: caster,
        source: CastSource::Hand(0),
        target: sorcery_engine::engine::CastTarget::CarriedArtifact { unit_id: id },
    };
    assert!(!s.actions(Player::P0).contains(&action));
    assert!(s.actions(Player::P0).contains(&from_below));
    s.apply(Player::P0, from_below).unwrap();
    assert_eq!(s.artifacts[0].region, Region::Underground);
}

#[test]
fn allied_prevention_totals_one_simultaneous_group_per_artifact() {
    use sorcery_engine::effects::deal_damage_simultaneously;
    for simultaneous in [false, true] {
        let mut s = realm();
        let left = put_artifact(&mut s, "Makeshift Barricade", 0, 6, None);
        let right = put_artifact(&mut s, "Makeshift Barricade", 0, 7, None);
        let ids = [6, 7, 6, 7, 6].map(|sq| put(&mut s, "Foot Soldier", 0, sq, Region::Surface));
        if simultaneous {
            deal_damage_simultaneously(&mut s, &ids, 1);
        } else {
            for &id in &ids {
                deal_damage_simultaneously(&mut s, &[id], 1);
            }
        }
        assert!(ids.iter().all(|&id| unit(&s, id).damage == 0));
        assert_eq!(s.artifacts.iter().any(|a| a.id == left), !simultaneous);
        assert!(s.artifacts.iter().any(|a| a.id == right));
        assert_eq!(s.players[0].cemetery.contains(&card("Makeshift Barricade")), simultaneous);
    }
}

#[test]
fn a_breaking_barrier_still_protects_the_whole_group_in_either_order() {
    for reverse in [false, true] {
        let mut s = realm();
        put_artifact(&mut s, "Makeshift Barricade", 0, 6, None);
        let a = put(&mut s, "Bosk Troll", 0, 6, Region::Surface);
        let b = put(&mut s, "Bosk Troll", 0, 6, Region::Surface);
        let c = put(&mut s, "Bosk Troll", 1, 6, Region::Surface);
        let mut hits = [(a, 3), (b, 1), (c, 1)];
        if reverse { hits.reverse(); }
        sorcery_engine::effects::deal_damage_from(&mut s, card("Minor Explosion"), hits);
        assert_eq!((unit(&s, a).damage, unit(&s, b).damage, unit(&s, c).damage), (0, 0, 1));
        assert!(s.artifacts.is_empty());
    }
}

#[test]
fn strikes_on_sites_limit_life_loss_from_nearby_attackers() {
    for near in [false, true] {
        let mut s = realm();
        s.sites[7] = Some(Site::played(card("Valley"), 1, 7));
        let id = put(&mut s, "Foot Soldier", 0, 7, Region::Surface);
        let slot = s.unit_index(id).unwrap();
        s.units[slot].power_mod = 4;
        put_artifact(&mut s, "Golden Harp", 1, if near { 6 } else { 9 }, None);
        let before = s.avatar_of(1).unwrap().life;
        s.apply(Player::P0, Action::AttackSite { attacker_id: id, sq: 7 }).unwrap();
        if s.actions(Player::P1).contains(&Action::Defend { units: 0 }) {
            s.apply(Player::P1, Action::Defend { units: 0 }).unwrap();
        }
        assert_eq!(s.avatar_of(1).unwrap().life, before - if near { 2 } else { 5 });
    }
}
