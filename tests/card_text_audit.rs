//! Cards whose handlers once departed from their printed text. Each case plays
//! the card where the departure showed.
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::geometry::occupied_squares;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, Activation, DeckChoice, DeckSpec, WardBearer, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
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
        choose(&mut state, |a| *a == Action::Defend { units: 0 });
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
        assert_eq!(bearers.map(|id| (unit(&state, id).sq, unit(&state, id).stealth)), [(7, true), (7, false)]);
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

#[test]
fn the_oldest_barricade_prevents_damage_whatever_the_storage_order() {
    for reversed in [false, true] {
        let mut state = realm();
        let troll = put(&mut state, "Cave Trolls", 1, 7, SURFACE);
        let barricades = [(); 2].map(|()| artifact(&mut state, "Makeshift Barricade", 7, SURFACE, None));
        for id in barricades { state.artifacts.iter_mut().find(|a| a.id == id).unwrap().controller = 1; }
        if reversed { state.artifacts.as_mut_slice().swap(0, 1); }
        sorcery_engine::effects::deal_damage_to_unit_id(&mut state, troll, 3);
        assert_eq!(unit(&state, troll).damage, 0);
        let left: Vec<u16> = state.artifacts.iter().map(|a| a.id).collect();
        assert_eq!(left, [barricades[1]]);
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
