use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::{HookKind, summon_token_at};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, SiteTarget};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::movement::MovePath;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn offered_step(offers: &[Action], unit_id: u16, dest: Loc) -> Option<Action> {
    [
        Action::MoveUnit { unit_id, dest },
        Action::MoveByPath {
            unit_id,
            path: MovePath::from_steps(&[dest]).unwrap(),
            attack: None,
        },
    ]
    .into_iter()
    .find(|action| offers.contains(action))
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.sites[2] = Some(Site::played(card("Valley"), 0, 2));
    state.sites[3] = Some(Site::played(card("Valley"), 0, 3));
    state
}

#[test]
fn vindictive_nation_charges_seven_when_an_opponent_destroys_it() {
    let registry = StaticScriptRegistry::build();
    let nation = card("Vindictive Nation");
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Sinkhole"), 0, 2));
    state.sites[3] = Some(Site::played(nation, 1, 3));
    let before = state.avatar_of(0).unwrap().life;
    let destroy = Action::ActivateSite { sq: 2, target: SiteTarget::Site(3) };
    let mut trace = Vec::new();

    assert!(expand_actions_with(&state, 0, &registry).contains(&destroy));
    apply_action_with::<true, _>(&mut state, 0, destroy, &registry, &mut trace).unwrap();

    assert!(state.sites[3].unwrap().is_rubble);
    assert_eq!(state.players[1].cemetery.as_slice(), &[nation]);
    assert_eq!(state.avatar_of(0).unwrap().life, before - 7);
    assert_eq!(
        trace
            .iter()
            .filter(|hit| {
                hit.card == nation
                    && hit.controller == 1
                    && matches!(hit.hook_kind, HookKind::SiteDestroyed)
            })
            .count(),
        1,
    );
}

#[test]
fn bottomless_pit_checks_airborne_on_the_entering_minion() {
    let registry = StaticScriptRegistry::build();
    for (name, survives) in [
        ("Field Laborers", false),
        ("Cloud Spirit", true),
        ("Adtonitum", true),
        ("Ancient Dragon", true),
        ("Archangel Samael", true),
        ("Askelon Phoenix", true),
        ("Bladderblimp", true),
        ("Blood Ravens", true),
        ("Caelestis", true),
        ("Daperyll Vampire", true),
        ("Desecrator Kite", true),
        ("Draconian Bonekite", true),
        ("Hounds of Ondaros", true),
        ("Ignis Rex", true),
        ("Malakhim", true),
        ("Panorama Manticore", true),
        ("Pith Imp", true),
        ("Plumed Pegasus", true),
        ("Redbreast Robin", true),
        ("Renatus Trueblood", true),
        ("Silver Valkyries", true),
        ("Sky Baron", true),
        ("Sling Pixies", true),
        ("Sturmgeist", true),
        ("The Faerie Queene", true),
        ("The Hexham Haunts", true),
        ("Tooth Faeries", true),
        ("Vampire Bats", true),
        ("Wyvern", true),
    ] {
        let mut state = realm();
        state.sites[3] = Some(Site::played(card("Bottomless Pit"), 1, 3));
        let unit_id = summon_token_at(&mut state, name, 0, 2, Region::Surface).unwrap();
        let index = state.unit_index(unit_id).unwrap();
        if name == "Archangel Samael" {
            assert!(state.units[index].ward);
        }
        state.units[index].entered_turn = 1;
        let dest = Loc {
            sq: 3,
            region: Region::Surface,
        };
        let offers = expand_actions_with(&state, 0, &registry);
        let step = offered_step(&offers, unit_id, dest).expect(name);
        apply_action_with::<false, _>(&mut state, 0, step, &registry, &mut Vec::new()).unwrap();

        assert_eq!(
            state.unit_index(unit_id).map(|index| state.units[index].sq),
            survives.then_some(3),
            "{name}"
        );
    }
}

#[test]
fn printed_charge_allows_a_paid_entrant_to_move_on_the_same_turn() {
    let registry = StaticScriptRegistry::build();
    for (name, has_charge) in [
        ("Highland Clansmen", true),
        ("Petrosian Cavalry", true),
        ("Wild Fanatic", true),
        ("War Horse", true),
        ("Fine Courser", true),
        ("Bosk Troll", false),
    ] {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
        state.sites[1] = Some(Site::played(card("Bonfire"), 0, 1));
        state.gain_mana(0, 10);
        state.players[0].hand.push(card(name));
        let cast = Action::CastMinion {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        };
        assert!(
            expand_actions_with(&state, 0, &registry).contains(&cast),
            "{name}"
        );
        apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut Vec::new()).unwrap();

        let entrant = state
            .units
            .iter()
            .find(|unit| unit.card == card(name))
            .unwrap();
        assert_eq!(entrant.entered_turn, state.turn);
        let id = entrant.id;
        let step = Action::MoveUnit {
            unit_id: id,
            dest: Loc {
                sq: 3,
                region: Region::Surface,
            },
        };
        assert_eq!(
            expand_actions_with(&state, 0, &registry).contains(&step),
            has_charge,
            "{name}"
        );
        let result = apply_action_with::<false, _>(&mut state, 0, step, &registry, &mut Vec::new());
        assert_eq!(result.is_ok(), has_charge, "{name} {result:?}");
        assert_eq!(
            state.units[state.unit_index(id).unwrap()].sq,
            if has_charge { 3 } else { 2 }
        );
    }
}

#[test]
fn printed_depth_and_void_keywords_authorize_paid_casts_and_movement() {
    let registry = StaticScriptRegistry::build();
    for (name, square, region, return_square) in [
        ("Cave Trolls", 2, Region::Underground, 2),
        ("Cemetery Rats", 2, Region::Underground, 2),
        ("Croll Morlocks", 2, Region::Underground, 2),
        ("Dirium Fomorians", 2, Region::Underground, 2),
        ("Gneissgnath Gnomes", 2, Region::Underground, 2),
        ("Muck Lampreys", 2, Region::Underground, 2),
        ("Muirid Fomorians", 2, Region::Underground, 2),
        ("Palliburrie Bats", 2, Region::Underground, 2),
        ("Pit Vipers", 2, Region::Underground, 2),
        ("Grief Larvae", 2, Region::Underground, 2),
        ("Hounds of Ondaros", 2, Region::Underground, 2),
        ("Root Spider", 2, Region::Underground, 2),
        ("The Hexham Haunts", 2, Region::Underground, 2),
        ("Coral-Reef Kelpie", 7, Region::Underwater, 7),
        ("Deep-Sea Mermaids", 7, Region::Underwater, 7),
        ("Diluvian Kraken", 7, Region::Underwater, 7),
        ("Dirium Fomorians", 7, Region::Underwater, 7),
        ("Lake Afanc", 7, Region::Underwater, 7),
        ("Muck Lampreys", 7, Region::Underwater, 7),
        ("Muirid Fomorians", 7, Region::Underwater, 7),
        ("Nommo Monitor", 7, Region::Underwater, 7),
        ("Porcupine Pufferfish", 7, Region::Underwater, 7),
        ("Sea Witch", 7, Region::Underwater, 7),
        ("Shoggoth", 7, Region::Underwater, 7),
        ("Swan Maidens", 7, Region::Underwater, 7),
        ("Hearkening Kraken", 7, Region::Underwater, 7),
        ("Hounds of Ondaros", 7, Region::Underwater, 7),
        ("Salmon of Knowledge", 7, Region::Underwater, 7),
        ("Shellycoat", 7, Region::Underwater, 7),
        ("Unland Eel", 7, Region::Underwater, 7),
        ("Caelestis", 8, Region::Void, 7),
        ("Barging Barghest", 8, Region::Void, 7),
        ("Croll Morlocks", 8, Region::Void, 7),
        ("Gibbous Nightgaunts", 8, Region::Void, 7),
        ("Nommo Monitor", 8, Region::Void, 7),
        ("Shoggoth", 8, Region::Void, 7),
        ("Hauntless Head", 8, Region::Void, 7),
        ("Headless Haunt", 8, Region::Void, 7),
        ("Hounds of Ondaros", 8, Region::Void, 7),
        ("Spectral Stalker", 8, Region::Void, 7),
        ("Wills-o'-the-Wisp", 8, Region::Void, 7),
    ] {
        let mut state = realm();
        state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
        state.sites[7] = Some(Site::played(card("Pond"), 0, 7));
        state.sites[0] = Some(Site::played(card("Spire"), 0, 0));
        state.sites[5] = Some(Site::played(card("Bonfire"), 0, 5));
        state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
        state.sites[10] = Some(Site::played(card("Bonfire"), 0, 10));
        state.sites[11] = Some(Site::played(card("Pond"), 0, 11));
        // Keep draw and discard Genesis effects from exhausting the spellbook.
        state.players[0].spellbook.extend([card("Zap!"); 3]);
        state.gain_mana(0, 10);
        state.players[0].hand.push(card(name));
        let legal = Action::CastMinion {
            hand_idx: 0,
            sq: square,
            region,
        };
        let illegal = Action::CastMinion {
            hand_idx: 0,
            sq: if square == 2 { 7 } else { 2 },
            region,
        };
        let offers = expand_actions_with(&state, 0, &registry);
        assert!(
            offers.contains(&legal) && !offers.contains(&illegal),
            "{name}"
        );
        let before = state.available_mana(0);
        assert!(
            apply_action_with::<false, _>(&mut state, 0, illegal, &registry, &mut Vec::new())
                .is_err(),
            "{name}"
        );
        assert_eq!(state.available_mana(0), before);
        assert_eq!(state.players[0].hand, [card(name)]);

        apply_action_with::<false, _>(&mut state, 0, legal, &registry, &mut Vec::new()).unwrap();
        let slot = state
            .units
            .iter()
            .position(|unit| unit.card == card(name))
            .unwrap();
        assert_eq!(
            (state.units[slot].sq, state.units[slot].region),
            (square, region)
        );
        state.units[slot].entered_turn = state.turn - 1;
        let id = state.units[slot].id;
        let dest = Loc { sq: return_square, region: Region::Surface };
        let offers = expand_actions_with(&state, 0, &registry);
        let step = offered_step(&offers, id, dest).expect(name);
        apply_action_with::<false, _>(&mut state, 0, step, &registry, &mut Vec::new()).unwrap();
        let unit = &state.units[state.unit_index(id).unwrap()];
        assert_eq!((unit.sq, unit.region), (return_square, Region::Surface));
    }
}

#[test]
fn printed_lethal_needs_positive_strike_damage_to_kill() {
    let registry = StaticScriptRegistry::build();
    for (name, lethal) in [
        ("Noxious Corpse", true),
        ("Plague Rat", true),
        ("Sir Priamus", true),
        ("Panorama Manticore", true),
        ("Sirocco Scorpions", true),
        ("Field Laborers", false),
    ] {
        for warded in [false, true] {
            let mut state = realm();
            let attacker = summon_token_at(&mut state, name, 0, 2, Region::Surface).unwrap();
            let defender =
                summon_token_at(&mut state, "Bosk Troll", 1, 2, Region::Surface).unwrap();
            let attacker_slot = state.unit_index(attacker).unwrap();
            let defender_slot = state.unit_index(defender).unwrap();
            state.units[attacker_slot].entered_turn = state.turn - 1;
            state.units[defender_slot].power_mod = 3;
            state.units[defender_slot].ward = warded;
            assert!(
                state.unit_attack(&state.units[attacker_slot])
                    < state.unit_defence(&state.units[defender_slot])
            );

            let attack = Action::AttackUnit {
                attacker_id: attacker,
                target_id: defender,
            };
            assert!(
                expand_actions_with(&state, 0, &registry).contains(&attack),
                "{name}"
            );
            apply_action_with::<false, _>(&mut state, 0, attack, &registry, &mut Vec::new())
                .unwrap();

            let surviving = state.unit_index(defender).map(|slot| &state.units[slot]);
            assert_eq!(
                surviving.is_none(),
                lethal && !warded,
                "{name} warded={warded}"
            );
            if warded {
                let defender = surviving.unwrap();
                assert_eq!((defender.damage, defender.ward), (0, false), "{name}");
            }
        }
    }
}

#[test]
fn printed_ranged_strikes_the_first_unit_without_retaliation() {
    use sorcery_engine::grid::CardinalDirection::East;

    let registry = StaticScriptRegistry::build();
    for (name, damage) in [
        ("Belmotte Longbowmen", 3),
        ("Sherwood Huntress", 2),
        ("Hunting Party", 3),
        ("Sir Bors the Younger", 4),
        ("Sling Pixies", 1),
        ("Yourke Crossbowmen", 3),
    ] {
        let mut state = realm();
        state.sites[4] = Some(Site::played(card("Valley"), 1, 4));
        let archer = summon_token_at(&mut state, name, 0, 2, Region::Surface).unwrap();
        let first = summon_token_at(&mut state, "Bosk Troll", 1, 3, Region::Surface).unwrap();
        let farther = summon_token_at(&mut state, "Bosk Troll", 1, 4, Region::Surface).unwrap();
        let archer_slot = state.unit_index(archer).unwrap();
        let first_slot = state.unit_index(first).unwrap();
        state.units[archer_slot].entered_turn = state.turn - 1;
        state.units[first_slot].power_mod = 3;

        let shoot = Action::ShootRanged {
            unit_id: archer,
            direction: East,
        };
        assert!(
            expand_actions_with(&state, 0, &registry).contains(&shoot),
            "{name}"
        );
        // Clear the near square to distinguish Ranged 2 from ordinary Ranged.
        let mut clear = state.clone();
        clear.sites[1] = Some(Site::played(card("Valley"), 1, 1));
        clear.units[first_slot].sq = 1;
        let far_slot = clear.unit_index(farther).unwrap();
        clear.units[far_slot].power_mod = 3;
        if expand_actions_with(&clear, 0, &registry).contains(&shoot) {
            apply_action_with::<false, _>(&mut clear, 0, shoot, &registry, &mut Vec::new()).unwrap();
        }
        let expected = if name == "Sir Bors the Younger" { damage } else { 0 };
        assert_eq!(clear.units[far_slot].damage, expected, "{name} at range two");

        apply_action_with::<false, _>(&mut state, 0, shoot, &registry, &mut Vec::new()).unwrap();

        let archer = &state.units[state.unit_index(archer).unwrap()];
        assert_eq!((archer.damage, archer.tapped), (0, true), "{name}");
        assert_eq!(
            state.units[state.unit_index(first).unwrap()].damage,
            damage,
            "{name}"
        );
        assert_eq!(
            state.units[state.unit_index(farther).unwrap()].damage,
            0,
            "{name}"
        );
        assert!(!state.has_pending_response());
    }
}

// "Whenever a non-Airborne minion enters this site, kill it." A Frog has 0 defence, so counting the
// kill as damage up to its defence left it alive.
#[test]
fn bottomless_pit_kills_a_frog() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("Bottomless Pit"), 0, 7));
    let frog = summon_token_at(&mut state, "Frog", 0, 6, Region::Surface).unwrap();
    let slot = state.unit_index(frog).unwrap();
    state.units[slot].entered_turn = 0;
    let dest = Loc { sq: 7, region: Region::Surface };
    let step = offered_step(&expand_actions_with(&state, 0, &registry), frog, dest).unwrap();
    apply_action_with::<false, _>(&mut state, 0, step, &registry, &mut Vec::new()).unwrap();
    assert!(state.unit_index(frog).is_none());
}
