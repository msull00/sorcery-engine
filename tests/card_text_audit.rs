//! Cards whose handlers once departed from their printed text. Each case plays
//! the card where the departure showed.
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::geometry::occupied_squares;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, Activation, AttackTarget, CastSource, CastTarget, CostChoice, DeckChoice, DeckSpec, DisplaceTarget, MovementTarget,
    Picks, Placement, SiteTarget, SwapTarget, WardBearer, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{CardinalDirection, Loc, Region};
use sorcery_engine::session::Player;
use sorcery_engine::movement::MovePath;
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site, Unit};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

/// Player 0 has a Valley on squares 0 to 2, 5 to 8 and 11 to 13, and sites of the
/// other elements on the rest. The Avatars stand on squares 0 and 19 of the 5 by 4 realm.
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
    for sq in 0..20 {
        site(&mut state, sq, "Valley");
    }
    for (index, sq) in [3, 4, 9, 10, 14, 15, 16, 17, 18].into_iter().enumerate() {
        site(&mut state, sq, ["Spire", "Arid Desert", "Stream"][index % 3]);
    }
    state.sites[19].as_mut().unwrap().controller = 1;
    for (player, sq) in [(0, 0), (1, 19)] {
        let id = avatar(&state, player);
        unit_mut(&mut state, id).sq = sq;
        state.players[usize::from(player)].hand.clear();
        state.gain_mana(player, 30);
    }
    state
}

fn site(state: &mut GameState, sq: u8, name: &str) {
    state.sites[usize::from(sq)] = Some(Site::played(card(name), 0, sq));
}

fn avatar(state: &GameState, player: u8) -> u16 {
    state.players[usize::from(player)].avatar_unit_id
}

fn unit(state: &GameState, id: u16) -> Unit {
    state.units[state.unit_index(id).unwrap()]
}

fn unit_mut(state: &mut GameState, id: u16) -> &mut Unit {
    let index = state.unit_index(id).unwrap();
    &mut state.units[index]
}

fn alive(state: &GameState, id: u16) -> bool {
    sorcery_engine::effects::unit_is_alive(state, id)
}

fn put(state: &mut GameState, name: &str, player: u8, sq: u8, region: Region) -> u16 {
    let id = summon_token_at(state, name, player, sq, region).unwrap();
    unit_mut(state, id).entered_turn = 1;
    id
}

fn artifact(state: &mut GameState, name: &str, sq: u8, region: Region, bearer: Option<u16>) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    let controller = bearer.map_or(0, |id| unit(state, id).controller);
    state.artifacts.push(Artifact {
        id, card: card(name), owner: controller, controller, sq, region,
        carried_by: bearer, tapped: false, facing: 0,
    });
    id
}

fn aura(state: &mut GameState, name: &str, sq_mask: u32) -> u16 {
    let id = state.next_id;
    state.next_id += 1;
    let entered_turn = state.turn;
    state.auras.push(Aura {
        animation: None, copied_from: None, mesmerism: None, owner: 0, id, card: card(name),
        controller: 0, sq_mask, entered_turn, entered_at: u32::from(id), border: None,
    });
    id
}

fn actions(state: &GameState) -> Vec<Action> {
    expand_actions_with(state, state.action_player(), &StaticScriptRegistry::build())
}

fn act(state: &mut GameState, action: Action) {
    let player = state.action_player();
    apply_action_with::<false, _>(state, player, action, &StaticScriptRegistry::build(), &mut Vec::new())
        .unwrap_or_else(|e| panic!("{action:?}: {e}"));
}

/// Plays the first offered action that `wanted` accepts.
fn choose(state: &mut GameState, wanted: impl Fn(&Action) -> bool) {
    let offered = actions(state);
    let action = *offered.iter().find(|a| wanted(a)).unwrap_or_else(|| panic!("not among {offered:?}"));
    act(state, action);
}

/// The casts offered for a Magic in player 0's hand, as (square, unit) targets.
fn targets(state: &mut GameState, name: &str) -> Vec<(Option<u8>, Option<u16>)> {
    state.players[0].hand = vec![card(name)];
    actions(state).into_iter().filter_map(|action| match action {
        Action::CastMagic { target_sq, target_unit, .. } => Some((target_sq, target_unit)),
        _ => None,
    }).collect()
}

fn cast(state: &mut GameState, name: &str, sq: Option<u8>, id: Option<u16>) {
    let offered = targets(state, name);
    let &(target_sq, target_unit) = offered.iter()
        .find(|(at, on)| (sq.is_none() || *at == sq) && (id.is_none() || *on == id))
        .unwrap_or_else(|| panic!("{name} at {sq:?} on {id:?} is not among {offered:?}"));
    let caster_id = avatar(state, 0);
    act(state, Action::CastMagic { hand_idx: 0, caster_id, target_sq, target_unit });
}

fn summon(state: &mut GameState, name: &str, sq: u8, region: Region) -> u16 {
    state.players[0].hand = vec![card(name)];
    act(state, Action::CastMinion { hand_idx: 0, sq, region });
    state.units.iter().rev().find(|unit| unit.card == card(name)).unwrap().id
}

fn summon_squares(state: &mut GameState, name: &str) -> Vec<u8> {
    state.players[0].hand = vec![card(name)];
    actions(state).into_iter().filter_map(|action| match action {
        Action::CastMinion { sq, region: Region::Surface, .. } => Some(sq),
        _ => None,
    }).collect()
}

fn abilities(state: &GameState, id: u16) -> Vec<Activation> {
    actions(state).into_iter().filter_map(|action| match action {
        Action::ActivateAbility { source_id, ability } if source_id == id => Some(ability),
        _ => None,
    }).collect()
}

const SURFACE: Region = Region::Surface;
const BELOW: Region = Region::Underground;

// --- "Nearby" and "adjacent" stay in one region, except for sites, voids and squares ---

#[test]
fn lone_wolf_ignores_allies_in_another_region() {
    let mut state = realm();
    let ally = put(&mut state, "Barrow Wight", 0, 13, BELOW);
    assert!(summon_squares(&mut state, "Lone Wolf").contains(&13));
    unit_mut(&mut state, ally).region = SURFACE;
    assert!(!summon_squares(&mut state, "Lone Wolf").contains(&13));
}

#[test]
fn queen_guinevere_targets_only_within_her_region() {
    let mut state = realm();
    let queen = put(&mut state, "Queen Guinevere", 0, 7, SURFACE);
    let ally = put(&mut state, "Barrow Wight", 0, 13, BELOW);
    unit_mut(&mut state, ally).tapped = true;
    assert!(abilities(&state, queen).is_empty());
    unit_mut(&mut state, ally).region = SURFACE;
    assert_eq!(abilities(&state, queen).len(), 1);
}

#[test]
fn bonfire_and_holy_ground_reach_only_their_own_regions() {
    let mut state = realm();
    state.sites[6] = None;
    state.sites[12] = None;
    let near = artifact(&mut state, "Flaming Sword", 1, SURFACE, None);
    let lost = artifact(&mut state, "Flaming Sword", 12, Region::Void, None);
    state.players[0].hand = vec![card("Bonfire")];
    act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    choose(&mut state, |a| *a == Action::ChoosePayment { pay: true });
    let left: Vec<u16> = state.artifacts.iter().map(|a| a.id).collect();
    assert!(!left.contains(&near) && left.contains(&lost));

    let mut state = realm();
    state.sites[6] = None;
    state.sites[12] = None;
    let enemy = avatar(&state, 1);
    unit_mut(&mut state, enemy).sq = 12;
    unit_mut(&mut state, enemy).region = Region::Void;
    for player in [0, 1] {
        let id = avatar(&state, player);
        unit_mut(&mut state, id).life = 10;
    }
    state.players[0].hand = vec![card("Holy Ground")];
    act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    assert_eq!([0, 1].map(|player| unit(&state, avatar(&state, player)).life), [13, 10]);
}

#[test]
fn a_spell_that_names_an_ally_without_targeting_reaches_every_region() {
    let mut state = realm();
    let ally = put(&mut state, "Barrow Wight", 0, 13, BELOW);
    for name in ["Blaze", "Charge", "Gigantism", "Ground Slam", "Invigorate", "Raze", "Spin Attack"] {
        assert!(targets(&mut state, name).iter().any(|&(_, id)| id == Some(ally)), "{name}");
    }
    let power = state.unit_power(&unit(&state, ally));
    cast(&mut state, "Gigantism", None, Some(ally));
    assert_eq!(state.unit_power(&unit(&state, ally)), power + 6);
}

#[test]
fn bless_and_four_fat_frogs_choose_sites_in_another_region() {
    let mut state = realm();
    let caster = avatar(&state, 0);
    unit_mut(&mut state, caster).region = Region::Void;
    state.sites[0] = None;
    cast(&mut state, "Bless", Some(1), None);
    assert!(state.sites[1].unwrap().ward);
    cast(&mut state, "Four Fat Frogs", Some(13), None);
    let frogs = state.units.iter().filter(|u| u.sq == 13 && u.region == SURFACE).count();
    assert_eq!(frogs, 4);
}

#[test]
fn sjaelstrom_leaves_auras_in_another_region() {
    for (region, left) in [(SURFACE, 0), (BELOW, 1)] {
        let mut state = realm();
        let caster = avatar(&state, 0);
        unit_mut(&mut state, caster).region = region;
        aura(&mut state, "Abundance", 0b110_0011);
        cast(&mut state, "Sjaelström", None, None);
        assert_eq!(state.auras.len(), left, "{region:?}");
    }
}

// --- "Automatons are artifacts that are minions" ---

#[test]
fn effects_that_destroy_artifacts_destroy_automatons() {
    for (name, sq) in [("Raze", None), ("Disenchant", Some(1)), ("Unravel", Some(1)), ("Blasphemy", None)] {
        let mut state = realm();
        let at = sq.unwrap_or(0);
        let golem = put(&mut state, "Clay Golem", 1, at, SURFACE);
        let troll = put(&mut state, "Cave Trolls", 1, at, SURFACE);
        cast(&mut state, name, sq, None);
        assert_eq!((alive(&state, golem), alive(&state, troll)), (false, true), "{name}");
    }
    let mut state = realm();
    let golem = put(&mut state, "Clay Golem", 1, 1, SURFACE);
    let troll = put(&mut state, "Cave Trolls", 1, 1, SURFACE);
    assert!(!targets(&mut state, "Shatter").contains(&(None, Some(troll))));
    cast(&mut state, "Shatter", None, Some(golem));
    assert!(!alive(&state, golem), "Shatter");
    let golem = put(&mut state, "Clay Golem", 1, 13, SURFACE);
    summon(&mut state, "Vandal Imp", 6, SURFACE);
    assert!(!alive(&state, golem), "Vandal Imp");
    let golem = put(&mut state, "Clay Golem", 1, 13, SURFACE);
    let wraith = put(&mut state, "Aria Wraith", 0, 8, SURFACE);
    unit_mut(&mut state, wraith).stealth = true;
    let ability = abilities(&state, wraith)[0];
    act(&mut state, Action::ActivateAbility { source_id: wraith, ability });
    assert!(!alive(&state, golem) && alive(&state, wraith), "Aria Wraith");
}

/// An artifact that Infusion Factory makes an Automaton.
fn animated(state: &mut GameState, name: &str, sq: u8, factory: u8) -> u16 {
    site(state, factory, "Infusion Factory");
    let id = artifact(state, name, sq, SURFACE, None);
    sorcery_engine::engine::check_state_based(state);
    assert!(state.unit_index(id).is_some(), "{name} is an Automaton");
    id
}

/// Codex, Disabled: a disabled minion "has no abilities". Being an artifact isn't one.
#[test]
fn a_disabled_automaton_is_still_an_artifact() {
    for (name, sq) in [
        ("Raze", None), ("Disenchant", Some(1)), ("Unravel", Some(1)), ("Blasphemy", None), ("Vandal Imp", None),
    ] {
        let mut state = realm();
        let at = sq.unwrap_or(0);
        let sword = animated(&mut state, "Sword and Shield", at, if at == 0 { 5 } else { 6 });
        let troll = put(&mut state, "Cave Trolls", 1, at, SURFACE);
        cast(&mut state, "Freeze", None, Some(sword));
        assert!(unit(&state, sword).is_disabled());
        if name == "Vandal Imp" {
            summon(&mut state, name, 13, SURFACE);
        } else {
            cast(&mut state, name, sq, None);
        }
        assert_eq!((alive(&state, sword), alive(&state, troll)), (false, true), "{name}");
    }
}

/// Codex, Animate: an animated card is a minion "in addition to its other types", so it keeps what its
/// card does. Each case reports something that the artifact on square 6 changes.
#[test]
fn an_animated_artifact_keeps_its_own_abilities() {
    type Case = (&'static str, fn(&mut GameState, u16) -> i32);
    fn life(state: &GameState, player: u8) -> i32 {
        unit(state, avatar(state, player)).life.into()
    }
    fn hurt_goons(state: &mut GameState, sq: u8) -> i32 {
        let goons = put(state, "Ogre Goons", 1, sq, SURFACE);
        act(state, Action::EndTurn);
        alive(state, goons).into()
    }
    let cases: [Case; 18] = [
        ("Sentinel Trap", |state, _| hurt_goons(state, 11)),
        ("Pendulum of Peril", |state, _| {
            let goons = put(state, "Ogre Goons", 1, 11, SURFACE);
            act(state, Action::EndTurn);
            if let Some(&action) = actions(state).iter().find(|a| format!("{a:?}").contains("11")) { act(state, action); }
            alive(state, goons).into()
        }),
        ("Belfry", |state, _| {
            let ally = put(state, "Foot Soldier", 0, 11, SURFACE);
            unit_mut(state, ally).tapped = true;
            act(state, Action::EndTurn);
            unit(state, ally).tapped.into()
        }),
        ("Red Rock of Ravannis", |state, _| {
            let sword = artifact(state, "Sword and Shield", 16, SURFACE, None);
            act(state, Action::EndTurn);
            state.artifacts.iter().find(|a| a.id == sword).unwrap().sq.into()
        }),
        ("Algor Omphalos", |state, id| {
            act(state, Action::EndTurn);
            state.private_spell_at(id, 0, 0).is_some().into()
        }),
        ("Horn of Caerleon", |state, _| {
            let ally = put(state, "Foot Soldier", 0, 11, SURFACE);
            state.unit_keywords(&unit(state, ally)).has(Keywords::CHARGE).into()
        }),
        ("Cold Iron Rod", |state, _| {
            let faerie = put(state, "Shellycoat", 0, 6, SURFACE);
            sorcery_engine::engine::check_state_based(state);
            unit(state, faerie).is_disabled().into()
        }),
        ("Blightstone", |state, _| {
            site(state, 6, "Spire");
            state.thresholds_of(0).air.into()
        }),
        ("Shrine of the Dragonlord", |state, _| state.thresholds_of(0).air.into()),
        ("Scarecrow", |state, _| summon_squares(state, "Sling Pixies").contains(&6).into()),
        ("Bailey", |state, _| {
            let enemy = put(state, "Foot Soldier", 1, 11, SURFACE);
            act(state, Action::EndTurn);
            choose(state, |a| matches!(a, Action::DrawChoice { .. }));
            actions(state).iter().filter(|a| format!("{a:?}").contains(&format!("unit_id: {enemy}"))).count() as i32
        }),
        ("Thumb Screws", |state, _| {
            unit_mut(state, avatar(state, 0)).sq = 11;
            cast(state, "Blaze", None, None);
            life(state, 0)
        }),
        ("Iron Maiden", |state, _| {
            unit_mut(state, avatar(state, 1)).sq = 11;
            act(state, Action::EndTurn);
            choose(state, |a| matches!(a, Action::DrawChoice { .. }));
            life(state, 1)
        }),
        ("Chains of Prometheus", |state, _| {
            let strongest = put(state, "Ogre Goons", 1, 18, SURFACE);
            act(state, Action::EndTurn);
            choose(state, |a| matches!(a, Action::DrawChoice { .. }));
            unit(state, strongest).tapped.into()
        }),
        ("Maddening Bells", |state, _| {
            unit_mut(state, avatar(state, 0)).sq = 11;
            let before = state.available_mana(0);
            cast(state, "Blaze", None, None);
            i32::from(before - state.available_mana(0))
        }),
        ("Black Obelisk", |state, _| {
            act(state, Action::EndTurn);
            choose(state, |a| matches!(a, Action::DrawChoice { .. }));
            act(state, Action::EndTurn);
            life(state, 0)
        }),
        ("Pile of Skulls", |state, id| {
            state.players[0].cemetery.push(card("Foot Soldier"));
            let offered = abilities(state, id);
            if let Some(&ability) = offered.first() {
                act(state, Action::ActivateAbility { source_id: id, ability });
                assert!(state.units.iter().any(|unit| unit.card == card("Skeleton") && unit.sq == 6));
            }
            offered.len() as i32
        }),
        ("Battering Ram", |state, id| {
            put(state, "Foot Soldier", 0, 6, SURFACE);
            artifact(state, "Belfry", 11, SURFACE, None);
            abilities(state, id).iter().filter(|a| matches!(a, Activation::WithUnit { .. })).count().min(1) as i32
        }),
    ];
    for (name, outcome) in cases {
        let [without, loose, animate, silenced] = [None, Some("Valley"), Some("Infusion Factory"), Some("silenced")].map(|form| {
            let mut state = realm();
            let beside = form.filter(|&form| form != "silenced").unwrap_or("Infusion Factory");
            site(&mut state, 7, if form.is_none() { "Valley" } else { beside });
            let id = form.map_or(0, |_| artifact(&mut state, name, 6, SURFACE, None));
            sorcery_engine::engine::check_state_based(&mut state);
            assert_eq!(state.unit_index(id).is_some(), form.is_some() && beside != "Valley", "{name}");
            if form == Some("silenced") { unit_mut(&mut state, id).silenced = true; }
            outcome(&mut state, id)
        });
        assert_eq!(animate, loose, "{name}");
        assert_eq!(silenced, without, "{name} is silenced");
        assert_ne!(loose, without, "{name} does nothing here");
    }
}

/// Sentinel Trap (fe620f97-8df1-4484-9eb0-d5d009777175): "The direction it is facing is tracked normally, and is
/// not affected by the Trap's movement or actions."
#[test]
fn an_animated_sentinel_trap_keeps_turning() {
    let mut state = realm();
    let trap = animated(&mut state, "Sentinel Trap", 6, 7);
    let [north, east] = [(11, "Ogre Goons"), (7, "Ogre Goons")].map(|(sq, name)| put(&mut state, name, 1, sq, SURFACE));
    act(&mut state, Action::EndTurn);
    assert_eq!([north, east].map(|id| alive(&state, id)), [false, true]);
    choose(&mut state, |a| matches!(a, Action::DrawChoice { .. }));
    act(&mut state, Action::EndTurn);
    assert!(!alive(&state, east), "it turned clockwise");
    site(&mut state, 7, "Valley");
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!(state.artifacts.iter().find(|a| a.id == trap).unwrap().facing, 2);
}

/// A relic that nobody carries has no controller, but the Automaton it becomes has one.
#[test]
fn an_animated_relic_works_for_its_controller() {
    let mut state = realm();
    animated(&mut state, "Pendragon Banner", 6, 7);
    let ally = put(&mut state, "Foot Soldier", 0, 11, SURFACE);
    let printed = i16::from(card("Foot Soldier").def().attack.unwrap());
    assert_eq!(state.unit_power(&unit(&state, ally)), printed + 1);

    let mut state = realm();
    let cradle = animated(&mut state, "Cradle of Etherrum", 6, 7);
    state.players[0].spellbook.push(card("Colicky Dragonettes"));
    choose(&mut state, |a| matches!(a, Action::CastSpell { source: CastSource::SpellbookTop(_), target: CastTarget::Minion { dest, .. }, .. } if dest.sq == 6));
    assert!(alive(&state, cradle) && state.units.iter().any(|unit| unit.card == card("Colicky Dragonettes") && unit.sq == 6));

    for name in ["Kythera Mechanism", "Lucky Charm"] {
        let mut state = realm();
        animated(&mut state, name, 6, 7);
        for _ in 0..8 { put(&mut state, "Ogre Goons", 1, 13, SURFACE); }
        cast(&mut state, "Lightning Bolt", Some(13), None);
        assert!(actions(&state).iter().any(|a| matches!(a, Action::ChooseRandomOutcome { .. })), "{name}");
    }

    for (name, banished) in [("Ferryman's Coin", true), ("Erik's Curiosa", true), ("Hemogoblet", false)] {
        let mut state = realm();
        state.players[0].collection.push(card("Foot Soldier"));
        let relic = animated(&mut state, name, 6, 7);
        let mana = state.available_mana(0);
        let ability = abilities(&state, relic)[0];
        act(&mut state, Action::ActivateAbility { source_id: relic, ability });
        match name {
            "Ferryman's Coin" => assert_eq!(state.available_mana(0), mana + 1),
            "Erik's Curiosa" => {
                choose(&mut state, |a| matches!(a, Action::DrawFromCollection { .. }));
                assert_eq!(state.players[0].hand.len(), 1);
            }
            _ => assert_eq!(ability, Activation::StorePower { unit_id: relic }, "it is a minion here"),
        }
        assert!(!alive(&state, relic), "{name}");
        assert_eq!(state.players[0].banished.contains(&card(name)), banished, "{name}");
    }
}

/// "Earth and Water Spellcaster ... Minions it casts must be summoned here."
#[test]
fn an_animated_omphalos_casts_by_its_own_rules() {
    let mut state = realm();
    let omphalos = animated(&mut state, "Algor Omphalos", 6, 7);
    state.players[0].spellbook.push(card("Kettletop Leprechaun"));
    act(&mut state, Action::EndTurn);
    for player in [1, 0] {
        assert_eq!(state.active_player, player);
        choose(&mut state, |a| matches!(a, Action::DrawChoice { .. }));
        if player == 1 { act(&mut state, Action::EndTurn); }
    }
    state.players[0].hand = ["Kettletop Leprechaun", "Redcap Powries"].map(card).to_vec();
    let places: Vec<u8> = actions(&state).into_iter().filter_map(|action| match action {
        Action::CastMinionWithCaster { hand_idx, caster_id, sq, .. } if caster_id == omphalos => {
            assert_eq!(hand_idx, 0, "a Fire minion");
            Some(sq)
        }
        Action::CastSpell { source: CastSource::Private(_), caster_id, target: CastTarget::Minion { dest, .. } } => {
            assert_eq!(caster_id, omphalos);
            Some(dest.sq)
        }
        _ => None,
    }).collect();
    assert!(places.len() >= 2 && places.iter().all(|&sq| sq == 6), "{places:?}");
    choose(&mut state, |a| matches!(a, Action::CastSpell { source: CastSource::Private(_), .. }));
    assert!(state.units.iter().any(|unit| unit.card == card("Kettletop Leprechaun") && unit.sq == 6));
}

/// "When the last is removed, it detonates!"
#[test]
fn an_animated_doomsday_device_counts_down_and_detonates() {
    for silenced in [false, true] {
        let mut state = realm();
        state.players[0].hand = vec![card("Doomsday Device")];
        choose(&mut state, |a| format!("{a:?}").contains("Artifact(Loc { sq: 6,") || matches!(a, Action::CastArtifact { sq: 6, .. }));
        let device = state.artifacts.iter().find(|a| a.card == card("Doomsday Device")).unwrap().id;
        site(&mut state, 7, "Infusion Factory");
        sorcery_engine::engine::check_state_based(&mut state);
        unit_mut(&mut state, device).silenced = silenced;
        for turn in 0..6 {
            assert!(alive(&state, device), "turn {turn}");
            act(&mut state, Action::EndTurn);
            choose(&mut state, |a| matches!(a, Action::DrawChoice { .. }));
        }
        assert_eq!(alive(&state, device), silenced);
        assert_eq!(unit(&state, avatar(&state, 0)).life < 20, !silenced);
    }
}

/// Acid Rain: "Silence affected sites and artifacts there."
#[test]
fn acid_rain_silences_automatons() {
    let mut state = realm();
    let [wet, dry] = [6, 1].map(|sq| put(&mut state, "Wicker Manikin", 0, sq, SURFACE));
    let mage = put(&mut state, "Apprentice Wizard", 0, 6, SURFACE);
    let casts = |state: &GameState, id| state.unit_keywords(&unit(state, id)).has(Keywords::SPELLCASTER);
    aura(&mut state, "Acid Rain", 0b11 << 6 | 0b11 << 11);
    sorcery_engine::engine::check_state_based(&mut state);
    assert_eq!([wet, dry, mage].map(|id| unit(&state, id).silenced), [true, false, false]);
    assert_eq!([wet, dry, mage].map(|id| casts(&state, id)), [false, true, true]);
    cast(&mut state, "Disenchant", Some(6), None);
    assert!(!alive(&state, wet) && state.auras.is_empty(), "a silenced Automaton is still an artifact");
    let back = put(&mut state, "Wicker Manikin", 0, 6, SURFACE);
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(casts(&state, back));
}

/// An animated card is a minion "in addition to its other types" (Codex, Animate), so an animated
/// Weapon, Monument, Instrument or Document is still one.
#[test]
fn an_animated_artifact_keeps_its_subtypes() {
    let mut state = realm();
    let sword = animated(&mut state, "Sword and Shield", 7, 12);
    state.sites[6] = None;
    state.players[0].hand = vec![card("Bonfire")];
    act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    choose(&mut state, |a| *a == Action::ChoosePayment { pay: true });
    assert!(!alive(&state, sword), "Bonfire");

    for ward in [false, true] {
        let mut state = realm();
        let throne = animated(&mut state, "The Immortal Throne", 7, 12);
        unit_mut(&mut state, throne).controller = 1;
        unit_mut(&mut state, throne).ward = ward;
        let ram = artifact(&mut state, "Battering Ram", 6, SURFACE, None);
        let soldier = put(&mut state, "Foot Soldier", 0, 6, SURFACE);
        let ability = Activation::WithUnit { unit_id: soldier, target_id: throne };
        assert_eq!(abilities(&state, ram), [ability]);
        act(&mut state, Action::ActivateAbility { source_id: ram, ability });
        assert_eq!(alive(&state, throne), ward, "Battering Ram");
    }

    let mut state = realm();
    animated(&mut state, "Golden Harp", 1, 2);
    cast(&mut state, "Necronomiconcert", None, None);
    assert_eq!(actions(&state), [0, 1].map(|sites| Action::DeclareDrawSplit { sites }), "Necronomiconcert");

    let mut state = realm();
    let deed = animated(&mut state, "Land Deed", 7, 12);
    let burners = put(&mut state, "Book Burners", 0, 13, SURFACE);
    let ability = abilities(&state, burners)[0];
    act(&mut state, Action::ActivateAbility { source_id: burners, ability });
    assert!(!alive(&state, deed) && state.players[0].banished == [card("Land Deed")], "Book Burners");
}

/// An aura that Enchantress animates is a minion too (Codex, Animate), so its Ward or Stealth
/// protects it from an opponent's targeting.
#[test]
fn ward_and_stealth_protect_an_animated_aura_from_arjaro_exorcist() {
    for (ward, stealth) in [(false, false), (true, false), (false, true)] {
        let mut state = realm();
        let own = avatar(&state, 0);
        unit_mut(&mut state, own).card = card("Enchantress");
        let abundance = aura(&mut state, "Abundance", 0b11 << 7 | 0b11 << 12);
        let victim = put(&mut state, "Cave Trolls", 1, 1, SURFACE);
        cast(&mut state, "Zap!", None, Some(victim));
        choose(&mut state, |a| *a == Action::AnimateAura { aura_id: Some(abundance) });
        unit_mut(&mut state, abundance).controller = 1;
        unit_mut(&mut state, abundance).ward = ward;
        unit_mut(&mut state, abundance).stealth = stealth;
        state.players[0].hand = vec![card("Arjaro Exorcist")];
        act(&mut state, Action::CastMinion { hand_idx: 0, sq: 6, region: SURFACE });
        act(&mut state, Action::AnimateAura { aura_id: None });
        let stays = ward || stealth;
        assert_eq!(state.auras.iter().any(|a| a.id == abundance), stays);
        assert_eq!(state.unit_index(abundance).map(|slot| state.units[slot].ward), stays.then_some(false));
    }
}

/// "The legality of the target is checked again when the effect starts to resolve" (Codex, Target).
/// An artifact that stops being a minion by then is still the chosen object, and still an artifact.
#[test]
fn a_target_artifact_that_stops_being_a_minion_is_still_the_target() {
    for name in ["Displace", "Swap", "Shatter", "Bury"] {
        let mut state = realm();
        let me = avatar(&state, 0);
        artifact(&mut state, "Ring of Morrigan", 0, SURFACE, Some(me));
        let sword = artifact(&mut state, "Sword and Shield", 6, SURFACE, None);
        let ghost = put(&mut state, "Grösse Poltergeist", 0, 1, SURFACE);
        let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: Some(sword) };
        act(&mut state, Action::ActivateAbility { source_id: ghost, ability });
        assert!(state.unit_index(sword).is_some());
        let soldier = put(&mut state, "Foot Soldier", 0, 13, SURFACE);
        state.players[0].hand = vec![card(name)];
        choose(&mut state, |action| match *action {
            Action::CastSpell { target: CastTarget::Displace(DisplaceTarget::Minion { unit_id, .. }), .. } => unit_id == sword,
            Action::CastSpell { target: CastTarget::Swap {
                first: SwapTarget::Minion { unit_id: first, .. }, second: SwapTarget::Minion { unit_id: second, .. },
            }, .. } => [first, second] == [sword, soldier] || [first, second] == [soldier, sword],
            Action::CastMagic { target_unit, .. } => target_unit == Some(sword),
            _ => false,
        });
        // The Ring's damage kills the Poltergeist before the spell resolves.
        act(&mut state, Action::ChooseTarget { target_id: Some(ghost) });
        assert!(!alive(&state, ghost) && state.unit_index(sword).is_none());
        if name == "Displace" {
            choose(&mut state, |a| *a == Action::ChooseDestination { dest: Loc { sq: 12, region: SURFACE } });
        }
        let at = state.artifacts.iter().find(|a| a.id == sword).map(|a| (a.sq, a.region));
        let expected = match name {
            "Displace" => Some((12, SURFACE)),
            "Swap" => Some((13, SURFACE)),
            "Shatter" => None,
            _ => Some((6, Region::Underground)),
        };
        assert_eq!(at, expected, "{name}");
        if name == "Swap" { assert_eq!(unit(&state, soldier).sq, 6); }
    }
}

/// "Monuments are an artifact subtype" (Codex, Monument), and the Codex changelog calls the
/// Gargoyle's Monument form its "artifact form".
#[test]
fn a_monastery_gargoyle_is_an_artifact_only_as_a_monument() {
    for monument in [false, true] {
        let mut state = realm();
        let gargoyle = put(&mut state, "Monastery Gargoyle", 0, 1, SURFACE);
        for _ in 0..2 {
            act(&mut state, Action::EndTurn);
            choose(&mut state, |a| *a == Action::ChooseEntity { entity_id: (!monument).then_some(gargoyle) });
            act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
        }
        cast(&mut state, "Unravel", Some(1), None);
        assert_eq!(alive(&state, gargoyle), !monument);
    }
}

// --- Wards ---

#[test]
fn a_ward_on_the_site_stops_an_ability_that_targets_a_location_there() {
    let mut state = realm();
    let troll = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
    let mut warded = Site::played(card("Valley"), 1, 7);
    warded.ward = true;
    state.sites[7] = Some(warded);
    summon(&mut state, "Hailstriker", 6, SURFACE);
    choose(&mut state, |a| matches!(a, Action::ChooseGenesisTarget { at: Some(at), .. } if at.sq == 7));
    assert_eq!((unit(&state, troll).damage, unit(&state, troll).is_disabled()), (0, false));
    assert!(!state.sites[7].unwrap().ward);

    state.sites[7].as_mut().unwrap().ward = true;
    let other = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
    summon(&mut state, "Instigator Imp", 6, SURFACE);
    assert_eq!((unit(&state, troll).damage, unit(&state, other).damage), (0, 0));
    assert!(!state.sites[7].unwrap().ward);
}

#[test]
fn a_ward_takes_the_damage_of_the_spell_that_then_disables_its_minion() {
    let mut state = realm();
    let troll = put(&mut state, "Cave Trolls", 1, 0, SURFACE);
    unit_mut(&mut state, troll).ward = true;
    cast(&mut state, "Psionic Blast", None, None);
    let hit = unit(&state, troll);
    assert_eq!((hit.damage, hit.ward, hit.is_disabled()), (0, false, true), "Psionic Blast");

    let mut state = realm();
    let troll = put(&mut state, "Cave Trolls", 1, 2, SURFACE);
    unit_mut(&mut state, troll).ward = true;
    state.players[0].hand = vec![card("Frostbolt")];
    choose(&mut state, |a| matches!(a, Action::CastMagic { .. }));
    while state.has_pending_response() {
        choose(&mut state, |a| matches!(a, Action::ChooseDirection { direction } if *direction == sorcery_engine::engine::CardinalDirection::East)
            || matches!(a, Action::ChooseProjectileHit { .. }));
    }
    let hit = unit(&state, troll);
    assert_eq!((hit.damage, hit.ward, hit.is_disabled()), (0, false, true), "Frostbolt");
}

#[test]
fn seraphim_can_give_away_its_own_ward_and_an_avatars() {
    let mut state = realm();
    let seraphim = put(&mut state, "Seraphim", 0, 1, SURFACE);
    let demon = put(&mut state, "Vile Imp", 0, 1, SURFACE);
    unit_mut(&mut state, seraphim).ward = true;
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).ward = true;
    act(&mut state, Action::EndTurn);
    let from = |id| Action::ChooseWard { bearer: Some(WardBearer::Unit(id)) };
    assert!(actions(&state).contains(&from(seraphim)) && actions(&state).contains(&from(own)));
    act(&mut state, from(own));
    assert!(!actions(&state).contains(&from(demon)), "Evil minions can't be Warded");
    act(&mut state, Action::ChooseWard { bearer: Some(WardBearer::Site(6)) });
    assert!(state.sites[6].unwrap().ward && !unit(&state, own).ward && unit(&state, seraphim).ward);
}

// --- A site's "here" and "there" cover its surface and its subsurface ---

#[test]
fn bottomless_pit_kills_a_minion_that_burrows_in() {
    let mut state = realm();
    site(&mut state, 7, "Bottomless Pit");
    let wight = put(&mut state, "Barrow Wight", 0, 6, BELOW);
    act(&mut state, Action::MoveUnit { unit_id: wight, dest: Loc { sq: 7, region: BELOW } });
    assert!(!alive(&state, wight));
}

#[test]
fn lord_of_destruction_reaches_below_the_site() {
    let mut state = realm();
    state.sites[8] = Some(Site::played(card("Valley"), 1, 8));
    let lord = put(&mut state, "Lord of Destruction", 0, 8, SURFACE);
    let wight = put(&mut state, "Barrow Wight", 0, 8, BELOW);
    act(&mut state, Action::AttackSite { attacker_id: lord, sq: 8 });
    if state.action_player() == 1 {
        choose(&mut state, |a| *a == Action::Defend { units: Picks::NONE });
    }
    assert!(state.sites[8].unwrap().is_rubble && !alive(&state, wight));
}

#[test]
fn asmodeus_destroys_the_auras_at_his_location() {
    let mut state = realm();
    let asmodeus = put(&mut state, "Asmodeus", 0, 6, SURFACE);
    unit_mut(&mut state, asmodeus).stealth = true;
    aura(&mut state, "Abundance", 0b110_0011);
    let away = aura(&mut state, "Abundance", 0b110_0011 << 2);
    let ability = abilities(&state, asmodeus)[0];
    act(&mut state, Action::ActivateAbility { source_id: asmodeus, ability });
    assert_eq!(state.auras.iter().map(|aura| aura.id).collect::<Vec<_>>(), [away]);
}

#[test]
fn accursed_tower_breaks_wards_below_it() {
    let mut state = realm();
    state.sites[6] = None;
    let trolls = put(&mut state, "Cave Trolls", 1, 7, BELOW);
    unit_mut(&mut state, trolls).ward = true;
    state.players[0].hand = vec![card("Accursed Tower")];
    act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    assert!(!unit(&state, trolls).ward);
}

// --- Oversized units occupy every one of their squares ---

/// A Mountain Giant over squares 7, 8, 12 and 13.
fn giant(state: &mut GameState, player: u8) -> u16 {
    put(state, "Mountain Giant", player, 7, SURFACE)
}

#[test]
fn nightmare_pushes_an_oversized_minion_whole() {
    let mut state = realm();
    put(&mut state, "Nightmare", 0, 13, SURFACE);
    let giant = giant(&mut state, 1);
    act(&mut state, Action::EndTurn);
    choose(&mut state, |a| matches!(a, Action::ChooseUnitStep { unit_id, dest } if *unit_id == giant && dest.sq == 6));
    assert_eq!(unit(&state, giant).sq, 6);
}

#[test]
fn harpooneers_reach_a_minion_at_their_own_water_site_and_an_oversized_one() {
    let mut state = realm();
    site(&mut state, 13, "Stream");
    let harpooneers = put(&mut state, "Ormund Harpooneers", 0, 13, SURFACE);
    let troll = put(&mut state, "Cave Trolls", 1, 13, SURFACE);
    let giant = giant(&mut state, 1);
    let mut pulls: Vec<_> = abilities(&state, harpooneers);
    pulls.sort_by_key(|pull| format!("{pull:?}"));
    assert_eq!(pulls, [Activation::PullUnit { unit_id: troll }, Activation::PullUnit { unit_id: giant }]);
    act(&mut state, Action::ActivateAbility { source_id: harpooneers, ability: Activation::PullUnit { unit_id: giant } });
    assert_eq!(unit(&state, giant).damage, 1);
}

#[test]
fn avatar_of_air_flies_an_oversized_unit_atop_his_site() {
    let mut state = realm();
    site(&mut state, 13, "Spire");
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).card = card("Avatar of Air");
    unit_mut(&mut state, own).sq = 13;
    let giant = giant(&mut state, 1);
    assert!(abilities(&state, own).iter().any(|ability| {
        matches!(ability, Activation::Printed { target_unit: Some(id), .. } if *id == giant)
    }));
}

// --- Entering, leaving and moving sites ---

#[test]
fn wayfaring_pilgrim_enters_a_corner_when_summoned_there() {
    let mut state = realm();
    summon(&mut state, "Wayfaring Pilgrim", 4, SURFACE);
    assert!(state.has_pending_response());
    let cards = state.players[0].hand.len();
    choose(&mut state, |a| *a == Action::ChooseDeck { deck: Some(DeckChoice::Spellbook) });
    assert_eq!(state.players[0].hand.len(), cards + 1);
}

#[test]
fn castle_haunt_stays_with_a_site_that_moves() {
    let mut state = realm();
    site(&mut state, 7, "Observatory");
    let haunt = summon(&mut state, "Castle Haunt", 7, SURFACE);
    state.players[0].hand = vec![card("Atlas Wanderers")];
    act(&mut state, Action::CastMinion { hand_idx: 0, sq: 7, region: SURFACE });
    choose(&mut state, |a| *a == Action::ChooseSiteGenesisTarget { source_sq: 7, target_sq: 8 });
    assert!(alive(&state, haunt) && unit(&state, haunt).sq == 8);
    assert_eq!(state.sites[8].unwrap().card, card("Observatory"));
}

// --- One effect for each source ---

#[test]
fn each_scourge_zombies_in_the_cemetery_may_return() {
    let mut state = realm();
    state.players[0].cemetery = [card("Scourge Zombies"); 2].into_iter().collect();
    let mortal = put(&mut state, "Foot Soldier", 0, 7, SURFACE);
    sorcery_engine::effects::kill_minion(&mut state, mortal);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    for _ in 0..2 {
        choose(&mut state, |a| *a == Action::ChooseEntity { entity_id: Some(mortal) });
    }
    assert_eq!(state.units.iter().filter(|u| u.card == card("Scourge Zombies") && u.sq == 7 && u.tapped).count(), 2);
}

#[test]
fn a_silenced_skeleton_can_still_be_sacrificed() {
    let mut state = realm();
    state.players[0].cemetery.push(card("Bone Jumble"));
    aura(&mut state, "Silence", 0b110_0011 << 6);
    let skeleton = put(&mut state, "Skeleton", 0, 7, SURFACE);
    assert!(unit(&state, skeleton).silenced);
    let ability = abilities(&state, skeleton)[0];
    act(&mut state, Action::ActivateAbility { source_id: skeleton, ability });
    assert!(state.units.iter().any(|u| u.card == card("Bone Jumble") && u.sq == 7));
}

#[test]
fn stitched_abomination_leaves_a_protected_cemetery_alone() {
    let mut state = realm();
    state.sites[18] = Some(Site::played(card("Wormelow Tump"), 1, 18));
    for sq in [14, 17] {
        state.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    state.players[0].cemetery.push(card("Cave Trolls"));
    state.players[1].cemetery.push(card("Cave Trolls"));
    summon(&mut state, "Stitched Abomination", 7, SURFACE);
    let owners: Vec<u8> = actions(&state).into_iter().filter_map(|a| match a {
        Action::Stitch { card: Some((owner, _)), .. } => Some(owner),
        _ => None,
    }).collect();
    assert_eq!(owners, [0]);
}

// --- Damage ---

#[test]
fn hemogolem_deals_its_controller_what_it_was_dealt() {
    let mut state = realm();
    let golem = put(&mut state, "Hemogolem", 0, 1, SURFACE);
    let own = avatar(&state, 0);
    let life = unit(&state, own).life;
    cast(&mut state, "Zap!", None, Some(golem));
    let dealt = unit(&state, golem).damage;
    assert!(dealt > 0);
    assert_eq!(unit(&state, own).life, life - dealt);
    unit_mut(&mut state, own).life = 0;
    unit_mut(&mut state, own).deaths_door = true;
    unit_mut(&mut state, own).door_turn = 1;
    cast(&mut state, "Zap!", None, Some(golem));
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)), "damage at Death's Door is a death blow");
}

#[test]
fn corpse_explosion_damages_the_units_below_a_site() {
    let mut state = realm();
    let wight = put(&mut state, "Barrow Wight", 1, 1, BELOW);
    state.players[1].cemetery = [card("Ancient Dragon"); 4].into_iter().collect();
    state.players[0].hand = vec![card("Corpse Explosion")];
    choose(&mut state, |a| matches!(a, Action::CastMagic { .. }));
    for _ in 0..20 {
        if !state.has_pending_response() { break; }
        choose(&mut state, |a| !matches!(a, Action::FinishSelection));
    }
    assert!(!alive(&state, wight));
}

// --- Artifacts ---

#[test]
fn man_made_ice_age_disables_a_false_idol() {
    for disabled in [false, true] {
        let mut state = realm();
        artifact(&mut state, "False Idol", 7, SURFACE, None);
        if disabled { aura(&mut state, "Man-made Ice Age", 0b110_0011 << 6); }
        let far = put(&mut state, "Foot Soldier", 0, 19, SURFACE);
        let near = put(&mut state, "Foot Soldier", 0, 2, SURFACE);
        act(&mut state, Action::MoveUnit { unit_id: far, dest: Loc { sq: 18, region: SURFACE } });
        act(&mut state, Action::MoveUnit { unit_id: near, dest: Loc { sq: 1, region: SURFACE } });
        assert_eq!(state.players[1].hand.len(), usize::from(!disabled));
    }
}

#[test]
fn spear_of_destiny_reaches_a_stealthed_minion() {
    let mut state = realm();
    let own = avatar(&state, 0);
    let spear = artifact(&mut state, "Spear of Destiny", 0, SURFACE, Some(own));
    let hidden = put(&mut state, "Lone Wolf", 1, 18, SURFACE);
    unit_mut(&mut state, hidden).stealth = true;
    assert!(abilities(&state, spear).iter().any(|ability| {
        matches!(ability, Activation::Printed { target_unit: Some(id), .. } if *id == hidden)
    }));
}

#[test]
fn a_silenced_animated_flood_stops_flooding() {
    let mut state = realm();
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).card = card("Enchantress");
    let flood = aura(&mut state, "Flood", 0b110_0011 << 6);
    let victim = put(&mut state, "Cave Trolls", 1, 1, SURFACE);
    cast(&mut state, "Zap!", None, Some(victim));
    choose(&mut state, |a| *a == Action::AnimateAura { aura_id: Some(flood) });
    let flooded = |state: &GameState| state.terrain_masks().water & 0b110_0011 << 6;
    assert_ne!(flooded(&state), 0);
    aura(&mut state, "Silence", 0b110_0011 << 6);
    put(&mut state, "Cave Trolls", 1, 4, SURFACE); // Settles the new Aura.
    assert!(unit(&state, flood).silenced);
    assert_eq!(flooded(&state), 0);
}

// --- Second pass ---

#[test]
fn endless_fence_keeps_minions_in_the_void_out_of_both_levels() {
    // Square 4 is a site apart from the fence's span of land.
    for fence in [false, true] {
        let mut state = realm();
        for sq in [8, 9, 12, 14, 18] { state.sites[sq] = None; }
        if fence { site(&mut state, 7, "Endless Fence"); }
        let mole = put(&mut state, "Dormant Monstrosity", 0, 8, Region::Void);
        unit_mut(&mut state, mole).extra_keywords.0 |= Keywords::BURROWING;
        let mut into: Vec<Region> = actions(&state).into_iter().filter_map(|a| match a {
            Action::MoveUnit { unit_id, dest } if unit_id == mole && dest.sq == 7 => Some(dest.region),
            _ => None,
        }).collect();
        into.sort_by_key(|region| *region as u8);
        assert_eq!(into, if fence { vec![] } else { vec![SURFACE, BELOW] });
    }
}

#[test]
fn hellmouth_grants_nothing_in_the_void() {
    let mut state = realm();
    site(&mut state, 7, "Hellmouth");
    state.sites[6] = None;
    let near = put(&mut state, "Vile Imp", 0, 8, SURFACE);
    let lost = put(&mut state, "Vile Imp", 0, 6, Region::Void);
    let burrows = |id| state.unit_keywords(&unit(&state, id)).has(Keywords::BURROWING);
    assert_eq!([near, lost].map(burrows), [true, false]);
}

#[test]
fn smoldering_hollow_adds_nothing_to_damage_in_the_void() {
    for (region, more) in [(SURFACE, 1), (Region::Void, 0)] {
        let mut state = realm();
        let caster = avatar(&state, 0);
        unit_mut(&mut state, caster).sq = 2;
        state.sites[6] = None;
        state.players[0].hand = vec![card("Smoldering Hollow")];
        act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
        if region == Region::Void { state.sites[2] = None; }
        unit_mut(&mut state, caster).region = region;
        let victim = put(&mut state, "Dormant Monstrosity", 1, 2, region);
        cast(&mut state, "Zap!", None, Some(victim));
        assert_eq!(unit(&state, victim).damage, 1 + more, "{region:?}");
    }
}

#[test]
fn altar_of_malachai_works_once_even_after_it_moves() {
    let mut state = realm();
    state.sites[7] = Some(Site { entered_at: 9, ..Site::played(card("Altar of Malachai"), 0, 7) });
    let doom = |state: &mut GameState| {
        let own = avatar(state, 0);
        let own = unit_mut(state, own);
        (own.life, own.deaths_door, own.door_turn) = (0, true, 1);
        cast(state, "Zap!", None, Some(avatar(state, 0)));
    };
    let first = put(&mut state, "Foot Soldier", 0, 7, SURFACE);
    doom(&mut state);
    choose(&mut state, |a| *a == Action::ChooseEntity { entity_id: Some(first) });
    assert!(!alive(&state, first) && state.phase != Phase::Over);
    summon(&mut state, "Atlas Wanderers", 7, SURFACE);
    choose(&mut state, |a| *a == Action::ChooseSiteGenesisTarget { source_sq: 7, target_sq: 8 });
    assert_eq!(state.sites[8].unwrap().card, card("Altar of Malachai"));
    put(&mut state, "Foot Soldier", 0, 8, SURFACE);
    doom(&mut state);
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}

#[test]
fn abyssal_assault_needs_a_monster_that_can_deal_damage() {
    for disabled in [false, true] {
        let mut state = realm();
        let monster = put(&mut state, "Dormant Monstrosity", 0, 1, SURFACE);
        put(&mut state, "Cave Trolls", 1, 2, SURFACE);
        unit_mut(&mut state, monster).disabled = disabled;
        cast(&mut state, "Abyssal Assault", None, None);
        assert_eq!(state.has_pending_response(), !disabled);
    }
}

#[test]
fn an_oversized_minion_discounts_from_each_of_its_squares() {
    let mut state = realm();
    state.sites[4] = None;
    let mana = state.available_mana(0);
    // Over squares 2, 3, 7 and 8. Only 3 is adjacent to the corner.
    put(&mut state, "Mountain Giant", 1, 2, SURFACE);
    state.players[0].hand = vec![card("Dormant Monstrosity")];
    act(&mut state, Action::CastMinion { hand_idx: 0, sq: 4, region: Region::Void });
    assert_eq!(mana - state.available_mana(0), 5);
}

#[test]
fn terraform_leaves_rubble_alone() {
    let mut state = realm();
    state.sites[7].as_mut().unwrap().is_rubble = true;
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).sq = 2;
    cast(&mut state, "Terraform", None, None);
    while state.has_pending_response() { choose(&mut state, |_| true); }
    assert!(state.sites[7].unwrap().is_rubble);
}

#[test]
fn an_oversized_minion_can_fish_from_any_of_its_squares() {
    let mut state = realm();
    site(&mut state, 13, "Stream");
    put(&mut state, "Salmon of Knowledge", 1, 13, Region::Underwater);
    let giant = giant(&mut state, 0);
    assert!(abilities(&state, giant).iter().any(|a| matches!(a, Activation::TapForRoll { .. })));
}

#[test]
fn bluecap_knockers_keep_their_site_from_being_modified() {
    let covered = 0b110_0011 << 6;
    let mut state = realm();
    aura(&mut state, "Flood", covered);
    aura(&mut state, "Abundance", covered);
    let mana = state.source_mana(0);
    put(&mut state, "Bluecap Knockers", 0, 7, SURFACE);
    assert_eq!(state.terrain_masks().water & covered, covered & !(1 << 7));
    assert_eq!(mana - state.source_mana(0), 1);
}

#[test]
fn a_price_on_any_site_an_oversized_minion_will_occupy_applies() {
    for (name, at) in [("Major City", 8), ("Major City", 13)] {
        let mut state = realm();
        site(&mut state, at, name);
        let mana = state.available_mana(0);
        summon(&mut state, "Mountain Giant", 7, SURFACE);
        assert_eq!(mana - state.available_mana(0), 7, "{name} at {at}");
    }
}

#[test]
fn an_oversized_minion_backstabs_with_any_of_its_squares() {
    // The giant covers 7, 8, 12 and 13. Moving west it reaches 6, moving east 9.
    for victim_at in [6, 11, 9, 14] {
        let mut state = realm();
        let caster = avatar(&state, 0);
        unit_mut(&mut state, caster).sq = 7;
        let giant = giant(&mut state, 0);
        let victim = put(&mut state, "Cave Trolls", 1, victim_at, SURFACE);
        unit_mut(&mut state, victim).tapped = true;
        assert!(targets(&mut state, "Backstab").contains(&(None, Some(giant))), "{victim_at}");
    }
}

#[test]
fn gloam_toads_can_stretch_the_avatar_they_drag_in() {
    let mut state = realm();
    let toads = put(&mut state, "Gloam Toads", 0, 7, SURFACE);
    artifact(&mut state, "The Rack", 7, SURFACE, Some(toads));
    let victim = avatar(&state, 1);
    unit_mut(&mut state, victim).sq = 8;
    // The last form of the ability strikes.
    let ability = *abilities(&state, toads).last().unwrap();
    act(&mut state, Action::ActivateAbility { source_id: toads, ability });
    while state.has_pending_response() { choose(&mut state, |_| true); }
    assert_eq!(occupied_squares(&unit(&state, victim)).count_ones(), 2);
}

#[test]
fn a_giant_submerges_only_when_all_its_sites_are_water() {
    for all_water in [false, true] {
        let mut state = realm();
        let squares = [2, 3, 7, 8];
        for sq in squares { site(&mut state, sq, if all_water || sq == 2 { "Stream" } else { "Arid Desert" }); }
        let giant = put(&mut state, "Mountain Giant", 1, 2, SURFACE);
        state.players[0].hand = vec![card("Into the Abyss")];
        let offered = actions(&state).into_iter().any(|a| matches!(a,
            Action::CastMagic { target_unit: Some(id), .. } if id == giant));
        assert_eq!(offered, all_water);
    }
}

#[test]
fn a_giant_beside_the_caster_steps_closer_or_away_as_a_whole() {
    for (name, near) in [("Mesmer Demon", true), ("Screamer", false)] {
        // The giant's anchor is on the far side, then on the near side.
        for (at, anchor) in [(6, 7), (9, 7)] {
            let mut state = realm();
            let giant = put(&mut state, "Mountain Giant", 1, anchor, SURFACE);
            state.players[0].hand = vec![card(name)];
            let region = SURFACE;
            choose(&mut state, |a| matches!(a, Action::CastMinion { sq, region: r, .. } if *sq == at && *r == region));
            while state.has_pending_response() {
                choose(&mut state, |a| !matches!(a, Action::ChooseEntity { entity_id: None }));
            }
            let squares = occupied_squares(&unit(&state, giant));
            assert!(unit(&state, giant).tapped, "{name} at {at}");
            assert_eq!(squares & (1 << at) != 0, near, "{name} at {at}: {squares:b}");
            if !near { assert_ne!(unit(&state, giant).sq, anchor, "{name} at {at}"); }
        }
    }
}

#[test]
fn an_animated_ice_age_disables_itself_and_stays_in_effect() {
    let mut state = realm();
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).card = card("Enchantress");
    let troll = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
    state.players[0].hand = vec![card("Man-made Ice Age")];
    choose(&mut state, |a| matches!(a, Action::CastAura { .. }));
    state.players[0].hand = vec![card("Bosk Troll")];
    choose(&mut state, |a| matches!(a, Action::CastMinion { sq: 18, .. }));
    while state.has_pending_response() {
        choose(&mut state, |a| !matches!(a, Action::AnimateAura { aura_id: None }));
    }
    let form = state.auras[0].id;
    for _ in 0..3 {
        assert!(unit(&state, form).is_disabled());
        let covered = occupied_squares(&unit(&state, form)) & (1 << 7) != 0;
        assert_eq!(unit(&state, troll).is_disabled(), covered);
        sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &sorcery_engine::StaticScriptRegistry::build(), &mut vec![]);
    }
}

/// Player 1 bears Kythera Mechanism, so player 1 determines each random outcome.
fn fated_realm() -> GameState {
    let mut state = realm();
    let rival = avatar(&state, 1);
    artifact(&mut state, "Kythera Mechanism", 19, SURFACE, Some(rival));
    state
}

fn fate(state: &mut GameState, outcome: u16) -> usize {
    assert_eq!(state.action_player(), 1);
    let offered = actions(state);
    assert!(offered.iter().all(|a| matches!(a, Action::ChooseRandomOutcome { .. })), "{offered:?}");
    act(state, Action::ChooseRandomOutcome { outcome });
    offered.len()
}

#[test]
fn kythera_mechanism_lands_the_treasures() {
    let mut state = fated_realm();
    let own = avatar(&state, 0);
    let treasures = artifact(&mut state, "13 Treasures of Britain", 0, SURFACE, None);
    act(&mut state, Action::PickUp { unit_id: own, artifact_id: treasures });
    while state.action_player() == 0 && state.has_pending_response() { choose(&mut state, |_| true); }
    assert_eq!(fate(&mut state, 13), 20);
    let at = state.artifacts.iter().find(|a| a.id == treasures).unwrap();
    assert_eq!((at.sq, at.carried_by), (13, None));
    assert!(!state.has_pending_response());
}

#[test]
fn kythera_mechanism_lands_the_minion_from_a_chaos_twister() {
    let mut state = fated_realm();
    let troll = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
    let bystander = put(&mut state, "Mountain Giant", 1, 12, SURFACE);
    let power = state.unit_power(&unit(&state, troll));
    cast(&mut state, "Chaos Twister", None, Some(troll));
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(fate(&mut state, 13), 20);
    assert_eq!(unit(&state, bystander).damage, power);
    assert!(state.players[0].cemetery.contains(&card("Chaos Twister")));
    assert!(!state.has_pending_response());
}

#[test]
fn kythera_mechanism_picks_the_unit_a_nimbus_jinn_damages() {
    let mut state = fated_realm();
    let jinn = put(&mut state, "Nimbus Jinn", 0, 7, SURFACE);
    let [first, second] = [(); 2].map(|()| put(&mut state, "Mountain Giant", 1, 7, SURFACE));
    state.players[0].hand = vec![card("Bone Spear")];
    let ability = abilities(&state, jinn)[0];
    act(&mut state, Action::ActivateAbility { source_id: jinn, ability });
    assert_eq!(fate(&mut state, second), 2);
    assert_eq!([first, second].map(|id| unit(&state, id).damage), [0, 3]);
    assert!(!state.has_pending_response());
}

#[test]
fn kythera_mechanism_picks_the_minion_a_crave_golem_attacks() {
    let mut state = fated_realm();
    let golem = put(&mut state, "Crave Golem", 0, 7, SURFACE);
    let [near, far] = [7, 8].map(|sq| put(&mut state, "Mountain Giant", 0, sq, SURFACE));
    act(&mut state, Action::EndTurn);
    assert_eq!(fate(&mut state, far), 2);
    while state.has_pending_response() { choose(&mut state, |_| true); }
    assert_eq!(unit(&state, near).damage, 0);
    assert!(unit(&state, far).damage > 0, "{golem}");
    assert_eq!(state.active_player, 1);
}

// --- Larger units count with every square ---

#[test]
fn an_omphalos_summons_a_giant_over_it() {
    let mut state = realm();
    artifact(&mut state, "Algor Omphalos", 7, SURFACE, None);
    let omphalos = state.artifacts[0].id;
    state.players[0].hand = vec![card("Mountain Giant")];
    let mut anchors: Vec<_> = actions(&state).into_iter().filter_map(|a| match a {
        Action::CastMinionWithCaster { caster_id, sq, .. } if caster_id == omphalos => Some(sq),
        _ => None,
    }).collect();
    anchors.sort_unstable();
    assert_eq!(anchors, [1, 2, 6, 7]);
}

#[test]
fn a_willing_tribute_untaps_jormungand_beside_it() {
    let mut state = realm();
    let tribute = put(&mut state, "Willing Tribute", 0, 11, SURFACE);
    let ally = put(&mut state, "Jormungand", 0, 0, SURFACE);
    unit_mut(&mut state, ally).tapped = true;
    let ability = abilities(&state, tribute)[0];
    act(&mut state, Action::ActivateAbility { source_id: tribute, ability });
    assert!(!unit(&state, ally).tapped && !alive(&state, tribute));
}

#[test]
fn riptide_pulls_in_a_giant() {
    let mut state = realm();
    site(&mut state, 9, "Stream");
    let giant = put(&mut state, "Mountain Giant", 1, 7, SURFACE);
    state.players[0].spellbook = [card("Foot Soldier")].into_iter().collect();
    cast(&mut state, "Riptide", Some(9), None);
    while state.has_pending_response() {
        choose(&mut state, |a| *a == Action::ChooseGenesisTarget { id: Some(giant), at: None }
            || matches!(a, Action::DrawChoice { .. } | Action::DeclareDrawSplit { .. }));
    }
    assert_eq!(unit(&state, giant).sq, 8);
}

#[test]
fn a_wave_carries_a_giant_away() {
    use sorcery_engine::engine::{CardinalDirection, CastSource, CastTarget, MovementTarget};
    let mut state = realm();
    site(&mut state, 6, "Stream");
    // Its anchor is on square 5, beside the wave.
    let giant = put(&mut state, "Mountain Giant", 1, 5, SURFACE);
    state.players[0].hand = vec![card("Wave of Eviction")];
    let caster_id = avatar(&state, 0);
    let target = CastTarget::Movement(MovementTarget::Line { origin: 6, direction: CardinalDirection::East });
    act(&mut state, Action::CastSpell { source: CastSource::Hand(0), caster_id, target });
    assert_eq!(unit(&state, giant).sq, 8);
}

#[test]
fn a_dark_alley_hides_the_first_of_two_minions_that_arrive_together() {
    for reversed in [false, true] {
        let mut state = realm();
        site(&mut state, 7, "Dark Alley");
        artifact(&mut state, "Red Rock of Ravannis", 7, SURFACE, None);
        let bearers = [(); 2].map(|()| {
            let bearer = put(&mut state, "Cave Trolls", 0, 8, SURFACE);
            artifact(&mut state, "Lucky Charm", 8, SURFACE, Some(bearer));
            bearer
        });
        if reversed {
            let slots = bearers.map(|id| state.unit_index(id).unwrap());
            state.units.as_mut_slice().swap(slots[0], slots[1]);
        }
        act(&mut state, Action::EndTurn);
        // Neither the order they were stored in nor their age decides. The Alley's controller does.
        for pick in [0, 1] {
            let mut state = state.clone();
            choose(&mut state, |a| matches!(a, Action::OrderSummonSite { unit_id, sq: 7, .. } if *unit_id == bearers[pick]));
            assert_eq!(bearers.map(|id| (unit(&state, id).sq, unit(&state, id).stealth)), [(7, pick == 0), (7, pick == 1)]);
        }
    }
}

#[test]
fn a_vesper_swarm_over_a_giant_has_nowhere_to_fly() {
    for (at, routes) in [(12, 0), (14, 1)] {
        let mut state = realm();
        let swarm = put(&mut state, "Vesper Swarm", 0, at, SURFACE);
        let giant = put(&mut state, "Mountain Giant", 1, 7, SURFACE);
        unit_mut(&mut state, giant).damage = 1;
        assert_eq!(abilities(&state, swarm).len(), routes);
    }
}

fn check_barricade_choices(state: &GameState, target: u16, ids: &[u16]) {
    use sorcery_engine::engine::DamagePrevention;
    assert_eq!(state.action_player(), 1);
    assert_eq!(state.artifacts.len(), ids.len());
    let offered = actions(state);
    assert_eq!(offered.len(), ids.len(), "{offered:?}");
    for &artifact_id in ids {
        let action = Action::ChooseDamagePrevention {
            unit_id: target,
            effect: DamagePrevention::BreakBarrier { artifact_id },
        };
        assert!(offered.contains(&action));
        let mut branch = state.clone();
        act(&mut branch, action);
        assert_eq!(unit(&branch, target).damage, 0);
        assert_eq!(branch.artifacts.len(), ids.len() - 1);
        assert!(branch.artifacts.iter().all(|a| a.id != artifact_id));
        assert_eq!(branch.players[0].cemetery.iter().filter(|&&c| c == card("Makeshift Barricade")).count(), 1);
        assert!(actions(&branch).contains(&Action::EndTurn));
    }
}

#[test]
fn the_controller_chooses_the_barricade_whatever_the_storage_order() {
    for reversed in [false, true] {
        let mut state = realm();
        let troll = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
        let barricades = [(); 2].map(|()| artifact(&mut state, "Makeshift Barricade", 7, SURFACE, None));
        for a in &mut state.artifacts { a.controller = 1; }
        if reversed { state.artifacts.as_mut_slice().swap(0, 1); }
        sorcery_engine::effects::deal_damage_to_unit_id(&mut state, troll, 2);
        assert_eq!(state.action_player(), 0);
        assert_eq!(unit(&state, troll).damage, 0);
        let mut simultaneous = state.clone();
        sorcery_engine::effects::deal_damage_simultaneously(&mut simultaneous, &[troll; 3], 1);
        assert_eq!(simultaneous.pending_spell_damage_source(), None);
        check_barricade_choices(&simultaneous, troll, &barricades);
        sorcery_engine::effects::deal_damage_to_unit_id(&mut state, troll, 3);
        check_barricade_choices(&state, troll, &barricades);
    }
}

#[test]
fn a_giant_can_use_any_barricade_it_covers_when_damage_resolves() {
    let mut state = realm();
    let target = giant(&mut state, 1);
    let ids = [7, 8, 12].map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None));
    for a in &mut state.artifacts { a.controller = 1; }
    let mut nearby = state.clone();
    let caster = avatar(&nearby, 0);
    unit_mut(&mut nearby, caster).sq = 6;
    cast(&mut nearby, "Arc Lightning", None, Some(target));
    check_barricade_choices(&nearby, target, &ids);

    cast(&mut state, "Lightning Bolt", Some(13), None);
    check_barricade_choices(&state, target, &ids);
}

#[test]
fn a_giant_chooses_a_barricade_after_defense() {
    let mut state = realm();
    let target_id = giant(&mut state, 1);
    let attacker_id = put(&mut state, "Cave Trolls", 0, 7, SURFACE);
    put(&mut state, "Foot Soldier", 1, 7, SURFACE);
    let ids = [7, 8].map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None));
    for a in &mut state.artifacts { a.controller = 1; }
    choose(&mut state, |a| *a == Action::AttackUnit { attacker_id, target_id });
    choose(&mut state, |a| *a == Action::Defend { units: Picks::NONE });
    check_barricade_choices(&state, target_id, &ids);
}

#[test]
fn a_barricade_choice_waits_for_projectile_impact() {
    let mut state = realm();
    let target = put(&mut state, "Cave Trolls", 1, 2, SURFACE);
    let ids = [(); 2].map(|()| artifact(&mut state, "Makeshift Barricade", 2, SURFACE, None));
    for a in &mut state.artifacts { a.controller = 1; }
    cast(&mut state, "Frostbolt", None, None);
    choose(&mut state, |a| matches!(a, Action::ChooseDirection { direction: CardinalDirection::East }));
    if actions(&state).iter().any(|a| matches!(a, Action::ChooseProjectileHit { .. })) {
        choose(&mut state, |a| matches!(a, Action::ChooseProjectileHit { .. }));
    }
    assert!(unit(&state, target).is_disabled());
    check_barricade_choices(&state, target, &ids);
}

#[test]
fn a_barricade_must_cover_the_whole_damage_group() {
    use sorcery_engine::effects::{deal_damage_from, deal_damage_simultaneously};
    use sorcery_engine::engine::DamagePrevention;
    let mut state = realm();
    let big = giant(&mut state, 1);
    let small = put(&mut state, "Foot Soldier", 1, 7, SURFACE);
    let other = avatar(&state, 0);
    let ids = [7, 8, 7].map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None));
    for a in &mut state.artifacts { a.controller = 1; }
    for scripted in [false, true] {
        let mut pending = state.clone();
        if scripted {
            deal_damage_from(&mut pending, card("Minor Explosion"), [(big, 2), (small, 1), (other, 1)]);
        } else {
            deal_damage_simultaneously(&mut pending, &[big, small, big, other], 1);
        }
        assert_eq!(pending.action_player(), 1);
        assert_eq!(actions(&pending).len(), 2);
        assert_eq!(unit(&pending, other).life, unit(&state, other).life);
        for artifact_id in [ids[0], ids[2]] {
            let mut end = pending.clone();
            choose(&mut end, |a| *a == Action::ChooseDamagePrevention {
                unit_id: big, effect: DamagePrevention::BreakBarrier { artifact_id },
            });
            assert_eq!(unit(&end, other).life, unit(&state, other).life - 1);
            assert_eq!(unit(&end, big).damage, 0);
            assert_eq!(unit(&end, small).damage, 0);
            assert_eq!(end.artifacts.len(), 2);
            assert!(end.artifacts.iter().all(|a| a.id != artifact_id));
            assert!(actions(&end).contains(&Action::EndTurn));
        }
    }
}

#[test]
fn overlapping_barricade_groups_break_distinct_copies() {
    use sorcery_engine::engine::DamagePrevention;
    let mut state = realm();
    let big = giant(&mut state, 1);
    let small = put(&mut state, "Cave Trolls", 1, 8, SURFACE);
    let [a, b, c] = [7, 8, 8].map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None));
    for artifact in &mut state.artifacts { artifact.controller = 1; }
    sorcery_engine::effects::deal_damage_simultaneously(&mut state, &[big, small], 3);
    let prevent = |unit_id, artifact_id| Action::ChooseDamagePrevention {
        unit_id, effect: DamagePrevention::BreakBarrier { artifact_id },
    };
    // The smaller ally needs the second location. Choosing c for it
    // releases b for the giant. Choosing c for the giant leaves only b.
    let first = actions(&state);
    assert_eq!(first.len(), 4);
    for (action, remaining, next) in [
        (prevent(big, a), [b, c], small),
        (prevent(big, c), [a, b], small),
        (prevent(small, b), [a, c], big),
        (prevent(small, c), [a, b], big),
    ] {
        let mut branch = state.clone();
        assert!(first.contains(&action));
        act(&mut branch, action);
        if action == prevent(big, c) {
            assert_eq!(branch.artifacts.len(), 1);
            assert_eq!(branch.artifacts[0].id, a);
            assert!(actions(&branch).contains(&Action::EndTurn));
            continue;
        }
        assert_eq!(actions(&branch).len(), 2);
        for id in remaining {
            let mut end = branch.clone();
            choose(&mut end, |a| *a == prevent(next, id));
            assert_eq!(end.artifacts.len(), 1);
            assert_ne!(end.artifacts[0].id, id);
            assert!(actions(&end).contains(&Action::EndTurn));
        }
    }
}

#[test]
fn a_synchronous_damage_callback_breaks_the_oldest_barricade() {
    use sorcery_engine::effects::{EffectCtx, deal_damage_from_effect};
    let mut state = realm();
    let target = giant(&mut state, 1);
    let ids = [8, 7].map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None));
    for a in &mut state.artifacts { a.controller = 1; }
    state.artifacts.as_mut_slice().reverse();
    let ctx = EffectCtx {
        source_card: card("Arc Lightning"), source_unit: None, controller: 0, sq: 6, region: SURFACE,
        target_unit: Some(target), target_sq: None,
    };
    deal_damage_from_effect(&mut state, &ctx, [(target, 3)]);
    assert_eq!(unit(&state, target).damage, 0);
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].id, ids[1]);
    assert!(!state.has_pending_response());
}

#[test]
fn opposing_barricades_are_chosen_active_player_first() {
    use sorcery_engine::engine::DamagePrevention;
    for (count, defenders, combat) in [
        (2, 1, true), (1, 2, true), (2, 2, true),
        (2, 1, false), (1, 2, false), (2, 2, false),
    ] {
        let mut state = realm();
        let target_id = giant(&mut state, 1);
        let attacker_id = put(&mut state, "Cave Trolls", 0, 7, SURFACE);
        let defending: Vec<_> = [7, 8].into_iter().take(defenders)
            .map(|sq| artifact(&mut state, "Makeshift Barricade", sq, SURFACE, None))
            .collect();
        for a in &mut state.artifacts { a.controller = 1; }
        let attacking: Vec<_> = (0..count)
            .map(|_| artifact(&mut state, "Makeshift Barricade", 7, SURFACE, None))
            .collect();
        if combat {
            choose(&mut state, |a| *a == Action::AttackUnit { attacker_id, target_id });
        } else {
            sorcery_engine::effects::deal_damage_simultaneously(&mut state, &[target_id, attacker_id], 3);
        }
        let prevent = |unit_id, artifact_id| Action::ChooseDamagePrevention {
            unit_id, effect: DamagePrevention::BreakBarrier { artifact_id },
        };
        for &first in &attacking {
            let mut branch = state.clone();
            if count == 2 {
                assert_eq!(branch.action_player(), 0);
                assert_eq!(branch.artifacts.len(), count + defenders);
                assert_eq!(actions(&branch).len(), 2);
                choose(&mut branch, |a| *a == prevent(attacker_id, first));
            }
            for &second in &defending {
                let mut end = branch.clone();
                if defenders == 2 {
                    assert_eq!(end.action_player(), 1);
                    assert_eq!(actions(&end).len(), 2);
                    assert_eq!(end.artifacts.len(), count + defenders - 1);
                    choose(&mut end, |a| *a == prevent(target_id, second));
                }
                assert_eq!(unit(&end, attacker_id).damage, 0);
                assert_eq!(unit(&end, target_id).damage, 0);
                assert_eq!(end.artifacts.len(), count + defenders - 2);
                assert!(end.artifacts.iter().all(|a| a.id != first && a.id != second));
                assert!(actions(&end).contains(&Action::EndTurn));
            }
        }
    }
}

#[test]
fn a_minion_divides_its_strike_even_against_an_ally() {
    // Instigator Imp makes the Abomination and its ally fight each other.
    for giant_first in [true, false] {
        let mut state = realm();
        if giant_first { put(&mut state, "Mountain Giant", 1, 7, SURFACE); }
        state.players[0].cemetery = [card("Cave Trolls"), card("Bosk Troll")].into_iter().collect();
        let host = summon(&mut state, "Stitched Abomination", 7, SURFACE);
        while state.has_pending_response() {
            choose(&mut state, |a| matches!(a, Action::Stitch { card: Some(_), .. }));
        }
        unit_mut(&mut state, host).controller = 1;
        if !giant_first { put(&mut state, "Mountain Giant", 1, 7, SURFACE); }
        summon(&mut state, "Instigator Imp", 6, SURFACE);
        assert!(actions(&state).iter().any(|a| matches!(a, Action::DamagePart { .. })), "{:?}", actions(&state));
        assert_eq!(state.action_player(), 1);
    }
}

#[test]
fn a_crematory_treats_artifacts_destroyed_together_alike() {
    // The Shrine supplies the fourth fire. Blightstone silences the Crematory.
    for (names, fires, banished) in [
        (["Shrine of the Dragonlord", "Gilded Aegis"], 2, 2),
        (["Blightstone", "Gilded Aegis"], 3, 0),
    ] {
        for reversed in [false, true] {
            let mut state = realm();
            for sq in 0..20 { site(&mut state, sq, "Valley"); }
            for sq in 0..fires { site(&mut state, sq, "Arid Desert"); }
            site(&mut state, 7, "Kor Crematory");
            for name in names { artifact(&mut state, name, 7, SURFACE, None); }
            if reversed { state.artifacts.as_mut_slice().swap(0, 1); }
            let wraith = put(&mut state, "Aria Wraith", 0, 6, SURFACE);
            unit_mut(&mut state, wraith).stealth = true;
            choose(&mut state, |a| matches!(a, Action::ActivateAbility { source_id, .. } if *source_id == wraith));
            assert!(state.artifacts.is_empty());
            let piles = (state.players[0].banished.len(), state.players[0].cemetery.len());
            assert_eq!(piles, (banished, 2 - banished), "{names:?}");
        }
    }
}

#[test]
fn a_giant_carries_the_flame_on_any_of_its_squares() {
    for held_at in [6, 7, 11, 12] {
        let mut state = realm();
        let giant = put(&mut state, "Mountain Giant", 1, 6, SURFACE);
        artifact(&mut state, "Flame of the First Ones", held_at, SURFACE, Some(giant));
        let life = state.units.iter().find(|u| u.is_avatar && u.controller == 0).unwrap().life;
        summon(&mut state, "Mesmer Demon", 13, SURFACE);
        while state.has_pending_response() { choose(&mut state, |_| true); }
        assert_eq!(unit(&state, giant).sq, 7);
        let after = state.units.iter().find(|u| u.is_avatar && u.controller == 0).unwrap().life;
        assert_eq!(after, life - 1, "held at {held_at}");
    }
}

#[test]
fn a_unit_dies_when_its_site_dries_before_the_first_choice_of_the_turn() {
    let mut state = realm();
    for sq in [7, 11, 12, 13] { site(&mut state, sq, "Valley"); }
    site(&mut state, 8, "The Colour Out of Space");
    // Snow silences the site, so it provides water until player 0's next turn.
    summon(&mut state, "Full-tilt Goliaths", 12, SURFACE);
    let drowned = put(&mut state, "Drowned", 1, 8, Region::Underwater);
    let gargoyle = put(&mut state, "Monastery Gargoyle", 0, 11, SURFACE);
    for _ in 0..12 {
        if state.active_player == 0 && state.phase == Phase::Start { break; }
        assert!(state.unit_index(drowned).is_some());
        let offered = actions(&state);
        let action = offered.iter().find(|a| matches!(a, Action::EndTurn)).unwrap_or(&offered[0]);
        act(&mut state, *action);
    }
    assert!(state.unit_index(gargoyle).is_some() && state.has_pending_response());
    assert!(state.unit_index(drowned).is_none());
}

#[test]
fn deathrites_no_longer_see_the_disable_of_a_basilisk_that_dies_with_them() {
    let mut state = realm();
    let saint = put(&mut state, "Saint of Redemption", 0, 6, SURFACE);
    let basilisk = put(&mut state, "Hillock Basilisk", 1, 6, SURFACE);
    let army = put(&mut state, "Midland Army", 0, 12, SURFACE);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    assert!(unit(&state, saint).is_disabled());
    sorcery_engine::effects::deal_damage_simultaneously(&mut state, &[basilisk, army], 20);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &StaticScriptRegistry::build(), &mut Vec::new());
    let soldiers: Vec<_> = state.units.iter().filter(|unit| unit.card == card("Foot Soldier")).collect();
    assert_eq!(soldiers.len(), 5, "its own location is adjacent too");
    assert!(soldiers.iter().all(|soldier| soldier.tapped));
}

#[test]
fn an_angler_pulls_a_larger_minion_by_any_of_its_squares() {
    let mut state = realm();
    site(&mut state, 7, "Stream");
    put(&mut state, "Unland Angler", 0, 7, Region::Underwater);
    let giant = put(&mut state, "Mountain Giant", 1, 8, SURFACE);
    let beyond = put(&mut state, "Mountain Giant", 1, 1, SURFACE);
    act(&mut state, Action::EndTurn);
    for _ in 0..8 {
        if state.active_player == 0 { break; }
        choose(&mut state, |action| matches!(action, Action::DrawChoice { .. } | Action::EndTurn));
    }
    assert_eq!(state.active_player, 0);
    assert_eq!(unit(&state, giant).sq, 7);
    assert_eq!(unit(&state, beyond).sq, 1, "it is here already");
}

#[test]
fn flanking_maneuver_teleports_a_larger_ally() {
    let mut state = realm();
    let giant = put(&mut state, "Mountain Giant", 0, 5, SURFACE);
    let companion = put(&mut state, "Foot Soldier", 0, 6, SURFACE);
    cast(&mut state, "Flanking Maneuver", None, None);
    for sq in [6, 13] {
        act(&mut state, Action::ChooseDestination { dest: Loc { sq, region: SURFACE } });
    }
    for unit_id in [giant, companion] {
        act(&mut state, Action::ChooseUnit { unit_id });
    }
    assert_eq!(occupied_squares(&unit(&state, giant)), [12, 13, 17, 18].iter().fold(0, |mask, sq| mask | 1 << sq));
    assert_eq!(unit(&state, companion).sq, 13);
}

#[test]
fn just_a_rock_banishes_the_one_artifact_its_caster_picks() {
    let mut state = realm();
    let bearer = put(&mut state, "Foot Soldier", 1, 6, SURFACE);
    let sword = artifact(&mut state, "Flaming Sword", 6, SURFACE, Some(bearer));
    let shield = artifact(&mut state, "Sword and Shield", 6, SURFACE, Some(bearer));
    state.players[0].hand = vec![card("Just a Rock")];
    act(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: bearer });
    let entity = |id| Action::ChooseEntity { entity_id: Some(id) };
    let offered = actions(&state);
    assert_eq!(offered.len(), 2, "{offered:?}");
    assert!(offered.contains(&entity(sword)) && offered.contains(&entity(shield)));
    act(&mut state, entity(sword));
    assert!(state.players[1].banished.contains(&card("Flaming Sword")));
    assert_eq!(state.artifacts.iter().filter(|artifact| artifact.carried_by == Some(bearer)).count(), 2);
    assert!(!state.has_pending_response());
}

#[test]
fn a_first_site_goes_under_its_avatar_whatever_its_own_text() {
    for (name, below) in [("Heirloom Lost", "The Empyrean"), ("The Apex of Babel", "The Base of Babel")] {
        let mut state = realm();
        for site in state.sites.iter_mut().flatten() { site.controller = 1; }
        site(&mut state, 6, below);
        state.sites[6].as_mut().unwrap().controller = 1;
        state.sites[0] = None;
        state.turn = 2;
        state.players[0].hand = vec![card(name)];
        let squares = |state: &GameState| -> Vec<u8> {
            actions(state).into_iter().filter_map(|action| match action {
                Action::AvatarPlaySite { sq, .. } => Some(sq),
                _ => None,
            }).collect()
        };
        assert_eq!(squares(&state), [0], "{name}");
        state.sites[0] = Some(Site::played(card("Valley"), 0, 0));
        assert!(squares(&state).contains(&6), "{name}");
    }
}

/// The minions that a player must put in order, now.
fn ordering(state: &GameState, sq: u8) -> Vec<u16> {
    actions(state).into_iter().filter_map(|action| match action {
        Action::OrderSummonSite { unit_id, sq: at, .. } if at == sq => Some(unit_id),
        _ => None,
    }).collect()
}

/// Two Foot Soldiers teleport together from square 6 to square 13. The spell's draw is still to come.
fn flank_together(from: &str, to: &str) -> (GameState, [u16; 2]) {
    let mut state = realm();
    site(&mut state, 6, from);
    site(&mut state, 13, to);
    state.sites[6].as_mut().unwrap().ward = from == "Pilgrim's Shrine";
    let pair = [(); 2].map(|()| put(&mut state, "Foot Soldier", 0, 6, SURFACE));
    cast(&mut state, "Flanking Maneuver", None, None);
    for sq in [6, 13] {
        act(&mut state, Action::ChooseDestination { dest: Loc { sq, region: SURFACE } });
    }
    for unit_id in pair {
        act(&mut state, Action::ChooseUnit { unit_id });
    }
    (state, pair)
}

#[test]
fn a_player_orders_minions_that_arrive_together() {
    for pick in [0, 1] {
        let (mut state, pair) = flank_together("Valley", "Old Mortimer's Den");
        assert_eq!(ordering(&state, 13), pair);
        choose(&mut state, |a| matches!(a, Action::OrderSummonSite { unit_id, .. } if *unit_id == pair[pick]));
        assert_eq!(pair.map(|id| alive(&state, id)), [pick != 0, pick != 1], "the Den kills one and leaves");
        assert!(state.sites[13].unwrap().is_rubble && state.players[0].hand.contains(&card("Old Mortimer's Den")));
        assert!(ordering(&state, 13).is_empty());

        let (mut state, pair) = flank_together("Valley", "Dark Alley");
        assert_eq!(ordering(&state, 13), pair);
        choose(&mut state, |a| matches!(a, Action::OrderSummonSite { unit_id, .. } if *unit_id == pair[pick]));
        assert_eq!(pair.map(|id| unit(&state, id).stealth), [pick == 0, pick == 1], "only one is first");
        assert!(ordering(&state, 13).is_empty());
    }
}

#[test]
fn a_rider_and_its_carrier_enter_a_dark_alley_together() {
    for pick in [0, 1] {
        let mut state = realm();
        site(&mut state, 7, "Dark Alley");
        let horse = put(&mut state, "War Horse", 0, 6, SURFACE);
        let rider = put(&mut state, "Foot Soldier", 0, 6, SURFACE);
        unit_mut(&mut state, rider).carried_by = Some(horse);
        act(&mut state, Action::MoveUnit { unit_id: horse, dest: Loc { sq: 7, region: SURFACE } });
        let pair = [horse, rider];
        assert_eq!(ordering(&state, 7), pair);
        choose(&mut state, |a| matches!(a, Action::OrderSummonSite { unit_id, .. } if *unit_id == pair[pick]));
        assert_eq!(pair.map(|id| unit(&state, id).stealth), [pick == 0, pick == 1]);
    }
}

#[test]
fn a_player_orders_minions_that_leave_together() {
    for pick in [0, 1] {
        let (mut state, pair) = flank_together("Pilgrim's Shrine", "Valley");
        assert_eq!(ordering(&state, 6), pair);
        choose(&mut state, |a| matches!(a, Action::OrderSummonSite { unit_id, .. } if *unit_id == pair[pick]));
        assert_eq!(pair.map(|id| unit(&state, id).ward), [pick == 0, pick == 1]);
        assert!(!state.sites[6].unwrap().ward && ordering(&state, 6).is_empty());
    }
    // The Shrine has nothing to give without its Ward.
    let mut state = realm();
    site(&mut state, 6, "Pilgrim's Shrine");
    state.sites[6].as_mut().unwrap().ward = false;
    let pair = [(); 2].map(|()| put(&mut state, "Foot Soldier", 0, 6, SURFACE));
    cast(&mut state, "Flanking Maneuver", None, None);
    for sq in [6, 13] {
        act(&mut state, Action::ChooseDestination { dest: Loc { sq, region: SURFACE } });
    }
    for unit_id in pair {
        act(&mut state, Action::ChooseUnit { unit_id });
    }
    assert!(ordering(&state, 6).is_empty() && pair.iter().all(|&id| !unit(&state, id).ward));
}

#[test]
fn infusion_factory_animates_artifacts_beside_it_below_the_surface() {
    for (factory, buried) in [("Valley", Region::Underground), ("Stream", Region::Underwater)] {
        let mut state = realm();
        site(&mut state, 7, "Infusion Factory");
        site(&mut state, 6, factory);
        let below = artifact(&mut state, "Gilded Aegis", 6, buried, None);
        let far = artifact(&mut state, "Gilded Aegis", 9, SURFACE, None);
        let factory_region = if state.terrain_masks().water & 1 << 7 != 0 { Region::Underwater } else { Region::Underground };
        // Any action lets the board settle. An Automaton that can't live there dies.
        act(&mut state, Action::EndTurn);
        assert_eq!(state.artifacts.iter().any(|a| a.id == below), buried != factory_region, "{factory}");
        assert!(state.artifacts.iter().any(|a| a.id == far));
    }
}

#[test]
fn the_empyrean_sees_a_ward_only_in_its_own_regions() {
    let air = |region, below: &str, flooded: bool| {
        let mut state = realm();
        for sq in 0..20 { site(&mut state, sq, "Valley"); }
        site(&mut state, 7, "The Empyrean");
        site(&mut state, 6, below);
        if flooded { aura(&mut state, "Flood", 1 << 7); }
        let id = put(&mut state, "Foot Soldier", 0, 6, SURFACE);
        let unit = unit_mut(&mut state, id);
        unit.ward = true;
        unit.region = region;
        state.thresholds_of(0).air
    };
    assert_eq!(air(SURFACE, "Valley", false), 1);
    assert_eq!(air(Region::Underground, "Valley", false), 1);
    assert_eq!(air(Region::Underwater, "Stream", false), 0, "The Empyrean is land without its own ability");
    assert_eq!(air(Region::Underwater, "Stream", true), 1);
    assert_eq!(air(Region::Underground, "Valley", true), 0);
}

#[test]
fn stitched_abomination_pays_once_to_use_a_cemetery_under_the_bureau() {
    let abomination = |bureaus: &[u8]| {
        let mut state = realm();
        for &sq in bureaus {
            state.sites[usize::from(sq)] = Some(Site::played(card("Bureau of Occult Control"), 1, sq));
        }
        state.players[1].cemetery.extend([card("Foot Soldier"); 3]);
        for sq in [0, 1] { site(&mut state, sq, "Spire"); }
        summon(&mut state, "Stitched Abomination", 7, SURFACE);
        state
    };
    let stitch = |state: &mut GameState| choose(state, |a| matches!(a, Action::Stitch { card: Some(_), .. }));
    let mut state = abomination(&[8]);
    let mana = state.available_mana(0);
    let mut declined = state.clone();
    act(&mut state, PAY);
    for _ in 0..3 { stitch(&mut state); }
    assert_eq!(state.available_mana(0), mana - 2, "one payment covers all three");
    act(&mut declined, Action::ChoosePayment { pay: false });
    assert!(!declined.has_pending_response());
    assert_eq!(declined.available_mana(0), mana);
    // 16 Bureaus ask for 32.
    let poor = abomination(&[2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]);
    assert!((1..32).contains(&poor.available_mana(0)));
    assert!(!poor.has_pending_response());
}

#[test]
fn dozmary_pool_submerges_a_sentinel_trap_facing_any_way() {
    use sorcery_engine::grid::CardinalDirection;
    use CardinalDirection::{East, North, South, West};
    for (index, direction) in [North, East, South, West].into_iter().enumerate() {
        let mut state = realm();
        for sq in [1, 2, 3] { site(&mut state, sq, "Stream"); }
        state.sites[6] = None;
        state.players[0].hand = vec![card("Dozmary Pool"), card("Sentinel Trap")];
        choose(&mut state, |a| matches!(a, Action::AvatarPlaySite { sq: 6, .. }));
        act(&mut state, Action::ChooseCard { card: Some(card("Sentinel Trap")) });
        assert_eq!(actions(&state).len(), 4);
        assert!(state.players[0].hand.contains(&card("Sentinel Trap")));
        act(&mut state, Action::ChooseDirection { direction });
        let trap = state.artifacts.iter().find(|a| a.card == card("Sentinel Trap")).unwrap();
        assert_eq!((trap.sq, trap.region, usize::from(trap.facing)), (6, Region::Underwater, index));
        assert!(state.players[0].hand.is_empty() && !state.has_pending_response());
    }
}

/// Player 0's Men of Leng are beside the rival Avatar, whose player holds a site and 2 spells.
fn leng_beside_the_rival(state: &mut GameState) -> u16 {
    state.players[1].hand = vec![card("Valley"), card("Foot Soldier"), card("Blink")];
    put(state, "Men of Leng", 0, 19, SURFACE)
}

#[test]
fn men_of_leng_discard_what_the_player_in_control_of_fate_decides() {
    // The victim controls fate, and picks the card.
    let mut state = fated_realm();
    let rival = avatar(&state, 1);
    let leng = leng_beside_the_rival(&mut state);
    let life = unit(&state, rival).life;
    act(&mut state, Action::AttackUnit { attacker_id: leng, target_id: rival });
    while state.action_player() == 1 && !matches!(actions(&state)[0], Action::ChooseRandomOutcome { .. }) {
        choose(&mut state, |a| matches!(a, Action::PassAttackResponses | Action::PassDefenseResponses));
    }
    assert_eq!(fate(&mut state, 1), 3);
    assert_eq!(state.players[1].cemetery[..], [card("Foot Soldier")]);
    assert_eq!(state.players[1].hand.len(), 2);
    assert!(unit(&state, rival).life < life && !state.has_pending_response());
    assert!(unit(&state, leng).tapped);

    // The striker controls fate, and only picks between the kinds of card.
    let mut state = realm();
    let rival = avatar(&state, 1);
    let own = avatar(&state, 0);
    artifact(&mut state, "Kythera Mechanism", 0, SURFACE, Some(own));
    let leng = leng_beside_the_rival(&mut state);
    act(&mut state, Action::AttackUnit { attacker_id: leng, target_id: rival });
    while state.action_player() == 1 { choose(&mut state, |_| true); }
    act(&mut state, Action::ChooseRandomDiscardKind { site: true });
    assert_eq!(state.players[1].cemetery[..], [card("Valley")]);
    assert!(!state.has_pending_response());
}

#[test]
fn men_of_leng_discard_waits_outside_a_fight_too() {
    let mut state = fated_realm();
    let rival = avatar(&state, 1);
    let leng = leng_beside_the_rival(&mut state);
    sorcery_engine::engine::strike_unit(&mut state, leng, rival);
    // The strike has no action of its own here, so the next one finds the discard.
    if !state.has_pending_response() { act(&mut state, Action::EndTurn); }
    assert_eq!(fate(&mut state, 2), 3);
    assert_eq!(state.players[1].cemetery[..], [card("Blink")]);
}

#[test]
fn aramos_mercenaries_discard_what_the_player_in_control_of_fate_decides() {
    let declare = |state: &mut GameState| {
        state.players[0].hand = vec![card("Valley"), card("Aramos Mercenaries"), card("Blink"), card("Foot Soldier")];
        choose(state, |a| matches!(a, Action::CastMinion { hand_idx: 1, sq: 7, .. }));
        choose(state, |a| matches!(a, Action::ChooseCost { choice: sorcery_engine::engine::CostChoice::DiscardRandom }));
    };
    let entered = |state: &GameState| state.units.iter().any(|unit| unit.card == card("Aramos Mercenaries"));
    // The caster controls fate. The card being cast is not a candidate.
    let mut state = realm();
    let own = avatar(&state, 0);
    artifact(&mut state, "Kythera Mechanism", 0, SURFACE, Some(own));
    let mana = state.available_mana(0);
    declare(&mut state);
    let outcomes: Vec<_> = [0, 2, 3].map(|outcome| Action::ChooseRandomOutcome { outcome }).into();
    assert_eq!(actions(&state), outcomes);
    assert!(!entered(&state), "nothing is paid yet");
    act(&mut state, outcomes[1]);
    assert_eq!(state.players[0].cemetery[..], [card("Blink")]);
    assert_eq!(state.players[0].hand[..], [card("Valley"), card("Foot Soldier")]);
    assert!(entered(&state) && state.available_mana(0) == mana && !state.has_pending_response());

    // The opponent controls fate and sees only the kinds.
    for site in [true, false] {
        let mut state = fated_realm();
        declare(&mut state);
        assert_eq!(state.action_player(), 1);
        assert_eq!(actions(&state).len(), 2);
        act(&mut state, Action::ChooseRandomDiscardKind { site });
        assert_eq!(state.players[0].cemetery.len(), 1);
        assert_eq!(state.players[0].cemetery[0] == card("Valley"), site);
        assert!(entered(&state) && !state.has_pending_response());
    }
}

#[test]
fn lucky_charm_chooses_between_two_random_discards() {
    let mut asked = 0;
    for seed in 0..8 {
        let mut state = realm();
        for _ in 0..seed { state.next_rand(); }
        let rival = avatar(&state, 1);
        artifact(&mut state, "Lucky Charm", 19, SURFACE, Some(rival));
        let leng = leng_beside_the_rival(&mut state);
        act(&mut state, Action::AttackUnit { attacker_id: leng, target_id: rival });
        while state.action_player() == 1 && !matches!(actions(&state)[0], Action::ChooseRandomOutcome { .. }) {
            choose(&mut state, |a| matches!(a, Action::PassAttackResponses | Action::PassDefenseResponses));
        }
        if state.action_player() == 1 {
            assert_eq!(actions(&state).len(), 2);
            choose(&mut state, |_| true);
            asked += 1;
        }
        assert_eq!(state.players[1].cemetery.len(), 1);
        assert!(!state.has_pending_response());
    }
    assert!(asked > 0, "two rolls of three cards usually differ");
}

#[test]
fn a_golem_that_steps_into_a_sharks_water_at_the_start_of_a_turn_is_hunted() {
    let mut state = realm();
    for sq in [12, 13] { site(&mut state, sq, "Stream"); }
    let shark = put(&mut state, "Giant Shark", 0, 12, SURFACE);
    let golem = put(&mut state, "Crave Golem", 1, 14, SURFACE);
    act(&mut state, Action::EndTurn);
    // They fight as soon as the step ends, and the turn goes on.
    let find = |id| state.units.iter().find(|unit| unit.id == id);
    assert!(find(shark).is_none_or(|unit| unit.sq == 13));
    assert!([shark, golem].iter().any(|&id| find(id).is_none_or(|unit| unit.damage > 0)));
    assert!(!actions(&state).is_empty());
}

#[test]
fn a_megamoeba_keeps_a_planar_gates_voidwalk_while_part_of_it_is_in_the_void() {
    const VOID: Region = Region::Void;
    for (name, steps) in [("Megamoeba", 1), ("Megamoeba", 2), ("Megamoeba", 3), ("Foot Soldier", 1), ("Foot Soldier", 2), ("Foot Soldier", 3)] {
        let mut state = realm();
        site(&mut state, 7, "Planar Gate");
        for sq in [8, 13] { state.sites[sq] = None; }
        let id = put(&mut state, name, 0, 7, SURFACE);
        for (sq, region) in [(8, VOID), (13, VOID), (14, SURFACE)].into_iter().take(steps) {
            act(&mut state, Action::MoveUnit { unit_id: id, dest: Loc { sq, region } });
            unit_mut(&mut state, id).tapped = false;
        }
        // The Gate is gone, but the minion keeps the Voidwalk until it leaves the void.
        site(&mut state, 7, "Spire");
        sorcery_engine::engine::check_state_based(&mut state);
        assert!(state.units.iter().any(|unit| unit.id == id), "{name} after {steps} steps");
    }
    // Once a normal minion is out, it can't go back.
    let mut state = realm();
    site(&mut state, 7, "Planar Gate");
    state.sites[8] = None;
    let soldier = put(&mut state, "Foot Soldier", 0, 7, SURFACE);
    for (sq, region) in [(8, VOID), (9, SURFACE)] {
        act(&mut state, Action::MoveUnit { unit_id: soldier, dest: Loc { sq, region } });
        unit_mut(&mut state, soldier).tapped = false;
    }
    assert!(!actions(&state).iter().any(|action| matches!(action, Action::MoveUnit { unit_id, dest } if *unit_id == soldier && dest.sq == 8)));
}

/// Bottomless Pit kills each minion without Airborne that enters it.
#[test]
fn minions_summoned_for_a_skeleton_enter_its_site() {
    for (name, sq, survives) in [
        ("Barrow Wight", 6, false), ("Bone Jumble", 6, false), ("Zombie Bruiser", 6, false),
        ("Fowl Bones", 6, true), ("Bone Jumble", 7, true),
    ] {
        let mut state = realm();
        site(&mut state, 6, "Bottomless Pit");
        state.players[0].cemetery.push(card(name));
        let skeleton = put(&mut state, "Skeleton", 0, sq, SURFACE);
        let ability = abilities(&state, skeleton)[0];
        act(&mut state, Action::ActivateAbility { source_id: skeleton, ability });
        assert_eq!(state.units.iter().any(|u| u.card == card(name)), survives, "{name} on {sq}");
        assert_eq!(state.players[0].cemetery.contains(&card(name)), !survives, "{name} on {sq}");
        assert!(actions(&state).contains(&Action::EndTurn), "nothing is left to choose");
    }
}

#[test]
fn ghouls_young_master_damion_summons_enter_their_site() {
    let mut state = realm();
    // An Undead that enters it pushes another away. Damion entered alone.
    site(&mut state, 6, "Sold-out Cemetery");
    state.players[0].collection = vec![card("Ghoul"); 2];
    summon(&mut state, "Young Master Damion", 6, SURFACE);
    assert!(state.has_pending_response());
}

#[test]
fn harvest_festival_townsfolk_enter_their_site() {
    let mut state = realm();
    site(&mut state, 6, "Bottomless Pit");
    let pair = [card("Eltham Townsfolk"), card("Serava Townsfolk")];
    state.players[0].collection.extend(pair);
    cast(&mut state, "Harvest Festival", Some(6), None);
    while let Some(order) = actions(&state).into_iter().find(|a| matches!(a, Action::OrderSummonSite { .. })) {
        act(&mut state, order);
    }
    assert!(!state.units.iter().any(|u| pair.contains(&u.card)));
    assert!(pair.iter().all(|c| state.players[0].cemetery.contains(c)));
    assert!(actions(&state).contains(&Action::EndTurn), "nothing is left to choose");
}

fn count(state: &GameState, name: &str, sq: u8) -> usize {
    state.units.iter().filter(|u| u.card == card(name) && u.sq == sq).count()
}

#[test]
fn a_minion_a_chaos_twister_lands_enters_the_site() {
    let mut state = fated_realm();
    let beneath = put(&mut state, "The Green Knight", 1, 13, SURFACE);
    site(&mut state, 13, "Bottomless Pit");
    // Its power of 5 doesn't kill a unit with 7 defence, itself included.
    let knight = put(&mut state, "The Green Knight", 1, 7, SURFACE);
    cast(&mut state, "Chaos Twister", None, Some(knight));
    assert_eq!(fate(&mut state, 13), 20);
    assert!(!alive(&state, knight));
    assert_eq!(unit(&state, beneath).damage, 5);
}

#[test]
fn dragons_a_shrine_teleports_enter_its_site() {
    let mut state = realm();
    site(&mut state, 1, "Bottomless Pit");
    let grounded = put(&mut state, "Colicky Dragonettes", 0, 8, SURFACE);
    let flying = put(&mut state, "Ancient Dragon", 0, 8, SURFACE);
    state.players[0].hand = vec![card("Shrine of the Dragonlord")];
    act(&mut state, Action::CastArtifact { hand_idx: 0, sq: 1, region: SURFACE });
    assert_eq!(unit(&state, flying).sq, 1);
    assert!(!alive(&state, grounded));
}

#[test]
fn a_minion_that_follows_its_avatar_enters_the_site() {
    let mut state = realm();
    site(&mut state, 1, "Bottomless Pit");
    let dog = put(&mut state, "Cerberus in Chains", 0, 0, SURFACE);
    let master = avatar(&state, 0);
    act(&mut state, Action::MoveUnit { unit_id: master, dest: Loc { sq: 1, region: SURFACE } });
    assert_eq!(unit(&state, master).sq, 1);
    assert!(!alive(&state, dog));
}

#[test]
fn an_army_that_is_pushed_or_swapped_has_moved() {
    let mut state = realm();
    let army = put(&mut state, "Army of the Dead", 0, 7, SURFACE);
    state.players[0].hand = vec![card("Windblast")];
    choose(&mut state, |a| matches!(a, Action::CastSpell {
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)), ..
    }));
    assert_eq!((unit(&state, army).sq, count(&state, "Skeleton", 7)), (8, 1));

    let mut state = realm();
    let army = put(&mut state, "Army of the Dead", 0, 7, SURFACE);
    let other = put(&mut state, "Foot Soldier", 0, 12, SURFACE);
    state.players[0].hand = vec![card("Swap")];
    choose(&mut state, |a| matches!(a, Action::CastSpell { target: CastTarget::Swap { .. }, .. }));
    assert_eq!((unit(&state, army).sq, unit(&state, other).sq, count(&state, "Skeleton", 7)), (12, 7, 1));
}

#[test]
fn a_minion_pulled_into_the_abyss_enters_the_void() {
    let mut state = realm();
    state.sites[6] = None;
    let assassin = put(&mut state, "Phase Assassin", 0, 7, SURFACE);
    unit_mut(&mut state, assassin).stealth = false;
    cast(&mut state, "Into the Abyss", Some(6), Some(assassin));
    assert_eq!(unit(&state, assassin).region, Region::Void);
    assert!(unit(&state, assassin).stealth);

    let mut state = realm();
    state.sites[6] = None;
    let varistus = put(&mut state, "Varistus the Evictor", 0, 7, SURFACE);
    let enemy = put(&mut state, "Phase Assassin", 1, 6, Region::Void);
    cast(&mut state, "Into the Abyss", Some(6), Some(varistus));
    assert!(!alive(&state, enemy));
}

#[test]
fn an_animated_egg_that_leaves_takes_the_soul_with_it() {
    let mut state = realm();
    let own = avatar(&state, 0);
    state.players[0].hand = vec![card("Koschei's Egg")];
    act(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: own });
    let egg = state.artifacts[0].id;
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 1, SURFACE);
    let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: Some(egg) };
    act(&mut state, Action::ActivateAbility { source_id: ghost, ability });
    assert!(alive(&state, egg));
    let registry = StaticScriptRegistry::build();
    sorcery_engine::effects::kill_unit_id(&mut state, egg);
    sorcery_engine::engine::finish_action::<false, _>(&mut state, &registry, &mut Vec::new());
    assert_eq!((state.phase, state.winner), (Phase::Over, Some(1)));
}

#[test]
fn an_animated_egg_still_counts_its_owners_turns() {
    let mut state = realm();
    let own = avatar(&state, 0);
    state.players[0].hand = vec![card("Koschei's Egg")];
    act(&mut state, Action::CastCarriedArtifact { hand_idx: 0, unit_id: own });
    let egg = state.artifacts[0].id;
    let ghost = put(&mut state, "Grösse Poltergeist", 0, 1, SURFACE);
    let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: Some(egg) };
    act(&mut state, Action::ActivateAbility { source_id: ghost, ability });
    for turns in 1..=3 {
        assert!(alive(&state, egg));
        act(&mut state, Action::EndTurn);
        assert_eq!(state.phase == Phase::Over, turns == 3);
        if turns < 3 {
            act(&mut state, Action::DrawChoice { deck: DeckChoice::Atlas });
            act(&mut state, Action::EndTurn);
            act(&mut state, Action::DrawChoice { deck: DeckChoice::Atlas });
        }
    }
    assert_eq!(state.winner, Some(1));
}

#[test]
fn a_rider_enters_the_site_its_carrier_rolls_to() {
    let mut state = realm();
    for sq in 1..4 { site(&mut state, sq, "Pond"); state.sites[usize::from(sq)].as_mut().unwrap().controller = 1; }
    // Player 1's units are enemies of player 0's Briar Patch.
    for sq in [6, 8, 12] { site(&mut state, sq, "Briar Patch"); }
    let horse = put(&mut state, "War Horse", 1, 7, SURFACE);
    let rider = put(&mut state, "Foot Soldier", 1, 7, SURFACE);
    unit_mut(&mut state, rider).carried_by = Some(horse);
    let attacker = put(&mut state, "Bosk Troll", 0, 7, SURFACE);
    state.players[1].hand = vec![card("Dodge Roll")];
    act(&mut state, Action::AttackUnit { attacker_id: attacker, target_id: horse });
    choose(&mut state, |a| matches!(a, Action::CastResponse { .. }));
    choose(&mut state, |a| matches!(a, Action::Evade { dest: Some(at) } if [6, 8, 12].contains(&at.sq)));
    // They enter together, so the site's controller orders its two triggers.
    choose(&mut state, |a| matches!(a, Action::OrderSummonSite { .. }));
    assert_eq!(unit(&state, horse).damage, 1);
    assert!(!alive(&state, rider));
}

/// Kills a unit as an effect would, then settles what follows.
fn kill(state: &mut GameState, id: u16) {
    sorcery_engine::effects::kill_unit_id(state, id);
    settle(state);
}

fn settle(state: &mut GameState) {
    sorcery_engine::engine::finish_action::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

/// Gives the turn away and back, so that nothing has been drawn on it yet.
fn fresh_turn(state: &mut GameState) {
    for _ in 0..2 {
        act(state, Action::EndTurn);
        act(state, Action::DrawChoice { deck: DeckChoice::Atlas });
    }
    state.players[0].hand.clear();
}

/// The offer to draw for Queen of Midland, which only she makes in these cases.
fn queen_offers(state: &GameState) -> bool {
    actions(state).contains(&Action::ChooseDeck { deck: None })
}

/// Puts The Immortal Throne in play and plays cards that cost 0, 1, 2 and so on, until its
/// counters equal the named card's cost.
fn throne_at_the_cost_of(state: &mut GameState, name: &str) {
    artifact(state, "The Immortal Throne", 18, SURFACE, None);
    state.sites[1] = None;
    state.players[0].hand = vec![card("Valley")];
    act(state, Action::AvatarPlaySite { hand_idx: 0, sq: 1 });
    let own = avatar(state, 0);
    unit_mut(state, own).tapped = false;
    let plain = ["Snow Leopard", "Bosk Troll", "Ghoul", "Brown Bears", "Amazon Warriors"].map(card);
    for level in 0..card(name).def().cost.unwrap() {
        if level > 0 {
            state.players[0].hand = vec![plain[usize::from(level) - 1]];
            act(state, Action::CastMinion { hand_idx: 0, sq: 12, region: SURFACE });
        }
        act(state, Action::DeclareDrawSplit { sites: 0 });
        act(state, Action::DrawChoice { deck: DeckChoice::Spellbook });
        assert!(!state.has_pending_response());
    }
    state.players[0].hand.clear();
}

fn throne_draws(state: &GameState) -> bool {
    actions(state).iter().any(|a| matches!(a, Action::DeclareDrawSplit { .. }))
}

#[test]
fn a_sacrifice_to_elder_ruins_is_a_death_nearby() {
    let mut state = realm();
    site(&mut state, 3, "Elder Ruins");
    state.players[0].collection.push(card("Shoggoth"));
    let mass = put(&mut state, "Squirming Mass", 0, 2, SURFACE);
    let pigs = put(&mut state, "Muddy Pigs", 0, 3, SURFACE);
    act(&mut state, Action::ActivateSite { sq: 3, target: SiteTarget::Offering(pigs) });
    choose(&mut state, |a| matches!(a, Action::CastSpell { source: CastSource::Collection(_), .. }));
    assert!(!alive(&state, pigs));
    assert_eq!(state.unit_power(&unit(&state, mass)), 2);
}

#[test]
fn a_minion_sacrificed_to_elder_ruins_has_died_like_any_other() {
    let sacrifice = |name: &str| {
        let mut state = realm();
        site(&mut state, 3, "Elder Ruins");
        state.players[0].collection.push(card("Shoggoth"));
        let offering = put(&mut state, name, 0, 3, SURFACE);
        act(&mut state, Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering) });
        choose(&mut state, |a| matches!(a, Action::CastSpell { source: CastSource::Collection(_), .. }));
        state
    };
    // Miracle Workers return a minion that died this turn.
    let mut state = sacrifice("Muddy Pigs");
    summon(&mut state, "Miracle Workers", 1, SURFACE);
    choose(&mut state, |a| matches!(a, Action::ChooseCemeteryCard { card: Some(_) }));
    assert_eq!(state.players[0].hand, [card("Muddy Pigs")]);
    // Sindbad's Deathrite takes him to the spellbook.
    let state = sacrifice("Sindbad");
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.players[0].spellbook.contains(&card("Sindbad")));
}

#[test]
fn an_animated_aura_dies_when_it_is_dispelled() {
    let mut state = realm();
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).card = card("Enchantress");
    let flood = aura(&mut state, "Flood", 0b110_0011 << 1);
    let bearer = put(&mut state, "Bosk Troll", 0, 8, SURFACE);
    artifact(&mut state, "Bleeding Skull", 8, SURFACE, Some(bearer));
    let victim = put(&mut state, "Cave Trolls", 1, 12, SURFACE);
    cast(&mut state, "Zap!", None, Some(victim));
    choose(&mut state, |a| *a == Action::AnimateAura { aura_id: Some(flood) });
    let life = |state: &GameState| state.avatar_of(1).unwrap().life;
    let before = life(&state);
    cast(&mut state, "Dispel", Some(6), None);
    if state.has_pending_response() {
        act(&mut state, Action::AnimateAura { aura_id: None });
    }
    assert!(!alive(&state, flood) && state.auras.is_empty());
    assert!(state.players[0].cemetery.contains(&card("Flood")));
    assert_eq!(life(&state), before - 1);
}

#[test]
fn unland_eel_drags_a_minion_down_whatever_submerges_it() {
    let mut state = realm();
    for sq in [1, 2] { site(&mut state, sq, "Stream"); }
    let eel = put(&mut state, "Unland Eel", 0, 7, SURFACE);
    let pigs = put(&mut state, "Muddy Pigs", 0, 7, SURFACE);
    // The Flood spares one Beast.
    cast(&mut state, "The Flood", None, None);
    act(&mut state, Action::ChooseUnit { unit_id: pigs });
    assert_eq!(unit(&state, eel).region, Region::Underwater);
    assert_eq!(unit(&state, pigs).region, SURFACE);
    act(&mut state, Action::ChooseDrag { source_id: eel, unit_id: Some(pigs) });
    // It can't live down there.
    assert!(!alive(&state, pigs));
    assert!(!state.has_pending_response());
}

#[test]
fn lord_of_destruction_destroys_the_site_he_strikes_for_ground_slam() {
    let mut state = realm();
    state.sites[6].as_mut().unwrap().controller = 1;
    let lord = put(&mut state, "Lord of Destruction", 0, 6, SURFACE);
    // It has more defence than the 2 damage the spell deals to other units.
    let other = put(&mut state, "Bosk Troll", 1, 6, SURFACE);
    cast(&mut state, "Ground Slam", None, Some(lord));
    assert!(state.sites[6].is_none_or(|site| site.is_rubble));
    assert!(!alive(&state, other));
}

#[test]
fn a_falling_star_strikes_each_unit_where_it_lands() {
    let mut state = realm();
    state.players[0].hand = vec![card("Falling Star")];
    act(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 6 });
    // The star falls at the end of its owner's third turn.
    for _ in 0..4 {
        act(&mut state, Action::EndTurn);
        act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
    }
    assert_eq!(state.active_player, 0);
    let shades = [0, 1].map(|_| put(&mut state, "Phantasmal Shade", 1, 6, SURFACE));
    state.players[0].hand = vec![card("Bosk Troll")];
    act(&mut state, Action::EndTurn);
    choose(&mut state, |a| matches!(a, Action::ChoosePlacement { placement: Some(Placement::Hand { sq: 6, .. }) }));
    while state.has_pending_response() && shades.iter().all(|&id| alive(&state, id)) {
        let first = actions(&state)[0];
        act(&mut state, first);
    }
    assert_eq!(shades.map(|id| alive(&state, id)), [false, false]);
}

#[test]
fn a_golden_harp_limits_the_life_a_nearby_deathrite_takes() {
    let mut state = realm();
    let maiden = put(&mut state, "Maiden, Mother, Crone", 0, 7, SURFACE);
    artifact(&mut state, "Golden Harp", 7, SURFACE, None);
    let before = state.avatar_of(1).unwrap().life;
    kill(&mut state, maiden);
    assert_eq!(state.avatar_of(1).unwrap().life, before - 2);
}

#[test]
fn a_protected_avatar_ignores_the_rack() {
    let mut state = realm();
    state.sites[5] = None;
    let own = avatar(&state, 0);
    state.players[0].hand = vec![card("Humming Hummocks")];
    act(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 5 });
    act(&mut state, Action::EndTurn);
    act(&mut state, Action::DrawChoice { deck: DeckChoice::Spellbook });
    let bearer = put(&mut state, "Foot Soldier", 1, 0, SURFACE);
    artifact(&mut state, "The Rack", 0, SURFACE, Some(bearer));
    let before = unit(&state, own).life;
    act(&mut state, Action::AttackUnit { attacker_id: bearer, target_id: own });
    while state.has_pending_response() {
        let next = actions(&state)[0];
        act(&mut state, next);
    }
    // Hummocks lets units through, so the strike still deals its 1 damage.
    assert_eq!((unit(&state, own).life, occupied_squares(&unit(&state, own)).count_ones()), (before - 1, 1));
}

#[test]
fn a_royal_bodyguard_may_take_the_damage_hemogolem_passes_on() {
    let mut state = realm();
    // The guard stands near the Avatar and the golem, which isn't royalty itself.
    put(&mut state, "Royal Bodyguard", 0, 1, SURFACE);
    let golem = put(&mut state, "Hemogolem", 0, 2, SURFACE);
    cast(&mut state, "Zap!", None, Some(golem));
    assert_eq!(unit(&state, golem).damage, 1);
    assert!(state.has_pending_response());
}

#[test]
fn a_conjured_broken_artifact_has_its_genesis() {
    let mut state = realm();
    let evil = put(&mut state, "Ghoul", 1, 7, SURFACE);
    state.players[0].cemetery.push(card("Crucifix"));
    summon(&mut state, "Scavenging Fiend", 7, SURFACE);
    choose(&mut state, |a| matches!(a, Action::ChooseCemeteryCard { card: Some(_) }));
    assert_eq!(state.artifacts.len(), 1);
    assert!(!alive(&state, evil));
}

#[test]
fn telekinesis_picks_up_the_treasures() {
    let mut state = realm();
    let treasures = artifact(&mut state, "13 Treasures of Britain", 1, SURFACE, None);
    cast(&mut state, "Telekinesis", None, Some(treasures));
    while state.has_pending_response() {
        choose(&mut state, |a| matches!(a, Action::DrawChoice { deck: DeckChoice::Spellbook } | Action::DeclareDrawSplit { sites: 0 }));
    }
    assert_eq!(state.players[0].hand.len(), 1);
    assert_eq!(state.artifacts[0].carried_by, None);
}

// 13 Treasures of Britain act "When picked up". Telekinesis "snatches and picks up", and Thieving Magpie "may pick up
// carried artifacts". Sneak Thief only steals, and Lord of Greed only "snatches".
#[test]
fn only_a_theft_that_picks_up_the_treasures_sets_them_off() {
    for (thief, sets_off) in [("Telekinesis", true), ("Sneak Thief", false), ("Lord of Greed", false)] {
        let mut state = realm();
        let bearer = put(&mut state, "Foot Soldier", 1, 1, SURFACE);
        let treasures = artifact(&mut state, "13 Treasures of Britain", 1, SURFACE, Some(bearer));
        let drawn = state.players[0].hand.len();
        let taker = if thief == "Telekinesis" {
            cast(&mut state, thief, None, Some(treasures));
            None
        } else {
            let id = put(&mut state, thief, 0, 1, SURFACE);
            act(&mut state, if thief == "Sneak Thief" {
                Action::ActivateAbility { source_id: id, ability: Activation::StealArtifact { artifact_id: treasures } }
            } else { Action::EndTurn });
            Some(id)
        };
        while sets_off && state.has_pending_response() {
            choose(&mut state, |a| matches!(a, Action::DrawChoice { deck: DeckChoice::Spellbook } | Action::DeclareDrawSplit { sites: 0 }));
        }
        assert_eq!(state.artifacts[0].carried_by, taker, "{thief}");
        assert_eq!(state.players[0].hand.len() - drawn, usize::from(sets_off), "{thief}");
    }
}

#[test]
fn salted_earth_takes_no_site_from_an_atlas_or_a_corner() {
    for salted in [false, true] {
        let mut state = realm();
        let own = avatar(&state, 0);
        unit_mut(&mut state, own).card = card("Pathfinder");
        state.sites[1] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), 0, 1) });
        state.sites[4] = Some(Site { is_rubble: true, ..Site::played(card("Rubble"), 0, 4) });
        if salted {
            aura(&mut state, "Salt the Earth", 1 << 1);
            aura(&mut state, "Salt the Earth", 1 << 4);
            settle(&mut state);
        }
        assert_eq!(actions(&state).contains(&Action::AvatarPlayAtlasSite { sq: 1 }), !salted, "from the atlas");
        unit_mut(&mut state, own).card = card("Sorcerer");
        state.players[0].hand = vec![card("Cornerstone")];
        assert_eq!(actions(&state).contains(&Action::AvatarPlaySite { hand_idx: 0, sq: 4 }), !salted, "in a corner");
    }
}

#[test]
fn false_idol_sees_a_winter_nymph_tap_an_arrival() {
    let mut state = realm();
    artifact(&mut state, "False Idol", 7, SURFACE, None);
    put(&mut state, "Winter Nymph", 1, 7, SURFACE);
    settle(&mut state);
    let before = state.players[1].hand.len();
    let arrival = summon(&mut state, "Bosk Troll", 7, SURFACE);
    assert!(unit(&state, arrival).tapped);
    assert_eq!(state.players[1].hand.len(), before + 1);
}

#[test]
fn a_draw_from_the_collection_is_a_draw() {
    let mut state = realm();
    put(&mut state, "Queen of Midland", 1, 12, SURFACE);
    state.players[0].collection.push(card("Blink"));
    let own = avatar(&state, 0);
    let curiosa = artifact(&mut state, "Erik's Curiosa", 0, SURFACE, Some(own));
    let ability = Activation::Printed { slot: 0, target_sq: None, target_unit: None };
    act(&mut state, Action::ActivateAbility { source_id: curiosa, ability });
    act(&mut state, Action::DrawFromCollection { card: card("Blink") });
    assert!(queen_offers(&state));
    let view = sorcery_engine::ecs::observation::observe(&state, 1.try_into().unwrap(), &StaticScriptRegistry::build());
    assert!(view.players[0].revealed_hand.is_empty());
}

#[test]
fn queen_of_midland_sees_a_minion_draw_its_own_spell() {
    let mut state = realm();
    put(&mut state, "Queen of Midland", 1, 12, SURFACE);
    state.players[0].hand = vec![card("Foot Soldier"), card("Runeling")];
    act(&mut state, Action::CastMinion { hand_idx: 1, sq: 1, region: SURFACE });
    assert!(queen_offers(&state));
}

#[test]
fn queen_of_midland_compares_hands_after_both_players_have_drawn() {
    for queen in [0, 1] {
        let mut state = realm();
        put(&mut state, "Queen of Midland", queen, 12, SURFACE);
        put(&mut state, "Seelie Court", 1, 13, SURFACE);
        act(&mut state, Action::EndTurn);
        assert_eq!([0, 1].map(|p: usize| state.players[p].hand.len()), [1, 1]);
        assert!(!queen_offers(&state), "both drew one spell; the Queen is player {queen}'s");
    }
}

#[test]
fn the_immortal_throne_counts_casts_from_every_zone() {
    // From the collection.
    let mut state = realm();
    site(&mut state, 3, "Elder Ruins");
    state.players[0].collection.push(card("Shoggoth"));
    throne_at_the_cost_of(&mut state, "Shoggoth");
    let pigs = put(&mut state, "Foot Soldier", 0, 3, SURFACE);
    act(&mut state, Action::ActivateSite { sq: 3, target: SiteTarget::Offering(pigs) });
    choose(&mut state, |a| matches!(a, Action::CastSpell { source: CastSource::Collection(_), .. }));
    assert!(throne_draws(&state), "collection");

    // From a cemetery.
    let mut state = realm();
    state.players[0].cemetery.push(card("Zap!"));
    throne_at_the_cost_of(&mut state, "Zap!");
    summon(&mut state, "Skeleton Mage", 1, SURFACE);
    choose(&mut state, |a| matches!(a, Action::CastBuriedMagic { .. }));
    assert!(throne_draws(&state), "cemetery");

    // As a copy.
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, 1, SURFACE);
    throne_at_the_cost_of(&mut state, "Selfsame Simulacrum");
    state.players[0].hand = vec![card("Selfsame Simulacrum")];
    act(&mut state, Action::CastMinion { hand_idx: 0, sq: 1, region: SURFACE });
    act(&mut state, Action::ChooseEntity { entity_id: Some(soldier) });
    assert!(throne_draws(&state), "copy");
}

#[test]
fn black_mass_draws_one_spell_in_the_garden_of_eden() {
    let mut state = realm();
    fresh_turn(&mut state);
    site(&mut state, 5, "Garden of Eden");
    state.players[0].spellbook = ["Blink", "Bone Rabble", "Barrow Wight", "Ghoul"].map(card).to_vec().into();
    cast(&mut state, "Black Mass", None, None);
    for _ in 0..3 {
        choose(&mut state, |a| matches!(a, Action::ChooseCard { card: Some(_) }));
    }
    while state.has_pending_response() {
        let next = actions(&state)[0];
        act(&mut state, next);
    }
    assert_eq!(state.players[0].hand.len(), 1);
    // The rest go to the bottom of the spellbook, with the chosen spells that weren't drawn.
    assert_eq!(state.players[0].spellbook.len(), 3);
    let view = sorcery_engine::ecs::observation::observe(&state, 1.try_into().unwrap(), &StaticScriptRegistry::build());
    assert_eq!(view.players[0].revealed_hand, state.players[0].hand.as_slice());
}

#[test]
fn a_mermaid_that_cannot_draw_leaves_the_spellbook_alone() {
    let mut state = realm();
    fresh_turn(&mut state);
    site(&mut state, 5, "Garden of Eden");
    state.players[0].spellbook = ["Blink", "Ghoul", "Zap!"].map(card).to_vec().into();
    sorcery_engine::engine::draw_spellbook(&mut state, 0, 1);
    let before = format!("{:?}", state.players[0].spellbook);
    summon(&mut state, "Deep-Sea Mermaids", 1, SURFACE);
    assert_eq!(format!("{:?}", state.players[0].spellbook), before);
}

#[test]
fn wind_sylph_may_push_after_each_kind_of_magic() {
    for name in ["Lightning Bolt", "Chain Lightning", "Whirling Blades", "Tactical Move", "Flanking Maneuver"] {
        let mut state = realm();
        let sylph = put(&mut state, "Wind Sylph", 0, 7, SURFACE);
        let enemy = put(&mut state, "Bosk Troll", 1, 7, SURFACE);
        put(&mut state, "Foot Soldier", 0, 6, SURFACE);
        state.players[0].hand = vec![card(name)];
        choose(&mut state, |a| match a {
            Action::CastMagic { caster_id, target_unit, .. } => *caster_id == sylph && *target_unit != Some(sylph),
            Action::CastSpell { caster_id, .. } => *caster_id == sylph,
            _ => false,
        });
        let push = |a: &Action| matches!(a, Action::ChooseUnitStep { unit_id, .. } if *unit_id == enemy);
        let mut answers = 0;
        while state.has_pending_response() && !actions(&state).iter().any(push) && answers < 40 {
            let offered = actions(&state);
            let next = offered.iter().find(|a| matches!(a, Action::ChooseCost { choice: CostChoice::Finish })).unwrap_or(offered.last().unwrap());
            act(&mut state, *next);
            answers += 1;
        }
        assert!(actions(&state).iter().any(push), "{name}");
    }
}

#[test]
fn lord_of_destruction_destroys_a_site_that_defends_itself() {
    let mut state = realm();
    site(&mut state, 6, "Free City");
    state.sites[6].as_mut().unwrap().controller = 1;
    let lord = put(&mut state, "Lord of Destruction", 0, 6, SURFACE);
    act(&mut state, Action::AttackSite { attacker_id: lord, sq: 6 });
    choose(&mut state, |a| matches!(a, Action::DefendWithSite));
    while state.action_player() == 1 { choose(&mut state, |a| matches!(a, Action::Defend { units: Picks::NONE })); }
    assert!(state.sites[6].is_none_or(|site| site.is_rubble));
}

#[test]
fn merlins_staff_counts_a_copy_its_bearer_casts() {
    let mut state = realm();
    let own = avatar(&state, 0);
    unit_mut(&mut state, own).card = card("Archimago");
    artifact(&mut state, "Merlin's Staff", 0, SURFACE, Some(own));
    let target = put(&mut state, "Bosk Troll", 1, 1, SURFACE);
    state.players[0].cemetery.extend(["Zap!", "Zap!", "Zap!"].map(card));
    let before = state.unit_power(&unit(&state, own));
    act(&mut state, Action::CopyFromCemetery { source_id: own });
    while state.unit_index(target).is_some_and(|at| state.units[at].damage == 0) && state.has_pending_response() {
        let next = actions(&state)[0];
        act(&mut state, next);
    }
    assert_eq!(state.unit_power(&unit(&state, own)), before + 1);
}

#[test]
fn sow_the_earth_plays_no_site_on_salted_ground() {
    let mut state = realm();
    state.sites[7] = None;
    aura(&mut state, "Salt the Earth", 1 << 7);
    state.players[0].hand = vec![card("Sow the Earth")];
    let atlas = state.players[0].atlas.len();
    act(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 7 });
    assert!(state.sites[7].is_none());
    assert_eq!(state.players[0].atlas.len(), atlas);
}

#[test]
fn sir_perceval_draws_when_he_is_pushed_onto_the_chosen_site() {
    let mut state = realm();
    let perceval = summon(&mut state, "Sir Perceval", 7, SURFACE);
    act(&mut state, Action::ChooseSquare { sq: Some(8) });
    state.players[0].hand = vec![card("Windblast")];
    choose(&mut state, |a| matches!(a, Action::CastSpell {
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)), ..
    }));
    assert_eq!(unit(&state, perceval).sq, 8);
    assert!(actions(&state).contains(&Action::ChooseDeck { deck: Some(DeckChoice::Spellbook) }));
}

#[test]
fn a_shrine_on_gnome_hollows_teleports_no_strong_dragon() {
    let mut state = realm();
    site(&mut state, 1, "Gnome Hollows");
    let dragon = put(&mut state, "Ancient Dragon", 0, 8, SURFACE);
    state.players[0].hand = vec![card("Shrine of the Dragonlord")];
    act(&mut state, Action::CastArtifact { hand_idx: 0, sq: 1, region: SURFACE });
    assert_eq!(unit(&state, dragon).sq, 8);
}

// City of Souls lets its enemies redirect the damage, here to a minion that has an artifact to choose.
#[test]
fn a_minion_that_dies_during_blasphemy_chooses_no_artifact() {
    let mut state = realm();
    state.sites[7] = Some(Site::played(card("City of Souls"), 1, 7));
    put(&mut state, "Cave Trolls", 0, 7, SURFACE);
    let chooser = put(&mut state, "Cave Trolls", 0, 1, SURFACE);
    let victim = put(&mut state, "Foot Soldier", 0, 2, SURFACE);
    let pairs = [1, 1, 2, 2].map(|sq| artifact(&mut state, "Toolbox", sq, SURFACE, None));
    cast(&mut state, "Blasphemy", None, None);
    while state.has_pending_response() {
        let offered = actions(&state);
        let redirect = offered.iter().copied().find(|action| *action == Action::ChooseEntity { entity_id: Some(victim) });
        act(&mut state, redirect.unwrap_or(offered[0]));
    }
    assert!(alive(&state, chooser) && !alive(&state, victim));
    let left = pairs.map(|id| state.artifacts.iter().any(|artifact| artifact.id == id));
    assert_eq!(left.iter().filter(|left| **left).count(), 3, "only the living minion destroyed one: {left:?}");
}

/// FAQ, Jack the Ripper 3eb05390: "being disabled prevents a minion from taking any actions granted by an
/// effect." Silenced, he loses Stealth but still kills.
#[test]
fn jack_the_ripper_kills_nobody_if_he_enters_disabled() {
    for (cover, stealth, disabled) in [
        (None, true, false), (Some("Silence"), false, false),
        (Some("Man-made Ice Age"), false, true), (Some("A Midsummer Night's Dream"), false, true),
    ] {
        let mut state = realm();
        let victim = put(&mut state, "Foot Soldier", 1, 12, SURFACE);
        // Midsummer Night's Dream only lasts while a Fairy is there.
        if disabled { put(&mut state, "Sling Pixies", 0, 12, SURFACE); }
        if let Some(name) = cover {
            aura(&mut state, name, 1 << 6 | 1 << 7 | 1 << 11 | 1 << 12);
            settle(&mut state);
        }
        state.players[0].hand = vec![card("Jack the Ripper")];
        choose(&mut state, |action| matches!(action,
            Action::CastSpell { target: CastTarget::AtMortal { victim: id, .. }, .. } if *id == victim));
        let jack = *state.units.iter().find(|unit| unit.card == card("Jack the Ripper")).unwrap();
        assert_eq!((jack.is_disabled(), jack.stealth), (disabled, stealth), "{cover:?}");
        assert_eq!(alive(&state, victim), disabled, "{cover:?}");
    }
}

/// Whether an attack by `name` along `steps` from `start` can be defended, with a Dread Thicket at 6.
fn thicket_attack_is_defended(name: &str, start: u8, steps: &[u8]) -> bool {
    let mut state = realm();
    site(&mut state, 6, "Dread Thicket");
    let attacker = put(&mut state, name, 0, start, SURFACE);
    let end = *steps.last().unwrap();
    let target = put(&mut state, "Foot Soldier", 1, end, SURFACE);
    put(&mut state, "Bosk Troll", 1, end, SURFACE);
    let steps: Vec<Loc> = steps.iter().map(|&sq| Loc { sq, region: SURFACE }).collect();
    act(&mut state, Action::MoveByPath {
        unit_id: attacker, path: MovePath::from_steps(&steps).unwrap(), attack: Some(AttackTarget::Unit(target)),
    });
    actions(&state).iter().any(|action| matches!(action, Action::Defend { .. }))
}

/// FAQ, Dread Thicket 6f979ffe: "It doesn't matter if the unit took steps before entering the Dread Thicket."
#[test]
fn an_attack_one_step_out_of_dread_thicket_cannot_be_defended_after_a_longer_move() {
    assert!(!thicket_attack_is_defended("Snallygaster", 6, &[7]));
    assert!(!thicket_attack_is_defended("Snallygaster", 5, &[6, 7]));
    assert!(thicket_attack_is_defended("Snallygaster", 6, &[7, 8]), "two steps away");
    assert!(thicket_attack_is_defended("Snallygaster", 11, &[12, 7]), "never in the Thicket");
    // A giant leaves with its last square, wherever its other squares are.
    assert!(!thicket_attack_is_defended("Mountain Giant", 6, &[7]));
    assert!(thicket_attack_is_defended("Mountain Giant", 5, &[6]), "still on the Thicket");
}

// --- Bureau of Occult Control: "Players must pay (2) to access a collection or cemetery." ---
// Its FAQ: "Access" occurs if a card would leave the collection or cemetery zone, one payment gives
// "the entire effect access", and "You may choose not to pay the (2) and resolve the rest of the effect".

/// `realm` with player 1's only site a Bureau, or not.
fn bureau(taxed: bool) -> GameState {
    let mut state = realm();
    if taxed {
        state.sites[19] = Some(Site::played(card("Bureau of Occult Control"), 1, 19));
    }
    state
}

fn set_mana(state: &mut GameState, amount: u16) {
    let spare = state.available_mana(0).saturating_sub(amount);
    assert!(state.pay_mana(0, spare as u8));
    let short = amount - state.available_mana(0);
    state.gain_mana(0, short as u8);
}

/// Answers every choice, taking or refusing whatever is optional.
fn answer(state: &mut GameState, take: bool) {
    for _ in 0..30 {
        if !state.has_pending_response() || state.active_player != 0 { return; }
        let offered = actions(state);
        let refuses = |a: &Action| matches!(a,
            Action::ChoosePayment { pay: false } | Action::ChooseEntity { entity_id: None }
            | Action::ChooseCemeteryCard { card: None } | Action::ChooseCard { card: None }
            | Action::ChoosePlacement { placement: None });
        let reply = offered.iter().find(|a| refuses(a) != take).or(offered.first()).copied();
        act(state, reply.expect("a choice"));
    }
    panic!("still choosing: {:?}", actions(state));
}

fn die(state: &mut GameState, name: &str) {
    let id = put(state, name, 0, 7, SURFACE);
    sorcery_engine::effects::kill_minion(state, id);
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
}

fn play_site(state: &mut GameState, name: &str) {
    state.sites[6] = None;
    state.players[0].hand.push(card(name));
    let hand_idx = state.players[0].hand.len() - 1;
    act(state, Action::AvatarPlaySite { hand_idx, sq: 6 });
}

/// Fills both of player 0's piles, and player 1's, with `cards`.
fn stock(state: &mut GameState, cards: &[&str]) {
    for seat in &mut state.players {
        seat.cemetery.extend(cards.iter().map(|name| card(name)));
        seat.collection.extend(cards.iter().map(|name| card(name)));
    }
}

fn piles(state: &GameState, stocked: &[&str]) -> usize {
    state.players.iter().flat_map(|seat| seat.cemetery.iter().chain(&seat.collection))
        .filter(|held| stocked.contains(&held.def().name)).count()
}

#[test]
fn every_effect_that_takes_cards_pays_the_bureau_once_or_goes_without_them() {
    type Case = (&'static [&'static str], fn(&mut GameState));
    let cases: &[Case] = &[
        (&["Ogre Goons", "Blink", "Zap!", "Firebolts"], |s| { summon(s, "Legion of Gall", 7, SURFACE); }),
        (&["Ghoul"], |s| { summon(s, "Young Master Damion", 7, SURFACE); }),
        (&["Phantom Steed", "Lucid Dreamers"], |s| { summon(s, "Ultimate Horror", 7, SURFACE); }),
        (&["Ghoul"], |s| die(s, "Those Who Linger")),
        (&["Horrible Hybrids"], |s| die(s, "Estranged Loner")),
        (&["Scourge Zombies"], |s| die(s, "Foot Soldier")),
        (&["Merlin's Staff", "Sir Galahad"], |s| { summon(s, "The Lady of the Lake", 7, SURFACE); }),
        (&["Ghoul"], |s| cast(s, "Carrionette", None, None)),
        (&["Bosk Troll", "Blink"], |s| cast(s, "Return to Nature", None, None)),
        (&["Bosk Troll", "Ogre Goons"], |s| {
            cast(s, "Corpse Explosion", None, None);
            act(s, Action::ChooseDestination { dest: Loc { sq: 11, region: SURFACE } });
        }),
        (&["Eltham Townsfolk", "Serava Townsfolk"], |s| cast(s, "Harvest Festival", Some(7), None)),
        (&["Bosk Troll"], |s| cast(s, "Rescue", None, None)),
        (&["Bosk Troll"], |s| play_site(s, "Pillar of Zeiros")),
        (&["Bosk Troll", "Ogre Goons"], |s| play_site(s, "Plague Pits")),
        (&["Bone Rabble"], |s| play_site(s, "Valley")),
        (&["Just a Rock"], |s| {
            s.players[0].hand.push(card("Scarecrow"));
            play_site(s, "Trade Encampment");
        }),
    ];
    let mut wrong = Vec::new();
    for &(stocked, start) in cases {
        let play = |taxed, take| {
            let mut state = bureau(taxed);
            stock(&mut state, stocked);
            let (mana, before) = (i32::from(state.available_mana(0)), piles(&state, stocked));
            start(&mut state);
            answer(&mut state, take);
            (mana - i32::from(state.available_mana(0)), before - piles(&state, stocked))
        };
        let (price, taken) = play(false, true);
        assert!(taken > 0, "{stocked:?} takes nothing");
        let taxed = (play(true, true), play(true, false));
        if taxed != ((price + 2, taken), (price, 0)) { wrong.push((stocked, price, taken, taxed)); }
    }
    assert!(wrong.is_empty(), "(cards, untaxed price, cards taken, (paid, declined)): {wrong:#?}");
}

#[test]
fn regurgitator_fills_its_belly_only_if_the_bureau_is_paid() {
    for (mana, pay, eaten) in [(2, true, 1), (2, false, 0), (1, false, 0)] {
        let mut state = bureau(true);
        put(&mut state, "Regurgitator", 0, 7, SURFACE);
        state.players[1].cemetery.push(card("Bosk Troll"));
        set_mana(&mut state, mana);
        act(&mut state, Action::EndTurn);
        assert_eq!(actions(&state).contains(&Action::ChoosePayment { pay: true }), mana == 2);
        if mana == 2 { act(&mut state, Action::ChoosePayment { pay }); }
        assert_eq!(state.players[1].banished.len(), eaten);
        assert_eq!(state.active_player, 1);
    }
}

#[test]
fn every_ability_that_takes_cards_needs_the_bureaus_fee_on_top_of_its_own_price() {
    type Case = (&'static str, u16, fn(&mut GameState) -> u16);
    let cases: &[Case] = &[
        ("Arctic Fox", 1, |s| avatar(s, 0)),
        ("Barrow Wight", 2, |s| put(s, "Skeleton", 0, 7, SURFACE)),
        ("Bone Jumble", 1, |s| put(s, "Skeleton", 0, 7, SURFACE)),
        ("Zombie Bruiser", 4, |s| put(s, "Skeleton", 0, 7, SURFACE)),
        ("Zap!", 0, |s| put(s, "Book Burners", 0, 7, SURFACE)),
        ("Bosk Troll", 0, |s| put(s, "Clairvoyant", 0, 7, SURFACE)),
        ("Bosk Troll", 0, |s| put(s, "Stiff-pitch Witch", 0, 7, SURFACE)),
        ("Bosk Troll", 0, |s| put(s, "Assimilator Snail", 0, 7, SURFACE)),
        ("Bosk Troll", 0, |s| {
            let bearer = put(s, "Foot Soldier", 0, 7, SURFACE);
            put(s, "Foot Soldier", 0, 7, SURFACE);
            artifact(s, "Corpse Catapult", 7, SURFACE, Some(bearer))
        }),
        ("Bosk Troll", 0, |s| {
            let bearer = put(s, "Foot Soldier", 0, 7, SURFACE);
            artifact(s, "Pile of Skulls", 7, SURFACE, Some(bearer))
        }),
        ("Vile Imp", 0, |s| {
            let id = avatar(s, 0);
            unit_mut(s, id).card = card("Flamecaller");
            id
        }),
    ];
    let takes = |ability: &Activation| matches!(ability,
        Activation::BanishFromCemetery { .. } | Activation::SacrificeToSummon { .. } | Activation::BanishAt { .. }
        | Activation::CopyDeadMinion { .. } | Activation::LaunchAt { .. } | Activation::Aim(_));
    let mut free = Vec::new();
    for &(name, price, start) in cases {
        let mut state = bureau(true);
        state.players[0].cemetery.push(card(name));
        let source = start(&mut state);
        set_mana(&mut state, price + 1);
        if abilities(&state, source).iter().any(takes) {
            free.push(state.artifacts.last().map_or_else(|| unit(&state, source).card, |held| held.card).def().name);
            continue;
        }
        set_mana(&mut state, price + 2);
        let ability = abilities(&state, source).into_iter().find(takes).unwrap_or_else(|| panic!("{name} can pay both"));
        act(&mut state, Action::ActivateAbility { source_id: source, ability });
        assert_eq!(state.available_mana(0), 0, "{name}");
        assert!(!state.players[0].cemetery.contains(&card(name)));
    }
    assert!(free.is_empty(), "used without the mana for both: {free:?}");
}

#[test]
fn simultaneous_triggers_each_ask_for_the_bureaus_fee_in_their_declared_order() {
    use sorcery_engine::ecs::observation::observe_for_policy;
    let pay = Action::ChoosePayment { pay: true };
    let [ours, theirs] = [0u8, 1].map(|player| player.try_into().unwrap());
    for first in ["Legion of Gall", "Ultimate Horror"] {
        let mut state = bureau(true);
        stock(&mut state, &["Phantom Steed"]);
        state.players[0].spellbook = vec![card("Legion of Gall"), card("Ultimate Horror")].into();
        cast(&mut state, "Golden Dawn", None, None);
        while !actions(&state).iter().any(|a| matches!(a, Action::OrderGenesis { .. })) {
            let next = actions(&state)[0];
            act(&mut state, next);
        }
        let id = state.units.iter().find(|unit| unit.card == card(first)).unwrap().id;
        act(&mut state, Action::OrderGenesis { unit_id: id });
        let mana = state.available_mana(0);
        let mut asked = Vec::new();
        while state.has_pending_response() {
            let offered = actions(&state);
            let view = |viewer| observe_for_policy(&state, viewer, &StaticScriptRegistry::build()).visible_choices;
            assert_eq!(view(ours), offered);
            assert!(view(theirs).is_empty());
            if offered.contains(&pay) {
                asked.extend(state.pending_choice_source(ours, pay));
                act(&mut state, pay);
            } else {
                act(&mut state, offered[0]);
            }
        }
        let second = if first == "Ultimate Horror" { "Legion of Gall" } else { "Ultimate Horror" };
        assert_eq!(asked, [first, second].map(card));
        assert_eq!(state.available_mana(0), mana - 4);
    }
}

#[test]
fn a_genesis_fired_by_the_geistwood_pays_the_bureau() {
    let mut state = bureau(true);
    site(&mut state, 7, "The Geistwood");
    state.players[1].collection = vec![card("Blink")];
    let mana = state.available_mana(0);
    die(&mut state, "Legion of Gall");
    answer(&mut state, true);
    assert_eq!(state.available_mana(0), mana - 2);
}

#[test]
fn nobody_can_pay_the_bureau_on_an_opponents_turn() {
    let mut state = bureau(true);
    state.players[0].collection.push(card("Ghoul"));
    state.active_player = 1;
    die(&mut state, "Those Who Linger");
    assert!(!state.has_pending_response());
    assert_eq!(state.players[0].collection, [card("Ghoul")]);
}

#[test]
fn mortal_soil_is_dispelled_unless_its_controller_pays_the_bureau() {
    for (mana, pay) in [(2, true), (2, false), (1, false)] {
        let mut state = bureau(true);
        state.sites[8].as_mut().unwrap().controller = 1;
        state.players[0].cemetery.push(card("Bosk Troll"));
        let soil = aura(&mut state, "Mortal Soil", 1 << 8);
        let attacker = put(&mut state, "Ogre Goons", 0, 8, SURFACE);
        set_mana(&mut state, mana);
        let life = state.avatar_of(1).unwrap().life;
        act(&mut state, Action::AttackSite { attacker_id: attacker, sq: 8 });
        assert_eq!(state.has_pending_response(), mana == 2);
        if mana == 2 { act(&mut state, Action::ChoosePayment { pay }); }
        assert_eq!(state.available_mana(0), if pay { 0 } else { mana });
        assert_eq!(state.players[0].banished.len(), usize::from(pay));
        assert_eq!(state.auras.iter().any(|a| a.id == soil), pay);
        assert_eq!(state.avatar_of(1).unwrap().life == life, pay, "unprevented damage reaches the site");
    }
}

#[test]
fn grim_reaper_pays_the_bureau_only_for_the_cemetery_it_searches() {
    for (copies, mana, pay) in [(1, 2, true), (1, 2, false), (1, 1, false), (0, 2, false)] {
        let mut state = bureau(true);
        let reaper = put(&mut state, "Grim Reaper", 0, 7, SURFACE);
        let victim = put(&mut state, "Foot Soldier", 1, 7, SURFACE);
        state.players[1].cemetery.extend(vec![card("Foot Soldier"); copies]);
        state.players[1].spellbook = vec![card("Foot Soldier"), card("Blink")].into();
        set_mana(&mut state, mana);
        act(&mut state, Action::AttackUnit { attacker_id: reaper, target_id: victim });
        let asked = actions(&state).contains(&Action::ChoosePayment { pay: true });
        assert_eq!(asked, copies == 1 && mana == 2);
        if asked { act(&mut state, Action::ChoosePayment { pay }); }
        assert!(!alive(&state, victim) && !state.has_pending_response());
        assert_eq!(state.players[1].spellbook.as_slice(), [card("Blink")], "the other zones are free");
        assert_eq!(state.players[1].cemetery.len(), if pay { 0 } else { copies });
        assert_eq!(state.available_mana(0), if pay { 0 } else { mana });
    }
}

#[test]
fn captain_baldassare_pays_the_bureau_for_each_spell_cast_from_the_other_cemetery() {
    let plundered = |state: &GameState| actions(state).into_iter()
        .find(|a| format!("{a:?}").contains("Plundered"));
    let mut state = bureau(true);
    let captain = put(&mut state, "Captain Baldassare", 0, 7, SURFACE);
    state.sites[7].as_mut().unwrap().controller = 1;
    state.players[1].spellbook = vec![card("Ogre Goons"); 3].into();
    act(&mut state, Action::AttackSite { attacker_id: captain, sq: 7 });
    let price = u16::from(card("Ogre Goons").def().cost.unwrap());
    set_mana(&mut state, price + 1);
    assert_eq!(plundered(&state), None);
    set_mana(&mut state, price + 2);
    let action = plundered(&state).expect("a plundered cast");
    act(&mut state, action);
    assert_eq!((state.available_mana(0), state.players[1].cemetery.len()), (0, 2));
}

#[test]
fn collection_forms_need_the_bureaus_fee() {
    let mut state = bureau(true);
    for sq in [12, 13, 14] { site(&mut state, sq, "Stream"); }
    site(&mut state, 7, "Gilman House");
    state.players[0].collection = vec![card("Horrible Hybrids"); 2];
    let victim = put(&mut state, "Foot Soldier", 0, 7, SURFACE);
    let transform = Action::ActivateSite { sq: 7, target: SiteTarget::Unit(victim) };
    set_mana(&mut state, 1);
    assert!(!actions(&state).contains(&transform));
    set_mana(&mut state, 2);
    act(&mut state, transform);
    assert_eq!((state.available_mana(0), state.players[0].collection.len()), (0, 1));

    let mut state = bureau(true);
    state.players[0].collection = vec![card("Horrible Hybrids")];
    let victim = put(&mut state, "Foot Soldier", 1, 1, SURFACE);
    cast(&mut state, "Monstermorphosis", None, Some(victim));
    act(&mut state, Action::EndTurn);
    choose(&mut state, |a| matches!(a, Action::DrawChoice { .. }));
    act(&mut state, Action::EndTurn);
    let mana = state.available_mana(0);
    act(&mut state, Action::ChooseCard { card: Some(card("Horrible Hybrids")) });
    assert_eq!(state.available_mana(0), mana - 2);
    assert_eq!(unit(&state, victim).card, card("Horrible Hybrids"));
}

// Its FAQ: "The (2) is paid when the ability which would 'access' cards is put on the storyline."

/// Casts Golden Dawn and deals each minion to its square, then orders the Genesis abilities as listed.
fn golden_dawn(state: &mut GameState, minions: &[(&str, u8)]) {
    state.players[0].spellbook = minions.iter().rev().map(|(name, _)| card(name)).collect();
    cast(state, "Golden Dawn", None, None);
    for &(_, sq) in minions {
        act(state, Action::ChooseSquare { sq: Some(sq) });
    }
    while let Some(entry) = actions(state).into_iter().find(|a| matches!(a, Action::OrderPassiveEntry { .. })) {
        act(state, entry);
    }
    for (name, _) in minions {
        let id = state.units.iter().find(|unit| unit.card == card(name)).expect("a dealt minion").id;
        if actions(state).contains(&Action::OrderGenesis { unit_id: id }) {
            act(state, Action::OrderGenesis { unit_id: id });
        }
    }
}

const PAY: Action = Action::ChoosePayment { pay: true };

/// The card that player 0 is asked to pay for. Player 1 sees no choice.
fn paying_for(state: &GameState) -> &'static str {
    let [_, other] = [0, 1].map(|seat| expand_actions_with(state, seat, &StaticScriptRegistry::build()));
    assert!(other.is_empty());
    state.pending_choice_source(Player::P0, PAY).expect("a payment").def().name
}

#[test]
fn a_genesis_pays_for_the_bureau_that_stood_when_it_was_declared() {
    for pay in [true, false] {
        let mut state = realm();
        site(&mut state, 0, "Bureau of Occult Control");
        state.players[1].collection = vec![card("Blink")];
        golden_dawn(&mut state, &[("King Krakalak", 0), ("Legion of Gall", 3)]);
        assert!(state.sites[0].is_some_and(|site| !site.is_rubble), "Krakalak waits for the declarations");
        assert_eq!(paying_for(&state), "Legion of Gall");
        let mana = state.available_mana(0);
        act(&mut state, Action::ChoosePayment { pay });
        assert!(state.sites[0].is_none_or(|site| site.is_rubble));
        act(&mut state, Action::ChoosePlayer { player: 1 });
        answer(&mut state, true);
        assert_eq!(state.players[1].banished.len(), usize::from(pay));
        // The Bureau's own mana left with it.
        assert!(state.available_mana(0) + if pay { 3 } else { 1 } >= mana);
    }
}

#[test]
fn a_genesis_owes_nothing_to_a_bureau_played_after_it_was_declared() {
    let mut state = realm();
    site(&mut state, 1, "Rubble");
    state.players[0].atlas = vec![card("Bureau of Occult Control")].into();
    state.players[1].collection = vec![card("Blink")];
    golden_dawn(&mut state, &[("Emberleaf Dryad", 0), ("Legion of Gall", 3)]);
    act(&mut state, Action::ChoosePlayer { player: 1 });
    answer(&mut state, true);
    assert_eq!(state.sites[1].unwrap().card, card("Bureau of Occult Control"));
    assert_eq!(state.players[1].banished, [card("Blink")]);
}

/// Kills these minions of player 0 together, and orders their Deathrites as listed.
fn die_together(state: &mut GameState, names: &[&str]) {
    let ids: Vec<_> = names.iter().map(|name| put(state, name, 0, 7, SURFACE)).collect();
    for &id in &ids { sorcery_engine::effects::kill_minion(state, id); }
    sorcery_engine::engine::check_state_based_with::<false, _>(state, &StaticScriptRegistry::build(), &mut Vec::new());
    for unit_id in ids {
        if actions(state).contains(&Action::OrderDeathrite { unit_id }) {
            act(state, Action::OrderDeathrite { unit_id });
        }
    }
}

#[test]
fn a_deathrite_owes_nothing_to_a_bureau_played_after_it_was_declared() {
    let mut state = realm();
    state.sites[6] = None;
    state.players[0].atlas = vec![card("Bureau of Occult Control")].into();
    state.players[0].collection = vec![card("Ghoul")];
    die_together(&mut state, &["Clay Golem", "Those Who Linger"]);
    while state.has_pending_response() {
        assert!(!actions(&state).contains(&PAY));
        let next = actions(&state)[0];
        act(&mut state, next);
    }
    assert!(state.sites[6].is_some_and(|site| site.card == card("Bureau of Occult Control")));
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn simultaneous_deathrites_are_paid_for_before_the_first_resolves() {
    let mut state = bureau(true);
    state.players[0].collection = vec![card("Ghoul"), card("Horrible Hybrids")];
    let mana = state.available_mana(0);
    die_together(&mut state, &["Those Who Linger", "Estranged Loner"]);
    assert_eq!(paying_for(&state), "Those Who Linger");
    act(&mut state, PAY);
    assert_eq!(state.players[0].collection.len(), 2, "nothing has resolved");
    assert_eq!(paying_for(&state), "Estranged Loner");
    act(&mut state, PAY);
    answer(&mut state, true);
    assert!(state.players[0].collection.is_empty());
    assert_eq!(state.available_mana(0), mana - 4);
}

#[test]
fn a_geistwood_genesis_is_paid_for_with_the_other_deathrites() {
    for pays in [[true, false], [false, true]] {
        let mut state = bureau(true);
        site(&mut state, 7, "The Geistwood");
        state.players[0].collection = vec![card("Ghoul")];
        state.players[1].collection = vec![card("Blink")];
        let mana = state.available_mana(0);
        die_together(&mut state, &["Those Who Linger", "Legion of Gall"]);
        for (name, pay) in ["Those Who Linger", "Legion of Gall"].into_iter().zip(pays) {
            assert_eq!(paying_for(&state), name);
            assert_eq!(state.players[0].collection.len(), 1, "nothing has resolved");
            act(&mut state, Action::ChoosePayment { pay });
        }
        act(&mut state, Action::ChoosePlayer { player: 1 });
        answer(&mut state, true);
        assert_eq!(state.players[0].collection.is_empty(), pays[0]);
        assert_eq!(state.players[1].banished.len(), usize::from(pays[1]));
        assert_eq!(state.available_mana(0), mana - 2);
    }
}

#[test]
fn end_of_turn_triggers_are_paid_for_before_the_first_resolves() {
    let mut state = bureau(true);
    for sq in [6, 7] { put(&mut state, "Regurgitator", 0, sq, SURFACE); }
    state.players[1].cemetery = vec![card("Bosk Troll"), card("Bosk Troll")].into();
    act(&mut state, Action::EndTurn);
    let first = *actions(&state).iter().find(|a| matches!(a, Action::OrderEndTrigger { .. })).expect("an order");
    act(&mut state, first);
    assert_eq!(paying_for(&state), "Regurgitator");
    act(&mut state, PAY);
    assert_eq!(state.players[1].banished.len(), 0, "nothing has resolved");
    act(&mut state, PAY);
    while state.active_player == 0 {
        let next = actions(&state)[0];
        act(&mut state, next);
    }
    assert_eq!(state.players[1].banished.len(), 2);
}

#[test]
fn a_start_of_turn_trigger_pays_for_the_bureau_that_stood_when_it_was_declared() {
    for pay in [true, false] {
        let mut state = realm();
        site(&mut state, 7, "Bureau of Occult Control");
        state.players[0].collection = vec![card("Horrible Hybrids")];
        let victim = put(&mut state, "Foot Soldier", 1, 1, SURFACE);
        cast(&mut state, "Monstermorphosis", None, Some(victim));
        aura(&mut state, "Year of the Blaze", 1 << 7);
        act(&mut state, Action::EndTurn);
        choose(&mut state, |a| matches!(a, Action::DrawChoice { .. }));
        act(&mut state, Action::EndTurn);
        choose(&mut state, |a| matches!(a, Action::OrderStartAuraTrigger { .. }));
        assert!(state.sites[7].is_some_and(|site| !site.is_rubble), "the Blaze waits for the declarations");
        assert_eq!(paying_for(&state), "Monstermorphosis");
        act(&mut state, Action::ChoosePayment { pay });
        assert!(state.sites[7].is_none_or(|site| site.is_rubble));
        let form = Action::ChooseCard { card: Some(card("Horrible Hybrids")) };
        assert_eq!(actions(&state).contains(&form), pay);
    }
}

// Legion of Gall: "Look at a collection and banish three cards from it." The Bureau's FAQ: "You may
// choose not to pay the (2) and resolve the rest of the effect", so the look is free.

const STOP_LOOKING: Action = Action::ChooseFoundCard { card: None };

#[test]
fn legion_of_gall_still_looks_when_the_bureau_is_not_paid() {
    for mana in [7, 6] {
        let mut state = bureau(true);
        state.players[1].collection = vec![card("Blink"), card("Zap!")];
        set_mana(&mut state, mana);
        summon(&mut state, "Legion of Gall", 7, SURFACE);
        if mana == 7 { act(&mut state, Action::ChoosePayment { pay: false }); }
        assert_eq!(actions(&state), [0, 1].map(|player| Action::ChoosePlayer { player }));
        act(&mut state, Action::ChoosePlayer { player: 1 });
        assert_eq!(actions(&state), [STOP_LOOKING]);
        act(&mut state, STOP_LOOKING);
        assert!(!state.has_pending_response());
        assert_eq!(state.players[1].collection, [card("Blink"), card("Zap!")]);
        assert!(state.players[1].banished.is_empty());
        assert_eq!(state.available_mana(0), mana - 5);
    }
}

#[test]
fn only_legion_of_galls_controller_sees_the_collection_it_looks_at() {
    use sorcery_engine::ecs::observation::observe_for_policy;
    use sorcery_engine::session::Session;
    let view = |state: &GameState, seat| observe_for_policy(state, seat, &StaticScriptRegistry::build());
    let looking = |owner: u8, names: [&str; 2]| {
        let mut state = bureau(true);
        state.players[usize::from(owner)].collection = names.map(card).to_vec();
        summon(&mut state, "Legion of Gall", 7, SURFACE);
        act(&mut state, Action::ChoosePayment { pay: false });
        assert!(view(&state, Player::P0).looked_collection.is_none(), "no collection is chosen yet");
        act(&mut state, Action::ChoosePlayer { player: owner });
        state
    };
    for owner in [0, 1] {
        let mut state = looking(owner, ["Blink", "Zap!"]);
        let own = view(&state, Player::P0);
        let seen = own.looked_collection.as_ref().expect("a look");
        assert_eq!((seen.source, u8::from(seen.owner)), (card("Legion of Gall"), owner));
        assert_eq!(seen.cards, [card("Blink"), card("Zap!")]);
        assert_eq!(own.visible_choices, [STOP_LOOKING]);
        let other = view(&state, Player::P1);
        assert!(other.looked_collection.is_none() && other.visible_choices.is_empty());
        let session = Session::from_study_state(state.clone());
        assert_eq!(session.decision(Player::P0).unwrap().observation(), &own);
        assert!(session.decision(Player::P1).is_none());
        // Different cards in the collection change nothing that a spectator, or a player who doesn't own it, sees.
        let changed = looking(owner, ["Lash", "Firebolts"]);
        assert_eq!(session.observe_spectator(), Session::from_study_state(changed.clone()).observe_spectator());
        if owner == 0 { assert_eq!(other, view(&changed, Player::P1)); }
        act(&mut state, STOP_LOOKING);
        assert!(view(&state, Player::P0).looked_collection.is_none(), "the look is over");
    }
}

#[cfg(feature = "serde")]
#[test]
fn a_replay_restores_legion_of_galls_look() {
    use sorcery_engine::session::{Choice, GameConfig, Replay, Session};
    use sorcery_engine::cards::{CardType, Rarity};
    let times = |name: &str, copies| vec![card(name); copies];
    // Four copies of each Ordinary fills a legal deck.
    let filler = |kind: CardType, count: usize| sorcery_engine::generated_cards::CARDS.iter()
        .filter(move |c| !c.is_token && c.card_type == kind && c.rarity == Rarity::Ordinary && c.name != "Spire")
        .flat_map(|c| [CardId(c.id); 4]).take(count).collect::<Vec<_>>();
    let deck = DeckSpec {
        avatar: card("Sorcerer"),
        atlas: [times("Bureau of Occult Control", 2), times("Spire", 4), times("Mountain Peaks", 3),
            times("Lighthouse", 3), times("Windmill", 3), filler(CardType::Site, 15)].concat(),
        spellbook: [times("Legion of Gall", 2), filler(CardType::Magic, 58)].concat(),
        collection: vec![card("King Krakalak"), card("Estranged Loner")],
    };
    let mut game = Session::recording(GameConfig::new([deck.clone(), deck]).seed(3), "look").unwrap();
    let looking = |game: &Session| [Player::P0, Player::P1].into_iter()
        .find(|&seat| game.observe(seat).looked_collection.is_some());
    for _ in 0..600 {
        if looking(&game).is_some() { break; }
        let seat = game.pending_players().next().unwrap();
        let decision = game.decision(seat).unwrap();
        let view = decision.observation();
        let sites = view.sites.iter().flatten().filter(|site| site.controller == seat).count();
        let wants = |a: &Action| match *a {
            Action::KeepHand | Action::ChoosePayment { pay: false } | Action::ChoosePlayer { .. } => 0,
            Action::CastMinion { hand_idx, .. } if view.hand[usize::from(hand_idx)] == card("Legion of Gall") => 1,
            Action::AvatarPlaySite { .. } => 2,
            Action::DrawChoice { deck } if (deck == DeckChoice::Atlas) == (sites < 9) => 3,
            Action::EndTurn => 4,
            _ => 5,
        };
        let choices = &view.visible_choices;
        let pick = (0..choices.len()).min_by_key(|&index| wants(&choices[index])).unwrap();
        game.submit(seat, &decision, Choice::Visible(pick)).unwrap();
    }
    let seat = looking(&game).expect("a Legion of Gall looked at a collection");
    let stored = serde_json::to_value(game.replay().unwrap()).unwrap();
    let mut restored = serde_json::from_value::<Replay>(stored).unwrap().restore("look").unwrap();
    for viewer in [Player::P0, Player::P1] { assert_eq!(restored.observe(viewer), game.observe(viewer)); }
    for game in [&mut game, &mut restored] {
        let decision = game.decision(seat).unwrap();
        game.submit(seat, &decision, Choice::Visible(0)).unwrap();
        assert!(looking(game).is_none());
    }
    assert_eq!(format!("{:?}", restored.state()), format!("{:?}", game.state()));
}

/// Two Ghouls that can't die while Damion is near survive lethal damage with just the damage it dealt.
#[test]
fn lethal_damage_leaves_a_saved_minion_with_the_damage_it_was_dealt() {
    // FAQ, Young Master Damion 4e005d98.
    for warded in [false, true] {
        let mut state = realm();
        state.players[0].collection = vec![card("Ghoul"); 2];
        let damion = summon(&mut state, "Young Master Damion", 6, SURFACE);
        unit_mut(&mut state, damion).ward = warded;
        let ghouls: Vec<u16> = state.units.iter().filter(|unit| unit.card == card("Ghoul")).map(|unit| unit.id).collect();
        assert_eq!(ghouls.len(), 2);
        cast(&mut state, "Poison Nova", None, None);
        assert_eq!(alive(&state, damion), warded);
        for &ghoul in &ghouls {
            assert!(alive(&state, ghoul));
            assert_eq!(unit(&state, ghoul).damage, 1);
        }
        // Nothing lethal is left over once Damion is gone.
        settle(&mut state);
        assert!(ghouls.iter().all(|&ghoul| alive(&state, ghoul)));
    }
}

/// Blaze of Glory: "It doesn't die until it's done", and then lethal damage still kills it.
#[test]
fn a_blaze_of_glory_ally_dies_of_lethal_damage_after_its_fights() {
    let mut state = realm();
    let ally = put(&mut state, "Ten-tonne Slug", 0, 7, SURFACE);
    let deadly = put(&mut state, "Foot Soldier", 1, 7, SURFACE);
    unit_mut(&mut state, deadly).extra_keywords.0 |= Keywords::LETHAL;
    let other = put(&mut state, "Foot Soldier", 1, 8, SURFACE);
    state.players[0].hand = vec![card("Blaze of Glory")];
    choose(&mut state, |action| matches!(action, Action::CastMagic { .. }));
    choose(&mut state, |action| *action == Action::ChooseUnit { unit_id: ally });
    choose(&mut state, |action| *action == Action::ChooseTarget { target_id: Some(deadly) });
    assert!(!alive(&state, other), "the Slug fought on");
    assert!(!alive(&state, ally));
}

/// "Immediately heals from damage that doesn't kill it." Lethal damage kills.
#[test]
fn seirawan_hydra_does_not_heal_lethal_damage() {
    let mut state = realm();
    let hydra = put(&mut state, "Seirawan Hydra", 1, 6, SURFACE);
    cast(&mut state, "Poison Nova", None, None);
    assert!(!alive(&state, hydra));
}

/// FAQ, Stitched Abomination 6e430e14: "including taking Lethal damage, all of its parts are killed".
#[test]
fn lethal_damage_kills_every_part_of_a_stitched_abomination() {
    let mut state = realm();
    state.players[0].cemetery.extend(["Amazon Warriors", "Brown Bears", "Ghoul"].map(card));
    let host = summon(&mut state, "Stitched Abomination", 6, SURFACE);
    for _ in 0..3 { act(&mut state, Action::Stitch { unit_id: host, card: Some((0, 0)) }); }
    assert_eq!(state.unit_attack(&unit(&state, host)), 12);
    cast(&mut state, "Poison Nova", None, None);
    assert!(!state.has_pending_response() && state.unit_index(host).is_none());
}

/// Every way a Mammoth at `sq` can split its strike between two defenders, as
/// (share of the first, life its site's controller loses).
fn stampede(site_controller: u8, second: &str) -> Vec<(i16, i16)> {
    let mut state = realm();
    state.sites[7].as_mut().unwrap().controller = site_controller;
    let mammoth = put(&mut state, "Stomping Mammoth", 0, 7, SURFACE);
    let small = put(&mut state, "Foot Soldier", 1, 7, SURFACE);
    let other = put(&mut state, second, 1, 7, SURFACE);
    let life = |state: &GameState| state.avatar_of(site_controller).unwrap().life;
    let before = life(&state);
    act(&mut state, Action::AttackUnit { attacker_id: mammoth, target_id: small });
    let units = Picks::from([other]);
    act(&mut state, Action::Defend { units });
    let shares = |state: &GameState| -> Vec<Action> {
        actions(state).into_iter().filter(|action| matches!(action, Action::AllocateDamage { .. })).collect()
    };
    while shares(&state).is_empty() {
        choose(&mut state, |action| matches!(action,
            Action::Defend { units: Picks::NONE } | Action::PassDefenseResponses | Action::StayInFight { stay: true }));
    }
    shares(&state).into_iter().map(|share| {
        let Action::AllocateDamage { amount, .. } = share else { unreachable!() };
        let mut state = state.clone();
        act(&mut state, share);
        while let Some(&share) = shares(&state).last() { act(&mut state, share); }
        (amount, before - life(&state))
    }).collect()
}

/// FAQ, Stomping Mammoth 462115c5: assign damage "to each defending minion until they would die.
/// Then, any remaining damage is dealt to the Mammoth's site." b68c25c0: even if that site is yours.
#[test]
fn stomping_mammoth_kills_every_defender_before_its_site_takes_damage() {
    for controller in [0, 1] {
        // 1 and 3 use up all 4 damage, so the site never takes any.
        let split = stampede(controller, "Ghoul");
        assert!(!split.is_empty() && split.iter().all(|&(_, lost)| lost == 0), "{split:?}");
        let split = stampede(controller, "Foot Soldier");
        assert!(!split.is_empty() && split.iter().all(|&(_, lost)| lost == 2), "{split:?}");
    }
}

/// "Any strictly positive amount" of Lethal damage kills a minion (rulebook), so the rest is excess.
#[test]
fn a_lethal_mammoth_needs_one_damage_for_a_minion_and_its_site_takes_the_rest() {
    let lost = |lethal: bool| {
        let mut state = realm();
        state.sites[7].as_mut().unwrap().controller = 1;
        let mammoth = put(&mut state, "Stomping Mammoth", 0, 7, SURFACE);
        if lethal { unit_mut(&mut state, mammoth).extra_keywords.0 |= Keywords::LETHAL; }
        let target_id = put(&mut state, "Ghoul", 1, 7, SURFACE);
        let before = state.avatar_of(1).unwrap().life;
        act(&mut state, Action::AttackUnit { attacker_id: mammoth, target_id });
        while state.has_pending_response() { choose(&mut state, |action| matches!(action, Action::Defend { units: Picks::NONE })); }
        before - state.avatar_of(1).unwrap().life
    };
    assert_eq!([false, true].map(lost), [1, 3]);
}

/// FAQ, The Geistwood ygoDG8fb7HS97qCW69iEn5: "Since the destruction is simultaneous (e.g. Roots of
/// Ygdrassil), all Deathrites will resolve before cards are moved to the cemetery."
#[test]
fn a_minion_destroyed_together_with_a_site_or_artifact_still_gets_its_deathrite() {
    let armageddon: fn(&mut GameState) = |state| cast(state, "Armageddon", None, None);
    let roots: fn(&mut GameState) = |state| {
        site(state, 4, "Roots of Yggdrasil");
        let ally = put(state, "Foot Soldier", 0, 4, SURFACE);
        cast(state, "Raze", None, Some(ally));
    };
    let scorched: fn(&mut GameState) = |state| {
        state.players[0].hand = vec![card("Scorched Earth")];
        choose(state, |action| matches!(action, Action::CastMagic { .. }));
        act(state, Action::ChooseSquare { sq: Some(6) });
        act(state, Action::ChooseSquare { sq: None });
    };
    let asmodeus: fn(&mut GameState) = |state| {
        let source_id = put(state, "Asmodeus", 0, 6, SURFACE);
        act(state, Action::ActivateAbility { source_id, ability: Activation::BreakStealth });
    };
    for (name, destroy) in [("Armageddon", armageddon), ("Roots", roots), ("Scorched Earth", scorched), ("Asmodeus", asmodeus)] {
        let mut state = realm();
        site(&mut state, 6, "The Geistwood");
        let wizard = put(&mut state, "Apprentice Wizard", 0, 6, SURFACE);
        let library = state.players[0].spellbook.len();
        destroy(&mut state);
        assert!(!alive(&state, wizard) && state.sites[6].unwrap().is_rubble, "{name}");
        assert_eq!(state.players[0].spellbook.len(), library - 1, "{name}: the Wizard's Genesis draws as it dies");

        // An Evil minion dies beside Purgatory, and a minion beside a carried Bleeding Skull.
        let mut state = realm();
        site(&mut state, 6, "Purgatory");
        put(&mut state, "Ghoul", 1, 6, SURFACE);
        let bearer = put(&mut state, "Foot Soldier", 0, 6, SURFACE);
        artifact(&mut state, "Bleeding Skull", 6, SURFACE, Some(bearer));
        let before = state.avatar_of(1).unwrap().life;
        destroy(&mut state);
        assert!(state.artifacts.is_empty() && state.sites[6].unwrap().is_rubble, "{name}");
        // Purgatory takes 1 for the Ghoul. The Skull takes 1 for each of the minions.
        while state.has_pending_response() {
            let next = actions(&state)[0];
            act(&mut state, next);
        }
        assert_eq!(before - state.avatar_of(1).unwrap().life, 3, "{name}");
    }
    // These Auras destroy the site and its minions as their controller's turn starts.
    for name in ["Castle's Ablaze!", "Year of the Blaze", "Rite of Eruption"] {
        let hand = |here: &str| {
            let mut state = realm();
            site(&mut state, 6, here);
            let wizard = put(&mut state, "Apprentice Wizard", 0, 6, SURFACE);
            // Rite of Eruption deals its damage first.
            unit_mut(&mut state, wizard).power_mod = 10;
            aura(&mut state, name, 1 << 6);
            for player in [1, 0] {
                act(&mut state, Action::EndTurn);
                while state.active_player != player || state.phase != Phase::Main {
                    let next = actions(&state)[0];
                    act(&mut state, next);
                }
            }
            assert!(!alive(&state, wizard) && state.sites[6].unwrap().is_rubble, "{name}");
            state.players[0].hand.len()
        };
        assert_eq!(hand("The Geistwood"), hand("Valley") + 1, "{name}");
    }
}

/// A giant on squares 7, 8, 12 and 13 attacks a minion at 7, which evades to `to`. Does it survive?
fn evades_a_giant(name: &str, hand: &[&str], to: u8) -> bool {
    let mut state = realm();
    // Dodge Roll needs two Streams.
    for sq in [7, 9, 15] { state.sites[sq].as_mut().unwrap().controller = 1; }
    let giant = put(&mut state, "Mountain Giant", 0, 7, SURFACE);
    let target = put(&mut state, name, 1, 7, SURFACE);
    assert_eq!(occupied_squares(&unit(&state, giant)), 1 << 7 | 1 << 8 | 1 << 12 | 1 << 13);
    state.players[1].hand = hand.iter().map(|name| card(name)).collect();
    choose(&mut state, |action| matches!(action,
        Action::AttackUnit { target_id, .. } | Action::AttackUnitAt { target_id, .. } if *target_id == target));
    let evade = Action::Evade { dest: Some(Loc { sq: to, region: SURFACE }) };
    while !actions(&state).contains(&evade) { choose(&mut state, |action| matches!(action, Action::CastResponse { .. })); }
    act(&mut state, evade);
    while state.has_pending_response() {
        choose(&mut state, |action| matches!(action, Action::Defend { units: Picks::NONE } | Action::PassDefenseResponses));
    }
    alive(&state, target)
}

/// FAQ, Wills-o'-the-Wisp eXfZjLHocReFQIApZdIFEK: "they must teleport to a location that the attacker doesn't occupy."
#[test]
fn an_oversized_attacker_follows_a_target_that_stays_within_its_squares() {
    for (name, hand) in [("Wills-o'-the-Wisp", &[][..]), ("Foot Soldier", &["Dodge Roll"][..])] {
        assert!(!evades_a_giant(name, hand, 8), "{name} is still attacked");
        assert!(evades_a_giant(name, hand, 6), "{name} got away");
    }
}
