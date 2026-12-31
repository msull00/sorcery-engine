use sorcery_engine::engine::SlotOrder;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::SiteSelection;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::{NoopRegistry, TraceHit};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};

/// Golden Dawn: deal each card to the first site offered.
fn deal<R: sorcery_engine::effects::ScriptRegistry>(state: &mut GameState, registry: &R) -> Vec<sorcery_engine::effects::TraceHit> {
    let mut trace = vec![];
    while let Some(site) = sorcery_engine::actions::expand_actions_with(state, 0, registry)
        .into_iter().find(|action| matches!(action, Action::ChooseSquare { .. }))
    {
        sorcery_engine::engine::apply_action_with::<true, _>(state, 0, site, registry, &mut trace).unwrap();
    }
    trace
}

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatars: [&str; 2]) -> GameState {
    let decks = avatars.map(|avatar| DeckSpec {
        avatar: card(avatar),
        spellbook: Vec::new(),
        atlas: Vec::new(),
        collection: Vec::new(),
    });
    let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    state
}

#[track_caller]
fn act(state: &mut GameState, player: u8, action: Action) -> Vec<TraceHit> {
    assert!(
        expand_actions_with(state, player, &NoopRegistry).contains(&action),
        "not offered: {action:?}"
    );
    let mut hits = vec![];
    apply_action_with::<true, _>(state, player, action, &NoopRegistry, &mut hits)
        .unwrap_or_else(|error| panic!("{action:?}: {error}"));
    hits
}

// R02y: Winter River
const KEEP: Action = Action::ChooseBottom { bottom: false };
const BOTTOM: Action = Action::ChooseBottom { bottom: true };

#[test]
fn winter_river_tracks_the_private_deck_ends_after_each_choice() {
    let spells = [card("Research"), card("Zap!"), card("Blink")];
    for bottom in [false, true] {
        let mut state = realm(["Pathfinder", "Avatar of Air"]);
        let sq = state.avatar_of(0).unwrap().sq + 5;
        state.sites[usize::from(sq)] = None;
        state.players[0].atlas.push(card("Winter River"));
        state.players[0].spellbook.extend(spells);
        act(&mut state, 0, Action::AvatarPlayAtlasSite { sq });
        act(&mut state, 0, if bottom { BOTTOM } else { KEEP });
        let known = |state: &GameState, player: u8| {
            observe_for_policy(state, player.try_into().unwrap(), &NoopRegistry).known_spellbook
        };
        let mine = known(&state, 0);
        assert_eq!(known(&state, 1), None);
        if bottom {
            assert_eq!(
                state.players[0].spellbook.as_slice(),
                [spells[2], spells[0], spells[1]]
            );
            let mine = mine.unwrap();
            assert_eq!((mine.top, mine.bottom), (None, Some(spells[2])));
        } else {
            let mine = mine.unwrap();
            assert_eq!((mine.top, mine.bottom), (Some(spells[2]), None));
        }
    }
}

// R03f: Hauntless Head
#[test]
fn a_silenced_or_disabled_hauntless_head_neither_rolls_nor_teleports() {
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::engine::DeckChoice;
    use sorcery_engine::grid::Region;
    use sorcery_engine::StaticScriptRegistry;
    let registry = StaticScriptRegistry::build();
    for (silenced, disabled) in [(true, false), (false, true)] {
        let mut state = realm(["Avatar of Air", "Avatar of Air"]);
        for sq in [0, 3, 4, 6, 7, 11, 19] {
            state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
        }
        let head = sorcery_engine::effects::summon_token_at(&mut state, "Hauntless Head", 1, 6, Region::Surface)
            .unwrap();
        let slot = state.unit_index(head).unwrap();
        state.units[slot].silenced = silenced;
        state.units[slot].disabled = disabled;
        let seed = state.seed;
        let mut trace = vec![];
        apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace).unwrap();
        let slot = state.unit_index(head).unwrap();
        assert_eq!((state.units[slot].sq, state.units[slot].region), (6, Region::Surface));
        assert_eq!(state.seed, seed);
        assert!(!trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::Teleport { .. })));
        assert!(expand_actions_with(&state, 1, &registry).contains(&Action::DrawChoice {
            deck: DeckChoice::Atlas,
        }));
    }
}

// R04g: Second Wind
#[test]
fn second_wind_with_no_allied_minion_able_to_step_resolves_without_a_prompt_from_either_origin() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let second_wind = card("Second Wind");
    for from_cemetery in [false, true] {
        let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
        state.gain_mana(0, 6);
        if from_cemetery {
            state.players[0].cemetery.push(second_wind);
        } else {
            state.players[0].hand.push(second_wind);
        }
        // Allied statue cannot step, a disabled ally cannot step, the Avatar is no minion,
        // and an enemy minion is not allied.
        let statue = summon_token_at(&mut state, "Foot Soldier", 0, 8, Region::Surface).unwrap();
        let slot = state.unit_index(statue).unwrap();
        state.units[slot].extra_keywords.0 |= Keywords::IMMOBILE;
        let disabled = summon_token_at(&mut state, "Foot Soldier", 0, 13, Region::Surface).unwrap();
        let slot = state.unit_index(disabled).unwrap();
        state.units[slot].disabled = true;
        summon_token_at(&mut state, "Foot Soldier", 1, 11, Region::Surface).unwrap();
        let caster_id = state.players[0].avatar_unit_id;
        let cast = if from_cemetery {
            Action::CastCemeteryMagic { cemetery_idx: 0, caster_id }
        } else {
            Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None }
        };
        let mana = state.available_mana(0);
        act(&mut state, 0, cast);
        assert!(!state.has_pending_response());
        assert!(expand_actions_with(&state, 0, &NoopRegistry)
            .iter()
            .all(|action| !matches!(action, Action::ChooseUnitStep { .. })));
        assert!(state.available_mana(0) < mana);
        if from_cemetery {
            assert!(state.players[0].cemetery.is_empty());
            assert_eq!(state.players[0].banished.as_slice(), [second_wind]);
        } else {
            assert!(state.players[0].hand.is_empty());
            assert_eq!(state.players[0].cemetery.as_slice(), [second_wind]);
        }
    }
}

// R04j: Displace
fn displace_destinations(state: &GameState) -> Vec<sorcery_engine::grid::Loc> {
    use sorcery_engine::StaticScriptRegistry;
    expand_actions_with(state, 0, &StaticScriptRegistry::build())
        .into_iter()
        .filter_map(|action| match action {
            Action::ChooseDestination { dest } => Some(dest),
            _ => None,
        })
        .collect()
}

#[test]
fn displace_teleports_an_immobile_minion_to_any_legal_diagonal() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::engine::{CastSource, CastTarget, DisplaceTarget};
    use sorcery_engine::grid::{Loc, Region};
    use sorcery_engine::StaticScriptRegistry;
    let registry = StaticScriptRegistry::build();
    let surface = |sq| Loc { sq, region: Region::Surface };
    let setup = || {
        let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
        state.players[0].hand.push(card("Displace"));
        state.gain_mana(0, 6);
        state
    };
    let declare = |state: &GameState, unit_id, at| Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Displace(DisplaceTarget::Minion { unit_id, at }),
    };
    let run = |state: &mut GameState, action: Action| {
        assert!(expand_actions_with(state, 0, &registry).contains(&action), "{action:?}");
        apply_action_with::<true, _>(state, 0, action, &registry, &mut vec![]).unwrap();
    };

    // Forced movement applies normally to Immobile units.
    let mut state = setup();
    let statue = summon_token_at(&mut state, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    let slot = state.unit_index(statue).unwrap();
    state.units[slot].extra_keywords.0 |= Keywords::IMMOBILE;
    let cast = declare(&state, statue, surface(6));
    run(&mut state, cast);
    let mut destinations = displace_destinations(&state);
    destinations.sort_by_key(|loc| loc.sq);
    assert_eq!(destinations, [surface(0), surface(2), surface(10), surface(12)]);
    run(&mut state, Action::ChooseDestination { dest: surface(10) });
    let slot = state.unit_index(statue).unwrap();
    assert_eq!((state.units[slot].sq, state.units[slot].region), (10, Region::Surface));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Displace")]);
}

// R04w: Den of Evil
#[test]
fn den_of_evil_discounts_only_the_first_evil_cast_to_its_own_site() {
    use sorcery_engine::grid::Region;
    let cast_at = |sq: u8| Action::CastMinion { hand_idx: 0, sq, region: Region::Surface };
    let mut state = realm(["Sorcerer", "Sorcerer"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Bonfire"), 0, sq as u8));
    }
    state.sites[7] = None;
    state.turn = 5;
    state.players[0].hand = vec![card("Den of Evil")];
    act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 7 });
    let (salamander, barghest) = (card("Lava Salamander"), card("Barging Barghest"));
    state.gain_mana(0, 20);
    let spend = |state: &mut GameState, hand: Vec<_>, sq: u8| {
        let before = state.available_mana(0);
        state.players[0].hand = hand;
        act(state, 0, cast_at(sq));
        before - state.available_mana(0)
    };
    // A cast elsewhere and a non-Evil cast to the site leave the grant unspent.
    assert_eq!(spend(&mut state, vec![barghest], 8), 3);
    assert_eq!(spend(&mut state, vec![salamander], 7), 2);
    // The first Evil cast to the Den pays one less, and the grant is then spent.
    assert_eq!(spend(&mut state, vec![barghest], 7), 2);
    assert_eq!(spend(&mut state, vec![barghest], 7), 3);
}

// R06: Tufted Turtles
#[test]
fn turtles_spend_their_shield_only_on_damage_they_would_actually_take() {
    use sorcery_engine::effects::{deal_damage_from, summon_token_at};
    use sorcery_engine::grid::Region;
    let zap = card("Zap!");
    let setup = || {
        let mut state = realm(["Sorcerer", "Sorcerer"]);
        let turtles = summon_token_at(&mut state, "Tufted Turtles", 0, 6, Region::Surface).unwrap();
        (state, turtles)
    };
    let damage = |state: &GameState, id| state.units[state.unit_index(id).unwrap()].damage;

    // Zero damage is not damage: the shield is still there for the first real hit.
    let (mut state, turtles) = setup();
    deal_damage_from(&mut state, zap, [(turtles, 0)]);
    assert_eq!(damage(&state, turtles), 0);
    deal_damage_from(&mut state, zap, [(turtles, 3)]);
    assert_eq!(damage(&state, turtles), 0, "the first real hit is prevented");
    deal_damage_from(&mut state, zap, [(turtles, 1)]);
    assert_eq!(damage(&state, turtles), 1, "later hits the same turn land");
    state.turn += 1;
    deal_damage_from(&mut state, zap, [(turtles, 1)]);
    assert_eq!(damage(&state, turtles), 1, "the next turn's first hit is prevented again");

    // Silenced or disabled Turtles have no ability, and losing it does not spend the shield.
    for (silenced, disabled) in [(true, false), (false, true)] {
        let (mut state, turtles) = setup();
        let slot = state.unit_index(turtles).unwrap();
        state.units[slot].silenced = silenced;
        state.units[slot].disabled = disabled;
        deal_damage_from(&mut state, zap, [(turtles, 2)]);
        assert_eq!(damage(&state, turtles), 2);
        let mut restored = state.clone();
        let slot = restored.unit_index(turtles).unwrap();
        restored.units[slot].silenced = false;
        restored.units[slot].disabled = false;
        deal_damage_from(&mut restored, zap, [(turtles, 1)]);
        assert_eq!(damage(&restored, turtles), 2, "the shield was never spent");
    }
}

// R06ak: Vampire Bats
#[test]
fn vampire_bats_heal_their_controller_when_they_strike_back_as_the_defender() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = realm(["Sorcerer", "Sorcerer"]);
    for player in 0..2 {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].life = 10;
        state.units[slot].sq = if player == 0 { 0 } else { 19 };
    }
    let spawn = |state: &mut GameState, name, owner, sq| {
        let id = summon_token_at(state, name, owner, sq, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].entered_turn = 1;
        id
    };
    let troll = spawn(&mut state, "Bosk Troll", 0, 7);
    let bats = spawn(&mut state, "Vampire Bats", 1, 7);
    let slot = state.unit_index(troll).unwrap();
    state.units[slot].temp_keywords.0 |= sorcery_engine::cards::Keywords::AIRBORNE;
    let attack = Action::AttackUnit { attacker_id: troll, target_id: bats };
    act(&mut state, 0, attack);
    assert!(state.unit_index(bats).is_none(), "the Troll kills the Bats");
    let troll_slot = state.unit_index(troll).unwrap();
    assert_eq!(state.units[troll_slot].damage, 2);
    assert_eq!(state.avatar_of(1).unwrap().life, 12, "the defender's strike healed its controller");
    assert_eq!(state.avatar_of(0).unwrap().life, 10);
}

// R06f: Peacemaker Arbalest grants Ranged to its bearer
fn arbalest_realm() -> GameState {
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    state.turn = 3;
    state
}

fn arbalest(state: &mut GameState, bearer: Option<u16>, at: u8) {
    use sorcery_engine::grid::Region;
    use sorcery_engine::state::Artifact;
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Peacemaker Arbalest"),
        owner: 0,
        controller: 0,
        sq: at,
        region: Region::Surface,
        carried_by: bearer,
        tapped: false,
        facing: 0,
    });
}

#[test]
fn arbalest_ranged_belongs_to_a_carried_artifact_with_one_step_and_survives_bearer_silence() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{CardinalDirection, Region};
    let shoot = |unit_id| Action::ShootRanged { unit_id, direction: CardinalDirection::East };
    for (silenced, disabled, carried, offered) in [
        (false, false, true, true),
        (true, false, true, true),
        (false, true, true, false),
        (false, false, false, false),
    ] {
        let mut state = arbalest_realm();
        let bearer = summon_token_at(&mut state, "Bosk Troll", 0, 5, Region::Surface).unwrap();
        let foe = summon_token_at(&mut state, "Atlas Wanderers", 1, 7, Region::Surface).unwrap();
        let near = summon_token_at(&mut state, "Atlas Wanderers", 1, 6, Region::Surface).unwrap();
        for id in [bearer, foe, near] {
            let slot = state.unit_index(id).unwrap();
            state.units[slot].entered_turn = 1;
        }
        let slot = state.unit_index(bearer).unwrap();
        state.units[slot].silenced = silenced;
        state.units[slot].disabled = disabled;
        arbalest(&mut state, carried.then_some(bearer), 5);
        state.turn += 1;
        assert_eq!(
            expand_actions_with(&state, 0, &NoopRegistry).contains(&shoot(bearer)),
            offered,
            "silenced={silenced} disabled={disabled} carried={carried}"
        );
        if offered {
            act(&mut state, 0, shoot(bearer));
            let damage = |id| state.units[state.unit_index(id).unwrap()].damage;
            assert!(damage(near) > 0, "the first occupied step is hit");
            assert_eq!(damage(foe), 0, "range one stops at the first step");
        }
    }
}

// R06h: the Arbalest bonus is a damage modification, applied before prevention and reduction
#[test]
fn arbalest_bonus_on_a_zero_share_is_applied_before_takes_less_damage() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    let attacker = summon_token_at(&mut state, "Greater Blood Demon", 0, 2, Region::Surface).unwrap();
    let original = summon_token_at(&mut state, "Atlas Wanderers", 1, 2, Region::Surface).unwrap();
    let ironclad = state.players[1].avatar_unit_id;
    let slot = state.unit_index(ironclad).unwrap();
    state.units[slot].card = card("Ironclad");
    state.units[slot].sq = 2;
    state.units[slot].extra_keywords.0 |=
        sorcery_engine::cards::Keywords::VOIDWALK | sorcery_engine::cards::Keywords::SUBMERGE;
    let life = state.units[slot].life;
    let slot = state.unit_index(original).unwrap();
    state.units[slot].power_mod = 4;
    arbalest(&mut state, Some(attacker), 2);
    arbalest(&mut state, Some(ironclad), 2);
    state.turn += 1;
    act(&mut state, 0, Action::AttackUnit { attacker_id: attacker, target_id: original });
    let mask = 1u64 << state.unit_index(ironclad).unwrap();
    act(&mut state, 1, Action::Defend { units: mask });
    act(&mut state, 1, Action::StayInFight { stay: true });
    act(&mut state, 0, Action::AllocateDamage { target_id: original, amount: 6 });
    let avatar = state.avatar_of(1).unwrap();
    // Spellcaster, voidwalker, submerger and artifact bearer: 0 + 4 from the Arbalest, then
    // "takes 2 less" leaves 2. Reducing first would leave 4.
    assert_eq!(avatar.life, life - 2);
    assert_eq!(state.units[state.unit_index(original).unwrap()].damage, 6);
}

// R06u: Fireball explodes in a plus shape that does not wrap across board edges
#[test]
fn fireball_at_the_board_edge_hits_only_orthogonal_neighbours_that_exist() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{CardinalDirection, Region};
    let mut state = realm(["Avatar of Fire", "Avatar of Fire"]);
    state.turn = 5;
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Bonfire"), 0, sq as u8));
    }
    for (player, sq) in [(0, 6), (1, 19)] {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
    }
    state.players[0].hand.push(card("Fireball"));
    state.gain_mana(0, 10);
    let spawn = |state: &mut GameState, sq| {
        let id = summon_token_at(state, "Gibbous Nightgaunts", 1, sq, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].power_mod = 10;
        id
    };
    // Impact at 9, the east edge of its row. 10 is the start of the next row, not a neighbour.
    let [impact, north, south, wrapped, diagonal] = [9, 4, 14, 10, 13].map(|sq| spawn(&mut state, sq));
    let caster = state.players[0].avatar_unit_id;
    act(
        &mut state,
        0,
        Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: None },
    );
    act(
        &mut state,
        0,
        Action::ChooseDirection { direction: CardinalDirection::East },
    );
    let damage = |id| state.units[state.unit_index(id).unwrap()].damage;
    assert_eq!([impact, north, south, wrapped, diagonal].map(damage), [4, 2, 2, 0, 0]);
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Fireball")]);
}

// R07e: Wall of Brambles is conjured atop a border of an allied site
#[test]
fn wall_of_brambles_may_cross_into_enemy_or_void_but_needs_an_allied_non_rubble_site() {
    use sorcery_engine::grid::{Border, CardinalDirection, bit};
    let border = |square, direction| Border { square, direction };
    let cast = |border| Action::CastBorderAura { hand_idx: 0, border };
    let offered = |state: &GameState, action| expand_actions_with(state, 0, &NoopRegistry).contains(&action);
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    state.sites[7] = Some(Site::played(card("Valley"), 0, 7));
    state.players[0].hand.push(card("Wall of Brambles"));
    state.gain_mana(0, 6);
    // Squares 7 and 12 share a border. The allied site 7 may name it, the enemy site 12 may not.
    assert!(offered(&state, cast(border(7, CardinalDirection::North))));
    assert!(!offered(&state, cast(border(12, CardinalDirection::South))));
    // A border between two enemy sites is never offered.
    assert!(!offered(&state, cast(border(6, CardinalDirection::North))));
    assert!(!offered(&state, cast(border(11, CardinalDirection::South))));
    // The far side may be the Void.
    let mut void = state.clone();
    void.sites[12] = None;
    assert!(offered(&void, cast(border(7, CardinalDirection::North))));
    // Rubble is not a site that can anchor the wall.
    let mut rubble = state.clone();
    rubble.sites[7].as_mut().unwrap().is_rubble = true;
    assert!(!offered(&rubble, cast(border(7, CardinalDirection::North))));
    assert!(
        apply_action_with::<false, _>(
            &mut rubble,
            0,
            cast(border(7, CardinalDirection::North)),
            &NoopRegistry,
            &mut vec![]
        )
        .is_err()
    );

    act(&mut state, 0, cast(border(7, CardinalDirection::North)));
    assert_eq!(state.auras.len(), 1);
    assert_eq!(state.auras[0].sq_mask, bit(7) | bit(12));
    assert_eq!(state.auras[0].controller, 0);
}

// R07ag: "enemy" is judged against the wall's current controller
#[test]
fn wall_of_brambles_judges_enemies_against_its_current_controller() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{Border, CardinalDirection, Loc, Region};
    let border = Border { square: 6, direction: CardinalDirection::North };
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state.players[0].hand.push(card("Wall of Brambles"));
    state.gain_mana(0, 6);
    act(&mut state, 0, Action::CastBorderAura { hand_idx: 0, border });
    state.auras[0].controller = 1;
    for (mover, damage) in [(0u8, 2i16), (1, 0)] {
        let mut branch = state.clone();
        branch.active_player = mover;
        let id = summon_token_at(&mut branch, "Albespine Pikemen", mover, 6, Region::Surface).unwrap();
        let slot = branch.unit_index(id).unwrap();
        branch.units[slot].entered_turn = 1;
        let dest = Loc { sq: 11, region: Region::Surface };
        act(&mut branch, mover, Action::MoveUnit { unit_id: id, dest });
        assert_eq!(branch.units[branch.unit_index(id).unwrap()].damage, damage, "mover {mover}");
    }
}

// R07ag: Wall of Fire animated by an Enchantress is not a crossing when it moves itself
#[test]
fn an_animated_wall_of_fire_burns_nobody_when_it_moves_but_applies_between_its_new_squares() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{Border, CardinalDirection, Loc, Region, bit};
    let mut state = realm(["Enchantress", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Bonfire"), 0, sq as u8));
    }
    state.players[0].hand = vec![card("Wall of Fire"), card("Kythera Mechanism")];
    state.gain_mana(0, 10);
    let border = Border { square: 6, direction: CardinalDirection::East };
    act(&mut state, 0, Action::CastBorderAura { hand_idx: 0, border });
    let wall = state.auras[0].id;
    let avatar = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastCarriedArtifact { hand_idx: 0, unit_id: avatar });
    act(&mut state, 0, Action::AnimateAura { aura_id: Some(wall) });
    let slot = state.unit_index(wall).unwrap();
    state.units[slot].entered_turn = 1;
    let spawn = |state: &mut GameState, sq| {
        let id = summon_token_at(state, "Foot Soldier", 0, sq, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].power_mod = 10;
        state.units[slot].entered_turn = 1;
        id
    };
    let [inside, ahead] = [7, 8].map(|sq| spawn(&mut state, sq));
    let step = Action::MoveUnit { unit_id: wall, dest: Loc { sq: 7, region: Region::Surface } };
    act(&mut state, 0, step);
    let damage = |state: &GameState, id| state.units[state.unit_index(id).unwrap()].damage;
    assert_eq!([damage(&state, inside), damage(&state, ahead)], [0, 0]);
    let footprint = sorcery_engine::ecs::geometry::occupied_squares(&state.units[state.unit_index(wall).unwrap()]);
    assert_eq!(footprint, bit(7) | bit(8));

    // Afterwards the wall burns units that cross between the two squares it now occupies.
    act(&mut state, 0, Action::MoveUnit { unit_id: inside, dest: Loc { sq: 8, region: Region::Surface } });
    assert_eq!(damage(&state, inside), 3);
}

// R07ah: Lavamancer's rift is a site move that Vindictive Nation answers
#[test]
fn lavamancer_rift_charges_life_for_opposing_sites_near_vindictive_nation() {
    use sorcery_engine::engine::RiftDirection;
    use sorcery_engine::StaticScriptRegistry;
    let registry = StaticScriptRegistry::build();
    let setup = |nation_owner: u8| {
        let mut state = realm(["Lavamancer", "Sorcerer"]);
        state.sites.fill(None);
        for (sq, name, player) in [
            (0, "Active Volcano", 0),
            (6, "Fertile Earth", 0),
            (7, "Valley", 1),
            (8, "Spire", 1),
            (12, "Valley", 0),
            (13, "Vindictive Nation", nation_owner),
        ] {
            state.sites[sq as usize] = Some(Site::played(card(name), player, sq));
        }
        for (player, sq) in [(0, 0), (1, 6)] {
            let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
            state.units[slot].sq = sq;
        }
        state.gain_mana(0, 6);
        state
    };
    let rift = Action::PullApart { source: sorcery_engine::engine::PullApartSource::Avatar, sq: 7, direction: RiftDirection::East };
    let run = |state: &mut GameState| {
        assert!(expand_actions_with(state, 0, &registry).contains(&rift));
        apply_action_with::<false, _>(state, 0, rift, &registry, &mut vec![]).unwrap();
    };
    // The opposing sites 7 and 8 shift beside the opponent's Nation: two sites, three life each.
    let mut state = setup(1);
    let life = state.avatar_of(0).unwrap().life;
    run(&mut state);
    assert_eq!(state.avatar_of(0).unwrap().life, life - 6);
    assert!(state.sites[7].unwrap().is_rubble);
    // A Nation the rifting player controls reacts to nothing.
    let mut own = setup(0);
    run(&mut own);
    assert_eq!(own.avatar_of(0).unwrap().life, life);
}

// R07q: Earthquake moves sites, so Vindictive Nation answers it before the burrow step
#[test]
fn earthquake_charges_vindictive_nation_per_nearby_opposing_site_it_moves_then_burrows() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    use sorcery_engine::StaticScriptRegistry;
    let registry = StaticScriptRegistry::build();
    let mut state = realm(["Sorcerer", "Sorcerer"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    for (sq, name) in [(7, "Valley"), (12, "Valley"), (13, "Vindictive Nation")] {
        state.sites[sq] = Some(Site::played(card(name), 1, sq as u8));
    }
    state.players[0].hand.push(card("Earthquake"));
    state.gain_mana(0, 10);
    let walker = summon_token_at(&mut state, "Cave Trolls", 0, 6, Region::Surface).unwrap();
    let life = state.avatar_of(0).unwrap().life;
    let caster = state.players[0].avatar_unit_id;
    let cast = Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: None };
    let mut trace = vec![];
    apply_action_with::<true, _>(&mut state, 0, cast, &registry, &mut trace).unwrap();
    // Swap 6 with 7 and 11 with 12 inside the area anchored at 6. Opposing sites 7 and 12
    // are both near the Nation at 13, so the caster loses 3 life for each.
    let choice = Action::ChooseSites { sites: SiteSelection::Permutation { anchor: 6, order: SlotOrder::new(&[1, 0, 3, 2]).unwrap() } };
    assert!(expand_actions_with(&state, 0, &registry).contains(&choice));
    apply_action_with::<true, _>(&mut state, 0, choice, &registry, &mut trace).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, life - 6);
    assert_eq!(state.sites[6].unwrap().controller, 1);
    let slot = state.unit_index(walker).unwrap();
    assert_eq!((state.units[slot].sq, state.units[slot].region), (7, Region::Underground));
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Earthquake")]);
}

// R08: Bound Spirit is disabled unless adjacent to an allied Spellcaster
#[test]
fn bound_spirit_needs_an_active_allied_spellcaster_on_an_orthogonally_adjacent_square() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::engine::check_state_based;
    use sorcery_engine::grid::Region;
    let mut base = realm(["Avatar of Earth", "Avatar of Earth"]);
    for (player, sq) in [(0, 19), (1, 0)] {
        let slot = base.unit_index(base.players[player].avatar_unit_id).unwrap();
        base.units[slot].sq = sq;
    }
    let spirit = summon_token_at(&mut base, "Bound Spirit", 0, 12, Region::Surface).unwrap();
    check_state_based(&mut base);
    let disabled = |state: &GameState| state.units[state.unit_index(spirit).unwrap()].is_disabled();
    assert!(disabled(&base), "alone it is disabled");
    let wizard = |state: &mut GameState, owner, sq| {
        summon_token_at(state, "Apprentice Wizard", owner, sq, Region::Surface).unwrap()
    };
    let check = |mut state: GameState, expected: bool, why: &str, tweak: &dyn Fn(&mut GameState)| {
        tweak(&mut state);
        check_state_based(&mut state);
        assert_eq!(disabled(&state), expected, "{why}");
    };
    // An allied Spellcaster beside it, in each of the four orthogonal directions, enables it.
    for sq in [7, 11, 13, 17] {
        let mut state = base.clone();
        wizard(&mut state, 0, sq);
        check(state, false, "orthogonal ally", &|_| {});
    }
    // Diagonal, distant, enemy, silenced and disabled spellcasters do not.
    for (owner, sq, why) in [(0, 6, "diagonal"), (0, 3, "distant"), (1, 13, "enemy")] {
        let mut state = base.clone();
        wizard(&mut state, owner, sq);
        check(state, true, why, &|_| {});
    }
    let mut state = base.clone();
    let ally = wizard(&mut state, 0, 13);
    check(state.clone(), true, "silenced spellcaster", &|s| {
        let slot = s.unit_index(ally).unwrap();
        s.units[slot].silenced = true;
    });
    check(state.clone(), true, "disabled spellcaster", &|s| {
        let slot = s.unit_index(ally).unwrap();
        s.units[slot].disabled = true;
    });
    // The Avatar is a Spellcaster, and a silenced Bound Spirit has no ability to be disabled by.
    check(base.clone(), false, "adjacent allied Avatar", &|s| {
        let slot = s.unit_index(s.players[0].avatar_unit_id).unwrap();
        s.units[slot].sq = 11;
    });
    check(base.clone(), false, "silenced Bound Spirit", &|s| {
        let slot = s.unit_index(spirit).unwrap();
        s.units[slot].silenced = true;
    });
    // Losing the neighbour disables it again.
    let mut state = base.clone();
    let ally = wizard(&mut state, 0, 13);
    check_state_based(&mut state);
    assert!(!disabled(&state));
    state.remove_unit(state.unit_index(ally).unwrap());
    assert!(disabled(&state));
}

// R08e: Golden Dawn puts non-minions on the bottom and grants Charge only on Death's Door
#[test]
fn golden_dawn_summons_only_minions_and_grants_charge_only_on_deaths_door() {
    use sorcery_engine::cards::Keywords;
    for deaths_door in [false, true] {
        let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
        for sq in 0..20 {
            state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[avatar].deaths_door = deaths_door;
        state.units[avatar].life = if deaths_door { 0 } else { 10 };
        state.players[0].hand.push(card("Golden Dawn"));
        state.gain_mana(0, 8);
        state.players[0].spellbook =
            vec![card("Zap!"), card("Research"), card("Bosk Troll")].into();
        let caster = state.players[0].avatar_unit_id;
        act(
            &mut state,
            0,
            Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: None },
        );
        deal(&mut state, &sorcery_engine::StaticScriptRegistry::build());
        assert!(!state.has_pending_response(), "a lone minion needs no passive ordering");
        let minions: Vec<_> = state.units.iter().filter(|unit| !unit.is_avatar).collect();
        assert_eq!(minions.len(), 1);
        assert_eq!(minions[0].card, card("Bosk Troll"));
        assert!(minions[0].sq <= 4, "dealt to a back-row site");
        assert_eq!(state.unit_keywords(minions[0]).has(Keywords::CHARGE), deaths_door);
        // The dealt non-minions return to the spellbook.
        let book = &state.players[0].spellbook;
        assert_eq!(book.len(), 2);
        let mut dealt = book.to_vec();
        dealt.sort_by_key(|card| card.0);
        let mut expected = vec![card("Zap!"), card("Research")];
        expected.sort_by_key(|card| card.0);
        assert_eq!(dealt, expected);
    }
}

/// FAQ: "one at a time, placing each card". The player picks a card's site before seeing it.
#[test]
fn golden_dawn_places_each_card_before_seeing_the_next() {
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    (state.sites[0], state.sites[4]) = (None, None);
    state.players[0].hand.push(card("Golden Dawn"));
    state.gain_mana(0, 8);
    let names = ["Zap!", "Foot Soldier", "Wild Boars", "Bosk Troll"];
    state.players[0].spellbook = names.map(card).to_vec().into();
    let caster_id = state.players[0].avatar_unit_id;
    act(&mut state, 0, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None });
    let offers = |state: &GameState| expand_actions_with(state, 0, &registry);
    let site = |sq| Action::ChooseSquare { sq: Some(sq) };
    let revealed = |s: &GameState, viewer: u8| {
        sorcery_engine::ecs::observation::observe(s, viewer.try_into().unwrap(), &registry).revealed_spells
    };
    assert_eq!(state.players[0].spellbook.len(), 4, "nothing is turned up yet");
    for viewer in 0..2 { assert!(revealed(&state, viewer).is_empty()); }
    assert_eq!(offers(&state), [1, 2, 3].map(site));
    act(&mut state, 0, site(3));
    assert_eq!(state.players[0].spellbook.len(), 3, "1 card at a time");
    for viewer in 0..2 { assert_eq!(revealed(&state, viewer), [card("Bosk Troll")]); }
    assert_eq!(offers(&state), [1, 2].map(site));
    assert!(state.units.iter().all(|unit| unit.is_avatar), "they are summoned together");
    act(&mut state, 0, site(1));
    for viewer in 0..2 { assert!(revealed(&state, viewer).is_empty()); }
    // The last card goes to the last site.
    let at = |name| state.units.iter().find(|unit| unit.card == card(name)).unwrap().sq;
    assert_eq!((at("Bosk Troll"), at("Wild Boars"), at("Foot Soldier")), (3, 1, 2));
    assert_eq!(state.players[0].spellbook.to_vec(), [card("Zap!")]);
}

// Trap sites
fn trap_realm() -> GameState {
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        let name = if sq <= 2 { "Active Volcano" } else { "Valley" };
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    state
}

fn play_trap(state: &mut GameState, name: &str, sq: u8) {
    state.sites[sq as usize] = None;
    state.players[0].hand.push(card(name));
    let hand_idx = state.players[0].hand.len() - 1;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    apply_action_with::<true, _>(state, 0, Action::AvatarPlaySite { hand_idx, sq }, &registry, &mut vec![])
        .unwrap();
}

fn spring_with(state: &mut GameState, action: Action) -> Result<(), &'static str> {
    let registry = sorcery_engine::StaticScriptRegistry::build();
    apply_action_with::<true, _>(state, 0, action, &registry, &mut vec![])
}

fn springs(state: &GameState) -> Vec<Action> {
    let registry = sorcery_engine::StaticScriptRegistry::build();
    expand_actions_with(state, 0, &registry)
        .into_iter()
        .filter(|action| matches!(action, Action::SpringTrap { .. } | Action::SpringTrapAt { .. }))
        .collect()
}

// R10d: Spike Trap, Sulfur Vents and Supervolcano
fn damage_of(state: &GameState, id: u16) -> i16 {
    state.units[state.unit_index(id).unwrap()].damage
}

#[test]
fn spike_trap_offers_every_unit_here_on_both_levels_and_ward_absorbs_the_three_damage() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Spike Trap", 6);
    let enemy = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 6, Region::Surface).unwrap();
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    let adjacent = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let foe_avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(foe_avatar).unwrap();
    state.units[slot].sq = 6;
    let own_avatar = state.players[0].avatar_unit_id;
    let hit = |unit_id| Action::SpringTrap { sq: 6, target_sq: None, target_unit: Some(unit_id) };
    // Avatars count as units, subsurface units are here, units nearby and the caster's own Avatar
    // away from the site are not.
    assert_eq!(springs(&state), [foe_avatar, enemy, ally, burrowed].map(hit));
    assert!(spring_with(&mut state.clone(), hit(adjacent)).is_err());
    assert!(spring_with(&mut state.clone(), hit(own_avatar)).is_err());

    let slot = state.unit_index(enemy).unwrap();
    state.units[slot].ward = true;
    let mut warded = state.clone();
    spring_with(&mut warded, hit(enemy)).unwrap();
    assert_eq!(damage_of(&warded, enemy), 0);
    assert!(!warded.units[warded.unit_index(enemy).unwrap()].ward);
    let life = state.avatar_of(1).unwrap().life;
    spring_with(&mut state, hit(foe_avatar)).unwrap();
    assert_eq!(state.avatar_of(1).unwrap().life, life - 3);
    assert_eq!(damage_of(&state, enemy), 0, "only the chosen unit is hurt");
    assert_eq!(state.sites[6].unwrap().physical_card(), card("Spike Trap"));
}

#[test]
fn sulfur_vents_hurt_each_adjacent_minion_including_its_own_site_but_no_avatar_or_diagonal() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Sulfur Vents", 6);
    let spawn = |state: &mut GameState, owner, sq| {
        let id = summon_token_at(state, "Bosk Troll", owner, sq, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].power_mod = 5;
        id
    };
    let [north, south, east, west] = [11, 1, 7, 5].map(|sq| spawn(&mut state, 1, sq));
    let ally = spawn(&mut state, 0, 7);
    let diagonal = spawn(&mut state, 1, 12);
    let here = spawn(&mut state, 1, 6);
    for (player, sq) in [(0, 7), (1, 5)] {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
    }
    let lives = [0, 1].map(|player| state.avatar_of(player).unwrap().life);
    spring_with(&mut state, Action::SpringTrap { sq: 6, target_sq: None, target_unit: None }).unwrap();
    // Adjacent is the site itself and its four orthogonal neighbours, never the diagonals.
    for id in [north, south, east, west, ally, here] {
        assert_eq!(damage_of(&state, id), 1);
    }
    assert_eq!(damage_of(&state, diagonal), 0);
    assert_eq!([0, 1].map(|player| state.avatar_of(player).unwrap().life), lives);
}

#[test]
fn supervolcano_destroys_every_surface_minion_but_spares_avatars_and_the_subsurface() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Supervolcano", 6);
    let surface = [(0, 0), (1, 19), (1, 6)].map(|(owner, sq)| {
        summon_token_at(&mut state, "Bosk Troll", owner, sq, Region::Surface).unwrap()
    });
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    let lives = [0, 1].map(|player| state.avatar_of(player).unwrap().life);
    spring_with(&mut state, Action::SpringTrap { sq: 6, target_sq: None, target_unit: None }).unwrap();
    assert!(surface.iter().all(|&id| state.unit_index(id).is_none()));
    assert_eq!(damage_of(&state, burrowed), 0);
    assert_eq!([0, 1].map(|player| state.avatar_of(player).unwrap().life), lives);
}

// R10e: Combusting Busts
#[test]
fn combusting_busts_hurts_every_unit_at_the_chosen_location_including_avatars_and_allies() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{Loc, Region};
    let mut state = trap_realm();
    play_trap(&mut state, "Combusting Busts", 6);
    let spawn = |state: &mut GameState, name, owner, sq, region| {
        let id = summon_token_at(state, name, owner, sq, region).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].power_mod = 5;
        id
    };
    let enemy = spawn(&mut state, "Bosk Troll", 1, 7, Region::Surface);
    let ally = spawn(&mut state, "Bosk Troll", 0, 7, Region::Surface);
    let below = spawn(&mut state, "Cave Trolls", 1, 7, Region::Underground);
    let elsewhere = spawn(&mut state, "Bosk Troll", 1, 8, Region::Surface);
    let slot = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[slot].sq = 7;
    let life = state.avatar_of(1).unwrap().life;
    let blast = Action::SpringTrapAt { sq: 6, target: Loc { sq: 7, region: Region::Surface } };
    assert!(springs(&state).contains(&blast));
    spring_with(&mut state, blast).unwrap();
    assert_eq!([enemy, ally].map(|id| damage_of(&state, id)), [3, 3]);
    assert_eq!([below, elsewhere].map(|id| damage_of(&state, id)), [0, 0]);
    assert_eq!(state.avatar_of(1).unwrap().life, life - 3);
}

#[test]
fn deep_snow_on_an_already_tapped_minion_still_costs_it_its_next_untap() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::engine::DeckChoice;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Deep Snow", 6);
    let tapped = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    let slot = state.unit_index(tapped).unwrap();
    state.units[slot].tapped = true;
    state.players[1].spellbook.extend([card("Bone Spear"); 2]);
    state.players[0].spellbook.extend([card("Bone Spear"); 2]);
    spring_with(&mut state, Action::SpringTrap { sq: 6, target_sq: Some(7), target_unit: None }).unwrap();
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let step = |state: &mut GameState, player: u8, action| {
        apply_action_with::<true, _>(state, player, action, &registry, &mut vec![]).unwrap();
    };
    let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
    step(&mut state, 0, Action::EndTurn);
    // Its controller's own turn begins: the first untap is skipped and the mark is spent.
    step(&mut state, 1, draw);
    let unit = state.units[state.unit_index(tapped).unwrap()];
    assert!(unit.tapped && !unit.skip_untap);
    step(&mut state, 1, Action::EndTurn);
    step(&mut state, 0, draw);
    step(&mut state, 0, Action::EndTurn);
    step(&mut state, 1, draw);
    assert!(!state.units[state.unit_index(tapped).unwrap()].tapped);
}

#[test]
fn icicle_dome_targets_minions_on_its_own_site_and_never_an_immobile_avatar() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Icicle Dome", 6);
    let statue = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let slot = state.unit_index(statue).unwrap();
    state.units[slot].extra_keywords.0 |= Keywords::IMMOBILE;
    let foe_avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(foe_avatar).unwrap();
    state.units[slot].sq = 7;
    state.units[slot].extra_keywords.0 |= Keywords::IMMOBILE;
    let hit = |unit_id| Action::SpringTrap { sq: 6, target_sq: None, target_unit: Some(unit_id) };
    assert_eq!(springs(&state), [hit(statue)]);
    spring_with(&mut state, hit(statue)).unwrap();
    assert!(state.unit_index(statue).is_none());
    assert!(state.unit_index(foe_avatar).is_some());
}

// R10f: Landslide is a site move, so Vindictive Nation answers it, and it cannot swap with a void
#[test]
fn landslide_charges_vindictive_nation_and_cannot_swap_with_a_void() {
    let mut state = trap_realm();
    play_trap(&mut state, "Landslide", 6);
    state.sites[7] = Some(Site::played(card("Valley"), 1, 7));
    state.sites[13] = Some(Site::played(card("Vindictive Nation"), 1, 13));
    state.sites[5] = None;
    let swap = |target_sq| Action::SpringTrap { sq: 6, target_sq: Some(target_sq), target_unit: None };
    assert!(springs(&state).contains(&swap(7)));
    assert!(!springs(&state).contains(&swap(5)), "a void is not a site");
    assert!(spring_with(&mut state.clone(), swap(5)).is_err());
    let life = state.avatar_of(0).unwrap().life;
    spring_with(&mut state, swap(7)).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, life - 3);
    assert_eq!(state.sites[7].unwrap().physical_card(), card("Landslide"));
    assert_eq!(state.sites[6].unwrap().controller, 1);
}

// R10f: Springstem Meadow flings any unit atop it, Avatars included, to a nearby site
#[test]
fn springstem_flings_surface_units_including_avatars_to_any_nearby_site_but_not_a_void() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let mut state = trap_realm();
    play_trap(&mut state, "Springstem Meadow", 6);
    state.sites[7] = None;
    let minion = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    let avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].sq = 6;
    let mut offers: Vec<(u8, u16)> = springs(&state)
        .into_iter()
        .map(|action| match action {
            Action::SpringTrap { sq: 6, target_sq: Some(dest), target_unit: Some(unit) } => (dest, unit),
            other => panic!("{other:?}"),
        })
        .collect();
    offers.sort_unstable();
    // Nearby sites only: no void (7), not the Meadow itself (6), nothing two squares away (8).
    let expected: Vec<(u8, u16)> = [0, 1, 2, 5, 10, 11, 12]
        .into_iter()
        .flat_map(|dest| [avatar, minion].map(|unit| (dest, unit)))
        .collect();
    assert_eq!(offers, expected);
    assert!(offers.iter().all(|&(_, unit)| unit != burrowed));
    spring_with(&mut state, Action::SpringTrap { sq: 6, target_sq: Some(12), target_unit: Some(avatar) })
        .unwrap();
    assert_eq!(state.avatar_of(1).unwrap().sq, 12);
}

// R10g: Volcanic Eruption's projectiles do not discriminate by allegiance and may miss
#[test]
fn volcanic_eruption_hits_allies_and_avatars_in_its_path_and_a_miss_ends_quietly() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{CardinalDirection::{East, North, West}, Region};
    let mut state = trap_realm();
    play_trap(&mut state, "Volcanic Eruption", 6);
    let ally = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let slot = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[slot].sq = 5;
    let life = state.avatar_of(1).unwrap().life;
    spring_with(&mut state, Action::SpringTrap { sq: 6, target_sq: None, target_unit: None }).unwrap();
    for direction in [East, West, North] {
        spring_with(&mut state, Action::ChooseTrapProjectile { direction, region: Region::Surface })
            .unwrap();
    }
    assert!(!state.has_pending_response());
    assert_eq!(damage_of(&state, ally), 1);
    assert_eq!(state.avatar_of(1).unwrap().life, life - 1);
    assert_eq!(state.sites[6].unwrap().physical_card(), card("Volcanic Eruption"));
}

// R10i: only an untapped, enabled unit at the Boulder's location may give it a push; the granted ability survives silence
#[test]
fn rolling_boulder_push_needs_an_untapped_enabled_unit_here_and_survives_silence() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::{CardinalDirection, Region};
    use sorcery_engine::state::Artifact;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut state = trap_realm();
    let boulder = state.alloc_id();
    state.artifacts.push(Artifact {
        id: boulder,
        card: card("Rolling Boulder"),
        owner: 0,
        controller: 0,
        sq: 5,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });
    let spawn = |state: &mut GameState, sq| {
        let id = summon_token_at(state, "Foot Soldier", 0, sq, Region::Surface).unwrap();
        let slot = state.unit_index(id).unwrap();
        state.units[slot].extra_keywords.0 |= Keywords::CHARGE;
        id
    };
    let push = |pusher_id| Action::activate(boulder, Activation::Push {
        pusher_id,
        direction: CardinalDirection::East,
    });
    let offered = |state: &GameState, id| expand_actions_with(state, 0, &registry).contains(&push(id));
    let ready = spawn(&mut state, 5);
    let elsewhere = spawn(&mut state, 6);
    assert!(offered(&state, ready));
    assert!(!offered(&state, elsewhere), "only units here may push");
    for (tapped, disabled, silenced, expected) in [
        (true, false, false, false),
        (false, true, false, false),
        // The push is granted by the Boulder, so silence does not remove it.
        (false, false, true, true),
        (false, false, false, true),
    ] {
        let mut branch = state.clone();
        let slot = branch.unit_index(ready).unwrap();
        branch.units[slot].tapped = tapped;
        branch.units[slot].disabled = disabled;
        branch.units[slot].silenced = silenced;
        assert_eq!(offered(&branch, ready), expected, "tapped={tapped} disabled={disabled} silenced={silenced}");
    }
}

#[test]
fn bouldermaw_needs_a_rolling_boulder_in_the_collection_and_six_mana() {
    use sorcery_engine::grid::{CardinalDirection, Region};
    let roll = |region| Action::SpringDirectionalTrap { sq: 6, direction: CardinalDirection::East, region };
    let rolls = |state: &GameState| {
        let registry = sorcery_engine::StaticScriptRegistry::build();
        expand_actions_with(state, 0, &registry)
            .iter()
            .any(|action| matches!(action, Action::SpringDirectionalTrap { sq: 6, .. }))
    };
    let mut state = trap_realm();
    play_trap(&mut state, "Bouldermaw", 6);
    assert!(!rolls(&state), "an empty Collection offers no roll");
    assert!(spring_with(&mut state.clone(), roll(Region::Surface)).is_err());
    state.players[0].collection.push(card("Rolling Boulder"));
    assert!(rolls(&state));
    let mut poor = state.clone();
    assert!(poor.pay_mana(0, (poor.available_mana(0) - 5) as u8));
    assert!(!rolls(&poor), "six mana is required");
    assert!(spring_with(&mut poor, roll(Region::Surface)).is_err());
    assert_eq!(poor.players[0].collection.len(), 1);
}

// R10j: Trapper's Rest with nothing to reactivate prompts for nothing
#[test]
fn trappers_rest_without_an_adjacent_face_up_trap_resolves_without_a_prompt() {
    let mut state = trap_realm();
    // A face-down Trap and a plain site next to the Rest are not reactivatable.
    state.sites[7] = Some(Site::played(card("Spike Trap"), 1, 7));
    state.sites[6] = None;
    state.players[0].hand.push(card("Trapper's Rest"));
    let hand_idx = state.players[0].hand.len() - 1;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut trace = vec![];
    apply_action_with::<true, _>(&mut state, 0, Action::AvatarPlaySite { hand_idx, sq: 6 }, &registry, &mut trace)
        .unwrap();
    assert!(!state.has_pending_response());
    assert!(!expand_actions_with(&state, 0, &registry).contains(&Action::DeclineTrapReactivation));
    assert!(state.sites[7].unwrap().face_down.is_some(), "the hidden Trap stays hidden");
    assert_eq!(state.sites[6].unwrap().card, card("Trapper's Rest"));
}

// R10k: Terraform skips squares where its Atlas top may not be played, leaving the card on the Atlas
#[test]
fn terraform_leaves_an_edge_of_the_world_on_the_atlas_until_a_square_borders_a_void() {
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state.sites[17] = None;
    let slot = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[slot].sq = 7;
    state.players[0].hand.push(card("Terraform"));
    state.gain_mana(0, 6);
    state.players[0].atlas.extend([card("Spire"), card("Edge of the World")]);
    let caster = state.players[0].avatar_unit_id;
    act(
        &mut state,
        0,
        Action::CastMagic { hand_idx: 0, caster_id: caster, target_sq: None, target_unit: None },
    );
    // Column 2 runs 2, 7, 12 and 17. Edge of the World fits only at 12, beside the void at 17.
    assert_eq!(state.sites[2].unwrap().card, card("Valley"));
    assert_eq!(state.sites[7].unwrap().card, card("Valley"));
    assert_eq!(state.sites[12].unwrap().card, card("Edge of the World"));
    assert!(state.sites[17].is_none());
    assert_eq!(state.players[0].atlas.as_slice(), [card("Spire")]);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Terraform")]);
}

// R15c: Valley of Delight's chosen element is permanent and belongs to the current controller
#[test]
fn valley_of_delight_keeps_its_chosen_element_through_silence_and_follows_control() {
    use sorcery_engine::cards::Element;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state.sites[3] = None;
    state.players[0].hand.push(card("Valley of Delight"));
    let step = |state: &mut GameState, action| {
        apply_action_with::<true, _>(state, 0, action, &registry, &mut vec![]).unwrap();
    };
    step(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 });
    step(&mut state, Action::ChooseSiteAffinity { sq: 3, element: Element::Fire });
    let fire = |state: &GameState, player| state.thresholds_of(player).fire;
    assert_eq!([fire(&state, 0), fire(&state, 1)], [1, 0]);

    let mut silenced = state.clone();
    silenced.sites[3].as_mut().unwrap().silenced = true;
    assert_eq!(fire(&silenced, 0), 1, "silence does not undo a completed Genesis choice");

    let mut stolen = state.clone();
    stolen.sites[3].as_mut().unwrap().controller = 1;
    assert_eq!([fire(&stolen, 0), fire(&stolen, 1)], [0, 1]);

    let mut ruined = state.clone();
    ruined.sites[3].as_mut().unwrap().is_rubble = true;
    assert_eq!(fire(&ruined, 0), 0, "Rubble provides nothing");
}

// R15f: Accursed Desert and Accursed Tower break every Ward nearby
#[test]
fn accursed_sites_break_wards_on_every_nearby_unit_oversized_portions_and_sites() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    for name in ["Accursed Desert", "Accursed Tower"] {
        let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
        for sq in 0..20 {
            state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state.sites[13] = None;
        state.players[0].hand.push(card(name));
        let ward = |state: &mut GameState, id| {
            let slot = state.unit_index(id).unwrap();
            state.units[slot].ward = true;
        };
        let spawn = |state: &mut GameState, name, owner, sq, region| {
            let id = summon_token_at(state, name, owner, sq, region).unwrap();
            ward(state, id);
            id
        };
        // Nearby of 13 is 7, 8, 9, 12, 13, 14, 17, 18, 19. The giant is anchored at 6 but
        // occupies 7 and 12, so one of its portions is nearby.
        let giant = spawn(&mut state, "Mountain Giant", 1, 6, Region::Surface);
        let ally = spawn(&mut state, "Bosk Troll", 0, 14, Region::Surface);
        let enemy = spawn(&mut state, "Bosk Troll", 1, 8, Region::Surface);
        let far = spawn(&mut state, "Bosk Troll", 1, 2, Region::Surface);
        let below = spawn(&mut state, "Cave Trolls", 1, 12, Region::Underground);
        for sq in [9, 17] {
            state.sites[sq].as_mut().unwrap().ward = true;
        }
        state.sites[3].as_mut().unwrap().ward = true;
        apply_action_with::<true, _>(
            &mut state,
            0,
            Action::AvatarPlaySite { hand_idx: 0, sq: 13 },
            &registry,
            &mut vec![],
        )
        .unwrap();
        assert!(!state.has_pending_response());
        let warded = |id| state.units[state.unit_index(id).unwrap()].ward;
        // A site is at both its surface and its subsurface (Codex: Here, There).
        assert_eq!([giant, ally, enemy, below].map(warded), [false; 4], "{name}");
        assert!(warded(far), "{name}");
        assert_eq!([9, 17, 3].map(|sq| state.sites[sq].unwrap().ward), [false, false, true], "{name}");
    }
}

// R15f: Hamlet discounts Ordinary minions only, for its controller, while it is a live site
#[test]
fn hamlet_discounts_only_ordinary_minions_for_its_controller_and_not_as_rubble() {
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut base = realm(["Sorcerer", "Sorcerer"]);
    for sq in 0..20 {
        base.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    base.sites[7] = Some(Site::played(card("Hamlet"), 0, 7));
    base.players[0].hand = vec![card("Bosk Troll")];
    let cost = card("Bosk Troll").def().cost.unwrap() as u16;
    let cast = Action::CastMinion { hand_idx: 0, sq: 7, region: sorcery_engine::grid::Region::Surface };
    let cast_cost = |state: &GameState| {
        let mut probe = state.clone();
        assert!(probe.pay_mana(0, (probe.available_mana(0) - (cost - 1)) as u8));

        expand_actions_with(&probe, 0, &registry).contains(&cast)
    };
    assert!(cast_cost(&base), "Hamlet makes the Ordinary minion cost one less");
    let mut rubble = base.clone();
    rubble.sites[7].as_mut().unwrap().is_rubble = true;
    assert!(!cast_cost(&rubble));
    let mut enemy = base.clone();
    enemy.sites[7].as_mut().unwrap().controller = 1;
    assert!(!cast_cost(&enemy), "an opposing Hamlet discounts nothing for the caster");
    let mut other_square = base.clone();
    other_square.players[0].hand = vec![card("Bosk Troll")];
    let elsewhere = Action::CastMinion { hand_idx: 0, sq: 6, region: sorcery_engine::grid::Region::Surface };
    let mut probe = other_square.clone();
    assert!(probe.pay_mana(0, (probe.available_mana(0) - (cost - 1)) as u8));
    assert!(!expand_actions_with(&probe, 0, &registry).contains(&elsewhere));
}

// R15f: Vast Desert targets a nearby site and hurts only surface minions on it
#[test]
fn vast_desert_hits_surface_minions_on_the_target_but_not_avatars_burrowed_or_other_squares() {
    use sorcery_engine::effects::summon_token_at;
    use sorcery_engine::grid::Region;
    let registry = sorcery_engine::StaticScriptRegistry::build();
    let mut state = realm(["Avatar of Earth", "Avatar of Earth"]);
    for sq in 0..20 {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    state.sites[13] = None;
    state.players[0].hand.push(card("Vast Desert"));
    let slot = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[slot].sq = 8;
    let own = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let foe = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    let burrowed = summon_token_at(&mut state, "Cave Trolls", 1, 8, Region::Underground).unwrap();
    let beside = summon_token_at(&mut state, "Bosk Troll", 1, 9, Region::Surface).unwrap();
    apply_action_with::<true, _>(
        &mut state,
        0,
        Action::AvatarPlaySite { hand_idx: 0, sq: 13 },
        &registry,
        &mut vec![],
    )
    .unwrap();
    let offers = expand_actions_with(&state, 0, &registry);
    let choose = |target_sq| Action::ChooseSiteGenesisTarget { source_sq: 13, target_sq };
    assert!(offers.contains(&choose(8)) && offers.contains(&choose(13)));
    assert!(!offers.contains(&choose(2)), "two rows away is not nearby");
    apply_action_with::<true, _>(&mut state, 0, choose(8), &registry, &mut vec![]).unwrap();
    assert_eq!([own, foe, burrowed, beside].map(|id| damage_of(&state, id)), [1, 1, 0, 0]);
    assert_eq!(state.avatar_of(1).unwrap().damage, 0);
}

#[test]
fn arbalest_cannot_grant_jormungand_ranged_but_modifies_strike_damage() {
    for copies in 0..=2 {
        let mut state = arbalest_realm();
        let serpent = sorcery_engine::effects::summon_token_at(
            &mut state, "Jormungand", 0, 0, sorcery_engine::grid::Region::Surface,
        ).unwrap();
        for _ in 0..copies {
            arbalest(&mut state, Some(serpent), 0);
        }
        state.turn += 1;
        let target = state.players[1].avatar_unit_id;
        let slot = state.unit_index(target).unwrap();
        state.units[slot].sq = 0;
        let life = state.units[slot].life;
        assert!(!expand_actions_with(&state, 0, &NoopRegistry).iter().any(
            |a| matches!(*a, Action::ShootRanged { unit_id, .. } if unit_id == serpent)
        ));
        act(&mut state, 0, Action::AttackUnit { attacker_id: serpent, target_id: target });
        assert_eq!(life - state.units[slot].life, 10 + copies);
    }
}
