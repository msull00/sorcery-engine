//! Abilities that a unit has from another card. Vivien the Enchantress has those of every Avatar and Spellcaster in the
//! realm, and a Pallid Bust or a mask gives those of one card. Whoever has an ability uses it as its own.
#[path = "card_faqs/support.rs"]
#[allow(dead_code, unused_imports)]
mod support;
use support::*;

use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities, minion_types};
use sorcery_engine::cards::CardType;
use sorcery_engine::engine::PullApartSource;
use sorcery_engine::generated_cards::CARD_COUNT;
use std::collections::BTreeSet;

const VIVIEN: &str = "Vivien the Enchantress";

// --- Every card ---

/// Something for every ability to work on: sites of each element, a void, Rubble, a full hand, cemetery and collection,
/// and minions of both players at and around square 7.
fn busy_realm() -> GameState {
    let mut state = realm_for("Spellslinger", "Spellslinger");
    void(&mut state, &[8]);
    site(&mut state, 6, 0, "Rubble");
    state.sites[6].as_mut().unwrap().is_rubble = true;
    site(&mut state, 5, 0, "Stream");
    site(&mut state, 7, 0, "Stream");
    let (me, enemy) = (avatar(&state, 0), avatar(&state, 1));
    unit_mut(&mut state, me).sq = 7;
    unit_mut(&mut state, enemy).sq = 19;
    let cards = |names: &[&str]| names.iter().map(|name| card(name)).collect::<Vec<_>>();
    state.players[0].hand = cards(&[
        "Firebolts", "Molten Maar", "Flame Strike", "Foot Soldier", "Hellhounds", "Brother Knight", "Gargantula", "Spire", "Pond",
    ]);
    state.players[0].cemetery = cards(&["Firebolts", "Firebolts", "Zap!", "Foot Soldier", "Brother Knight", "Skeleton", "Hellhounds"]).into();
    state.players[0].collection = cards(&["Geomancer"]);
    for (name, player, sq) in [("Bosk Troll", 1, 12), ("Hellhounds", 1, 17), ("Foot Soldier", 0, 7), ("Foot Soldier", 1, 7), ("Hellhounds", 0, 11)] {
        put(&mut state, name, player, at(sq, Surface));
    }
    let fresh = put(&mut state, "Bosk Troll", 0, at(2, Surface));
    unit_mut(&mut state, fresh).entered_turn = state.turn;
    state
}

/// What an ability of `host` does, without who uses it. An Avatar's own actions don't say whose they are.
fn ability(state: &GameState, host: u16, action: &Action) -> Option<String> {
    let used = |ability: Activation| Some(format!("{ability:?}"));
    match *action {
        Action::ActivateAbility { source_id, ability } | Action::ActivateGranted { source_id, ability, .. } if source_id == host => used(ability),
        Action::CopyFromCemetery { source_id } if source_id == host => Some("copy from the cemetery".to_owned()),
        Action::SummonEvil { source_id, hand_idx, dest } if source_id == host => Some(format!("summon {hand_idx} at {dest:?}")),
        _ if avatar(state, 0) != host => None,
        Action::AvatarDrawSite | Action::AvatarPlaySite { .. } | Action::PlayCollectionSite { .. }
        | Action::PlaySiteCopy { hand_idx: Some(_), .. }
        | Action::PullApart { source: PullApartSource::Site { hand_idx: Some(_), .. }, .. } => used(Activation::PlayOrDrawSite),
        Action::AvatarPlayAtlasSite { sq } => used(Activation::PlayAtlas { sq, copy_from: None }),
        Action::FloodAndTeleport { sq } => used(Activation::FloodAndTeleport { sq }),
        Action::PullApart { source: PullApartSource::Avatar, sq, direction } => used(Activation::PullApart { sq, direction }),
        _ => None,
    }
}

/// What the unit can use, and whether it taps for it.
fn uses(state: &GameState, host: u16) -> BTreeSet<(String, bool)> {
    offers(state, 0).into_iter().filter_map(|action| {
        let name = ability(state, host, &action)?;
        let mut after = state.clone();
        act(&mut after, 0, action);
        let taps = after.unit_index(host).is_none_or(|index| after.units[index].tapped);
        Some((name, taps))
    }).collect()
}

fn printed_spellcaster(id: CardId) -> bool {
    id.def().card_type == CardType::Minion && id.def().keywords.has(Keywords::SPELLCASTER)
}

#[test]
fn vivien_can_use_every_ability_that_an_avatar_or_a_spellcaster_has() {
    let base = busy_realm();
    let mut covered = 0;
    for id in (0..CARD_COUNT as u16).map(CardId) {
        let (name, is_avatar) = (id.def().name, id.def().card_type == CardType::Avatar);
        if !is_avatar && !printed_spellcaster(id) || name == VIVIEN { continue; }
        let mut own = base.clone();
        let host = if is_avatar { avatar(&own, 0) } else { put(&mut own, name, 0, at(7, Surface)) };
        unit_mut(&mut own, host).card = id;
        unit_mut(&mut own, host).power_mod = 20;
        let printed = uses(&own, host);

        let mut theirs = base.clone();
        let vivien = put(&mut theirs, VIVIEN, 0, at(7, Surface));
        unit_mut(&mut theirs, vivien).power_mod = 20;
        if is_avatar {
            let enemy = avatar(&theirs, 1);
            unit_mut(&mut theirs, enemy).card = id;
        } else {
            put(&mut theirs, name, 1, at(18, Surface));
        }
        let borrowed = uses(&theirs, vivien);
        // An ability with more than one use here, such as an Avatar's sites, opens a choice, so the tap is the same.
        let missing: Vec<_> = printed.difference(&borrowed).collect();
        assert!(missing.is_empty(), "{name}: {missing:?}\nVivien: {borrowed:?}");
        covered += usize::from(printed.iter().any(|(ability, _)| ability != "PlayOrDrawSite"));
    }
    assert!(covered >= 19, "only {covered} cards had an ability to use");
}

#[test]
fn any_minion_can_use_every_ability_of_a_minion_that_it_has() {
    let mut base = busy_realm();
    let host = put(&mut base, "Foot Soldier", 0, at(7, Surface));
    unit_mut(&mut base, host).power_mod = 20;
    let mut covered = 0;
    for id in (0..CARD_COUNT as u16).map(CardId).filter(|id| id.def().card_type == CardType::Minion) {
        let mut own = base.clone();
        unit_mut(&mut own, host).card = id;
        let mut given = base.clone();
        grant_abilities(&mut given, host, id, GrantDuration::ThisTurn);
        let printed = uses(&own, host);
        let borrowed = uses(&given, host);
        let missing: Vec<_> = printed.difference(&borrowed).collect();
        assert!(missing.is_empty(), "{}: {missing:?}\nwith the ability: {borrowed:?}", id.def().name);
        covered += usize::from(!printed.is_empty());
    }
    assert!(covered >= 30, "only {covered} cards had an ability to use");
}

// --- What changes when Vivien uses an Avatar's ability ---

/// Player 0's Vivien is at square 7, their Avatar is at square 2 and the enemy Avatar has the ability.
fn vivien_against(name: &str) -> (GameState, u16) {
    let mut state = realm_for("Sorcerer", name);
    let vivien = put(&mut state, VIVIEN, 0, at(7, Surface));
    (state, vivien)
}

/// Every ability that the unit can use now.
fn abilities(state: &GameState, host: u16) -> Vec<Activation> {
    offers(state, 0).into_iter().filter_map(|action| match action {
        Action::ActivateAbility { source_id, ability } if source_id == host => Some(ability),
        _ => None,
    }).collect()
}

fn use_ability(state: &mut GameState, host: u16, ability: Activation) {
    act(state, 0, Action::activate(host, ability));
}

/// The squares that the ability can take to `sq` or `target_sq`.
fn squares(state: &GameState, host: u16) -> Vec<u8> {
    abilities(state, host).into_iter().filter_map(|ability| match ability {
        Activation::PlayAtlas { sq, .. } | Activation::FloodAndTeleport { sq } => Some(sq),
        Activation::Printed { target_sq, target_unit: None, .. } => target_sq,
        _ => None,
    }).collect()
}

fn tapped(state: &GameState, id: u16) -> bool {
    unit(state, id).tapped
}

#[test]
fn vivien_curses_an_avatar_and_is_the_one_that_taps() {
    let (mut state, vivien) = vivien_against("Witch");
    let (me, enemy) = (avatar(&state, 0), avatar(&state, 1));
    let curses = |state: &GameState| abilities(state, vivien).into_iter()
        .filter(|ability| matches!(ability, Activation::ApplyPenalty { .. })).collect::<Vec<_>>();
    let targets: BTreeSet<_> = curses(&state).iter().map(|curse| match curse {
        Activation::ApplyPenalty { target_id, .. } => *target_id,
        _ => unreachable!(),
    }).collect();
    assert_eq!(targets, BTreeSet::from([me, enemy]));
    let curse = curses(&state).into_iter().find(|curse| matches!(curse, Activation::ApplyPenalty { target_id, .. } if *target_id == enemy)).unwrap();
    use_ability(&mut state, vivien, curse);
    assert!(tapped(&state, vivien) && !tapped(&state, me));
    assert!(curses(&state).is_empty());
}

/// Persecutor: "Once on your turn, Persecutor may step toward the closest Evil, or brand an enemy so your cards treat them
/// as Evil this turn."
#[test]
fn vivien_and_her_persecutor_each_brand_an_enemy_in_the_same_turn() {
    let mut state = realm_for("Persecutor", "Sorcerer");
    let (me, vivien) = (avatar(&state, 0), put(&mut state, VIVIEN, 0, at(5, Surface)));
    let imp = put(&mut state, "Vile Imp", 1, at(15, Surface));
    let enemies = ["Bosk Troll", "Foot Soldier"].map(|name| put(&mut state, name, 1, at(14, Surface)));
    assert_eq!(unit(&state, imp).sq, 15);
    assert_eq!(squares(&state, vivien), [10], "she steps toward the Evil closest to her");
    let brand = |id| Activation::Printed { slot: 0, target_sq: None, target_unit: Some(id) };
    for (host, enemy) in [(me, enemies[0]), (vivien, enemies[1])] {
        use_ability(&mut state, host, brand(enemy));
        assert!(!abilities(&state, host).iter().any(|ability| matches!(ability,
            Activation::Printed { target_sq: Some(_), .. } | Activation::Printed { target_unit: Some(_), .. })), "once each turn");
    }
    for enemy in enemies { assert!(state.treats_as_evil(unit(&state, enemy), 0)); }
    pass_turn(&mut state);
    for enemy in enemies { assert!(!state.treats_as_evil(unit(&state, enemy), 0)); }
    pass_turn(&mut state);
    assert!(abilities(&state, vivien).contains(&brand(enemies[0])));
    use_ability(&mut state, vivien, Activation::Printed { slot: 0, target_sq: Some(10), target_unit: None });
    assert_eq!((unit(&state, vivien).sq, unit(&state, me).sq), (10, 2));
}

/// Pathfinder: "Tap → If able, play the topmost site of your atlas to an adjacent location and move there."
#[test]
fn vivien_finds_a_path_from_where_she_is() {
    let (mut state, vivien) = vivien_against("Pathfinder");
    void(&mut state, &[1, 8]);
    assert_eq!(squares(&state, vivien), [8], "next to her, not to her Avatar");
    use_ability(&mut state, vivien, Activation::PlayAtlas { sq: 8, copy_from: None });
    assert_eq!(state.sites[8].unwrap().card, card("Valley"));
    assert_eq!((unit(&state, vivien).sq, tapped(&state, vivien)), (8, true));
    let me = avatar(&state, 0);
    assert_eq!((unit(&state, me).sq, tapped(&state, me)), (2, false));

    let (mut state, vivien) = vivien_against("Pathfinder");
    let top = *state.players[0].atlas.last().unwrap();
    use_ability(&mut state, vivien, Activation::RevealAtlas);
    let seen = sorcery_engine::ecs::observation::observe(&state, 1.try_into().unwrap(), &StaticScriptRegistry::build());
    assert_eq!((seen.players[0].revealed_atlas_top, tapped(&state, vivien)), (Some(top), true), "no room next to her");
}

/// Geomancer: "Tap → Play or draw a site. If you played an earth site, fill a void adjacent to you with Rubble. // Tap →
/// Replace an adjacent Rubble with the topmost site of your atlas." In the first ability "you" is the player's Avatar.
#[test]
fn vivien_makes_rubble_next_to_her_avatar_and_replaces_rubble_next_to_herself() {
    let (mut state, vivien) = vivien_against("Geomancer");
    for sq in [1, 12] {
        site(&mut state, sq, 0, "Rubble");
        state.sites[usize::from(sq)].as_mut().unwrap().is_rubble = true;
    }
    assert_eq!(squares(&state, vivien), [12]);
    use_ability(&mut state, vivien, Activation::PlayAtlas { sq: 12, copy_from: None });
    assert_eq!(state.sites[12].unwrap().card, card("Valley"));
    assert_eq!((unit(&state, vivien).sq, tapped(&state, vivien)), (7, true), "only a Pathfinder moves there");

    for (name, rubble) in [("Valley", true), ("Spire", false)] {
        let (mut state, vivien) = vivien_against("Geomancer");
        void(&mut state, &[3, 8, 13]);
        hold(&mut state, 0, name);
        act(&mut state, 0, Action::ActivateGranted { source_id: vivien, card: card("Geomancer"), ability: Activation::PlayOrDrawSite });
        act(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 13 });
        assert!(!state.has_pending_response());
        let is_rubble = |sq: usize| state.sites[sq].is_some_and(|site| site.is_rubble);
        assert_eq!((is_rubble(3), is_rubble(8)), (rubble, false), "{name}");
        assert!(tapped(&state, vivien) && !tapped(&state, avatar(&state, 0)));
    }
}

/// Avatar of Air: "Once on your turn, if you occupy an Air site, you may fly a unit atop it to a nearby site."
#[test]
fn vivien_flies_a_unit_from_the_air_site_that_her_avatar_occupies() {
    let (mut state, vivien) = vivien_against("Avatar of Air");
    let me = avatar(&state, 0);
    let flights = |state: &GameState| abilities(state, vivien).into_iter().filter(|ability| matches!(ability,
        Activation::Printed { target_sq: Some(_), target_unit: Some(_), .. })).collect::<Vec<_>>();
    assert!(flights(&state).is_empty(), "she stands on a Spire, but her Avatar doesn't");
    unit_mut(&mut state, me).sq = 3;
    unit_mut(&mut state, vivien).sq = 9;
    let soldier = put(&mut state, "Foot Soldier", 1, at(3, Surface));
    let moved: BTreeSet<_> = flights(&state).iter().map(|flight| match flight {
        Activation::Printed { target_unit, .. } => target_unit.unwrap(),
        _ => unreachable!(),
    }).collect();
    assert_eq!(moved, BTreeSet::from([me, soldier]));
    use_ability(&mut state, vivien, Activation::Printed { slot: 0, target_sq: Some(8), target_unit: Some(soldier) });
    assert_eq!((unit(&state, soldier).sq, tapped(&state, vivien)), (8, false));
    assert!(flights(&state).is_empty(), "once each turn");
}

/// Avatar of Water FAQ: "your body of water" is the one that your Avatar occupies.
#[test]
fn vivien_floods_a_site_beside_her_avatars_body_of_water_and_the_avatar_teleports() {
    let (mut state, vivien) = vivien_against("Avatar of Water");
    let me = avatar(&state, 0);
    unit_mut(&mut state, vivien).sq = 9;
    assert!(squares(&state, vivien).is_empty(), "her own Pond doesn't count");
    unit_mut(&mut state, me).sq = 5;
    let mut around = squares(&state, vivien);
    around.sort_unstable();
    around.dedup();
    assert_eq!(around, [0, 5, 6, 10]);
    let mut stays = state.clone();
    use_ability(&mut stays, vivien, Activation::Printed { slot: 0, target_sq: Some(10), target_unit: None });
    use_ability(&mut state, vivien, Activation::FloodAndTeleport { sq: 10 });
    for (state, sq) in [(&state, 10), (&stays, 5)] {
        assert!(state.sites[10].unwrap().standing_wave_at[0].is_some());
        assert_eq!((unit(state, me).sq, tapped(state, me)), (sq, false));
        assert_eq!((unit(state, vivien).sq, tapped(state, vivien)), (9, true));
    }
}

#[test]
fn vivien_shapes_a_wave_that_taps_the_minions_there() {
    let (mut state, vivien) = vivien_against("Waveshaper");
    let me = avatar(&state, 0);
    unit_mut(&mut state, me).sq = 5;
    let soldier = put(&mut state, "Foot Soldier", 1, at(10, Surface));
    use_ability(&mut state, vivien, Activation::Printed { slot: 0, target_sq: Some(10), target_unit: None });
    assert!(tapped(&state, vivien) && tapped(&state, soldier) && !tapped(&state, me));
}

/// Lavamancer: "(3) → Pull apart a partial row or column". It isn't a tap ability, so a minion can use it at once.
#[test]
fn vivien_pulls_the_realm_apart_as_she_enters_and_cannot_tap() {
    let (mut state, vivien) = vivien_against("Lavamancer");
    void(&mut state, &[9]);
    for sq in [1, 3] { site(&mut state, sq, 0, "Molten Maar"); }
    unit_mut(&mut state, vivien).entered_turn = state.turn;
    let mana = state.available_mana(0);
    let pulls = abilities(&state, vivien);
    assert!(!pulls.is_empty() && pulls.iter().all(|ability| matches!(ability, Activation::PullApart { .. })), "{pulls:?}");
    use_ability(&mut state, vivien, pulls[0]);
    assert_eq!(state.available_mana(0), mana - 3);
    assert!(!tapped(&state, vivien));
    assert!(state.sites.iter().flatten().any(|site| site.is_rubble));
}

/// Archimago: "Banish three magic spells in your cemetery → Cast a copy of one of them."
#[test]
fn vivien_banishes_three_spells_for_a_copy_only_while_she_has_the_ability() {
    let (mut state, vivien) = vivien_against("Archimago");
    state.players[0].cemetery = vec![card("Zap!"); 3].into();
    act(&mut state, 0, Action::CopyFromCemetery { source_id: vivien });
    let offering = |index| Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) };
    act(&mut state, 0, offering(2));
    act(&mut state, 0, offering(1));
    let mut silenced = state.clone();
    unit_mut(&mut silenced, vivien).silenced = true;
    let paid = apply_action_with::<false, _>(&mut silenced, 0, offering(0), &StaticScriptRegistry::build(), &mut vec![]);
    assert!(paid.is_err() && silenced.players[0].banished.is_empty());
    act(&mut state, 0, offering(0));
    assert_eq!(state.players[0].banished.as_slice(), [card("Zap!"); 3]);
    assert!(state.magic_copies(0).is_some());
}

/// Imposter: "(3) → Banish an Avatar from your collection to mask yourself." You are the player, and the player's body is
/// the Avatar.
#[test]
fn vivien_puts_a_mask_on_her_avatar() {
    let (mut state, vivien) = vivien_against("Imposter");
    state.players[0].collection = vec![card("Sparkmage")];
    let mana = state.available_mana(0);
    use_ability(&mut state, vivien, Activation::BanishForAbilities { index: 0 });
    assert_eq!((state.available_mana(0), state.players[0].banished.as_slice()), (mana - 3, &[card("Sparkmage")][..]));
    let has = |id| sorcery_engine::abilities_layer::has_source(&state, unit(&state, id), card("Sparkmage"));
    assert!(has(avatar(&state, 0)) && !has(vivien));
}

/// Imposter FAQ: "You don't get to pick a Unique Dragon as Dragonlord." Nor does Vivien, whose own Avatar picked one.
#[test]
fn vivien_has_no_dragon_of_her_own() {
    let mut state = realm_for("Dragonlord", "Sorcerer");
    assert!(sorcery_engine::catalog::borrowed_abilities::set_aside_dragon(&mut state, 0, card("Ignis Rex")));
    let vivien = put(&mut state, VIVIEN, 0, at(7, Surface));
    assert!(abilities(&state, avatar(&state, 0)).contains(&Activation::BorrowSetAside));
    assert!(!abilities(&state, vivien).contains(&Activation::BorrowSetAside));
}

/// Realm-Eater: "Tap → Play, draw, or digest a site. Destroys sites it successfully attacks, then becomes immobile until it
/// digests."
#[test]
fn vivien_eats_a_site_and_is_immobile_until_she_digests_it() {
    let (mut state, vivien) = vivien_against("Realm-Eater");
    unit_mut(&mut state, vivien).sq = 15;
    let walks = |state: &GameState| offers(state, 0).iter().any(|action| matches!(action, Action::MoveUnit { unit_id, .. } if *unit_id == vivien));
    assert!(walks(&state) && !abilities(&state, vivien).contains(&Activation::DigestSite));
    act(&mut state, 0, Action::AttackSite { attacker_id: vivien, sq: 15 });
    assert!(state.sites[15].unwrap().is_rubble);
    for _ in 0..2 { pass_turn(&mut state); }
    assert!(!walks(&state));
    use_ability(&mut state, vivien, Activation::DigestSite);
    assert!(tapped(&state, vivien));
    for _ in 0..2 { pass_turn(&mut state); }
    assert!(walks(&state) && !abilities(&state, vivien).contains(&Activation::DigestSite));
}

/// Bladedancer: "After her first attack each turn, Bladedancer may take a step. When she does, she may attack a unit there."
#[test]
fn vivien_dances_on_after_her_first_attack() {
    let (mut state, vivien) = vivien_against("Bladedancer");
    unit_mut(&mut state, vivien).power_mod = 5;
    let [first, second] = [7, 8].map(|sq| put(&mut state, "Foot Soldier", 1, at(sq, Surface)));
    let settle = |state: &mut GameState| while offers(state, 1).contains(&Action::Defend { units: Picks::NONE }) {
        act(state, 1, Action::Defend { units: Picks::NONE });
    };
    act(&mut state, 0, Action::AttackUnit { attacker_id: vivien, target_id: first });
    settle(&mut state);
    assert!(!alive(&state, first));
    act_on(&mut state, 0, |action| matches!(action, Action::MoveByPath { unit_id, path, .. }
        if *unit_id == vivien && path.destination() == Some(at(8, Surface))));
    act(&mut state, 0, Action::AttackUnit { attacker_id: vivien, target_id: second });
    settle(&mut state);
    assert!(!alive(&state, second) && !state.has_pending_response());
    assert_eq!(unit(&state, vivien).sq, 8);
}

// --- Costs and limits ---

#[test]
fn a_borrowed_tap_ability_needs_a_unit_that_can_pay_with_a_tap() {
    for name in ["Witch", "Pathfinder", "Geomancer", "Waveshaper", "Avatar of Water"] {
        let (mut state, vivien) = vivien_against(name);
        void(&mut state, &[8]);
        site(&mut state, 12, 0, "Rubble");
        state.sites[12].as_mut().unwrap().is_rubble = true;
        let me = avatar(&state, 0);
        unit_mut(&mut state, me).sq = 5;
        assert!(!abilities(&state, vivien).is_empty(), "{name}");
        type Change = fn(&mut Unit);
        for (case, change) in [
            ("tapped", (|vivien| vivien.tapped = true) as Change),
            ("silenced", |vivien| vivien.silenced = true),
            ("disabled", |vivien| vivien.disabled = true),
            ("entered this turn", |vivien| vivien.entered_turn = 5),
        ] {
            let mut state = state.clone();
            assert_eq!(state.turn, 5);
            change(unit_mut(&mut state, vivien));
            assert_eq!(abilities(&state, vivien), [], "{name}, {case}");
        }
    }
}

/// "Once on your turn" counts for each ability, not for the unit that has them.
#[test]
fn each_once_a_turn_ability_of_vivien_has_its_own_use() {
    let (mut state, vivien) = vivien_against("Sorcerer");
    let enemy = avatar(&state, 1);
    unit_mut(&mut state, enemy).card = card("Mephistopheles");
    put(&mut state, "Mover of Mountains", 1, at(18, Surface));
    for sq in [6, 8] { site(&mut state, sq, 0, "Spire"); }
    state.players[0].hand = vec![card("Hellhounds"); 2];
    let summons = |state: &GameState| offers(state, 0).into_iter().find(|action| matches!(action, Action::SummonEvil { source_id, .. } if *source_id == vivien));
    let swaps = |state: &GameState| abilities(state, vivien).into_iter().find(|ability| matches!(ability, Activation::SwapSites { .. }));
    for swap_first in [true, false] {
        let mut state = state.clone();
        for swap in [swap_first, !swap_first] {
            if swap {
                let ability = swaps(&state).expect("a swap");
                use_ability(&mut state, vivien, ability);
                assert_eq!(swaps(&state), None);
            } else {
                let action = summons(&state).expect("a summoning");
                act(&mut state, 0, action);
                assert_eq!(summons(&state), None);
            }
        }
        for _ in 0..2 { pass_turn(&mut state); }
        assert!(swaps(&state).is_some() && summons(&state).is_some(), "again on the next turn");
    }
}

// --- Abilities that say "you" ---

/// "You" and "your" are the player whose unit has the ability, so an enemy Avatar's passive ability works for Vivien's
/// player too, until she is silenced.
#[test]
fn vivien_gives_her_player_what_an_enemy_avatar_gives_its_own() {
    let silenced = |mut state: GameState, vivien: u16, silence: bool| {
        unit_mut(&mut state, vivien).silenced = silence;
        state
    };
    for silence in [false, true] {
        // Templar: "The first Knight, Sir, or Dame you cast each turn costs (1) less."
        let (state, vivien) = vivien_against("Templar");
        let mut state = silenced(state, vivien, silence);
        let paid = [0; 2].map(|_| {
            let before = state.available_mana(0);
            cast_minion(&mut state, "White Knight", at(3, Surface));
            before - state.available_mana(0)
        });
        assert_eq!(paid, if silence { [5, 5] } else { [4, 5] }, "silenced: {silence}");

        // Corruptor: "Your Beasts are Monsters, your Mortals are Undead, and your Angels are Demons."
        let (state, vivien) = vivien_against("Corruptor");
        let mut state = silenced(state, vivien, silence);
        let soldier = put(&mut state, "Foot Soldier", 0, at(3, Surface));
        let skeleton = put(&mut state, "Skeleton", 0, at(3, Surface));
        let undead = minion_types(&state, unit(&state, skeleton));
        assert_eq!(minion_types(&state, unit(&state, soldier)) & undead == undead, !silence, "silenced: {silence}");

        // Interrogator: "Whenever an ally strikes an enemy Avatar, draw a spell unless they pay 3 life."
        let (state, vivien) = vivien_against("Interrogator");
        let mut state = silenced(state, vivien, silence);
        let soldier = put(&mut state, "Foot Soldier", 0, at(17, Surface));
        let enemy = avatar(&state, 1);
        act(&mut state, 0, Action::AttackUnit { attacker_id: soldier, target_id: enemy });
        assert_eq!(offers(&state, 1).contains(&Action::ChoosePayment { pay: false }), !silence, "silenced: {silence}");
    }
}

/// Älvalinne Dryads: "Älvalinne Dryads provide (1)."
#[test]
fn a_unit_provides_the_mana_of_a_card_whose_abilities_it_has() {
    let mut state = realm();
    let soldier = put(&mut state, "Foot Soldier", 0, at(7, Surface));
    let before = state.available_mana(0);
    grant_abilities(&mut state, soldier, card("Älvalinne Dryads"), GrantDuration::ThisTurn);
    assert_eq!(state.available_mana(0), before + 1);
    unit_mut(&mut state, soldier).silenced = true;
    assert_eq!(state.available_mana(0), before);
}

// --- Abilities that read the same as actions ---

/// The card that each way to use this ability names, in the order they are offered. None is the plain action.
fn named(state: &GameState, host: u16, ability: Activation) -> Vec<Option<CardId>> {
    offers(state, 0).into_iter().filter_map(|action| match action {
        Action::ActivateAbility { source_id, ability: offered } if (source_id, offered) == (host, ability) => Some(None),
        Action::ActivateGranted { source_id, card, ability: offered } if (source_id, offered) == (host, ability) => Some(Some(card)),
        _ => None,
    }).collect()
}

/// Avatar of Water and Waveshaper both tap to flood a site. Only Waveshaper taps the minions there, and only it reaches
/// diagonally.
#[test]
fn vivien_picks_the_avatar_whose_flood_she_uses() {
    let (mut state, vivien) = vivien_against("Waveshaper");
    let me = avatar(&state, 0);
    unit_mut(&mut state, me).card = card("Avatar of Water");
    unit_mut(&mut state, me).sq = 5;
    let soldier = put(&mut state, "Foot Soldier", 1, at(10, Surface));
    let flood = |sq| Activation::Printed { slot: 0, target_sq: Some(sq), target_unit: None };
    let both = [card("Avatar of Water"), card("Waveshaper")];
    let offered = named(&state, vivien, flood(10));
    assert_eq!((offered.len(), both.iter().all(|&source| offered.contains(&Some(source)))), (2, true), "{offered:?}");
    assert_eq!(named(&state, vivien, flood(11)), [None], "only Waveshaper's reaches there");
    for (source, taps) in both.into_iter().zip([false, true]) {
        let mut state = state.clone();
        act(&mut state, 0, Action::ActivateGranted { source_id: vivien, card: source, ability: flood(10) });
        assert_eq!((tapped(&state, vivien), tapped(&state, soldier)), (true, taps), "{}", source.def().name);
    }
    let plain = apply_action_with::<false, _>(
        &mut state.clone(), 0, Action::activate(vivien, flood(10)), &StaticScriptRegistry::build(), &mut vec![],
    );
    assert!(plain.is_err(), "the plain action doesn't say which");
    let other = Action::ActivateGranted { source_id: vivien, card: card("Sparkmage"), ability: flood(10) };
    assert!(apply_action_with::<false, _>(&mut state, 0, other, &StaticScriptRegistry::build(), &mut vec![]).is_err());
}

/// Her own ability stays the plain action, and the borrowed one names its card.
#[test]
fn a_minion_keeps_its_own_ability_beside_a_borrowed_one_with_the_same_choice() {
    let mut state = realm_for("Sorcerer", "Sorcerer");
    let overseer = put(&mut state, "Cranky Overseer", 0, at(7, Surface));
    put(&mut state, "Foot Soldier", 0, at(8, Surface));
    let own = abilities(&state, overseer);
    assert!(!own.is_empty());
    grant_abilities(&mut state, overseer, card("Doctor Demetrius"), GrantDuration::ThisTurn);
    let mut doctor = realm_for("Sorcerer", "Sorcerer");
    let demetrius = put(&mut doctor, "Doctor Demetrius", 0, at(7, Surface));
    put(&mut doctor, "Foot Soldier", 0, at(8, Surface));
    assert_eq!(demetrius, overseer);
    for ability in abilities(&doctor, demetrius) {
        let expected = if own.contains(&ability) { vec![None, Some(card("Doctor Demetrius"))] } else { vec![None] };
        assert_eq!(named(&state, overseer, ability), expected, "{ability:?}");
    }
}

/// Most Avatars play or draw a site in the same way, so Vivien has one such action. Geomancer's also makes Rubble.
#[test]
fn vivien_picks_a_site_ability_only_if_they_differ() {
    for (enemy, expected) in [("Sorcerer", vec![None]), ("Sparkmage", vec![None]), ("Geomancer", vec![Some("Geomancer"), Some("Sorcerer")])] {
        let (state, vivien) = vivien_against(enemy);
        let mut cards = named(&state, vivien, Activation::PlayOrDrawSite).into_iter()
            .map(|card| card.map(|card| card.def().name)).collect::<Vec<_>>();
        cards.sort_unstable();
        assert_eq!(cards, expected, "{enemy}");
    }
}

#[test]
fn vivien_can_swap_once_for_each_mover_of_mountains() {
    let (mut state, vivien) = vivien_against("Sorcerer");
    for sq in [17, 18] {
        put(&mut state, "Mover of Mountains", 1, at(sq, Surface));
    }
    for sq in [6, 8] {
        site(&mut state, sq, 0, "Spire");
    }
    let swap = |state: &GameState| {
        abilities(state, vivien)
            .into_iter()
            .find(|ability| matches!(ability, Activation::SwapSites { .. }))
    };
    for _ in 0..2 {
        let ability = swap(&state).expect("one swap per Mover");
        use_ability(&mut state, vivien, ability);
    }
    assert_eq!(swap(&state), None);
}

#[test]
fn vivien_can_swap_with_a_pallid_bust_and_a_mover_in_the_realm() {
    for arrival in [1, 2] {
        let (mut state, vivien) = vivien_against("Sorcerer");
        for sq in [6, 8] {
            site(&mut state, sq, 0, "Spire");
        }
        state.players[0].hand.push(card("The Pallid Bust"));
        state.players[0].cemetery.push(card("Mover of Mountains"));
        act(
            &mut state,
            0,
            Action::CastCarriedArtifact {
                hand_idx: 0,
                unit_id: vivien,
            },
        );
        act(
            &mut state,
            0,
            Action::ChooseCemeteryCard {
                card: Some(CemeteryCard { owner: 0, index: 0 }),
            },
        );
        let swap = Activation::SwapSites {
            first: 6,
            second: 8,
        };
        for activation in 1..=2 {
            if activation == arrival {
                put(&mut state, "Mover of Mountains", 1, at(17, Surface));
            }
            use_ability(&mut state, vivien, swap);
            assert!(!state.has_pending_response());
        }
        assert!(!abilities(&state, vivien).contains(&swap));
    }
}

#[test]
fn vivien_pays_for_each_necromancer_summon_separately() {
    let mut state = realm_for("Necromancer", "Necromancer");
    let vivien = put(&mut state, VIVIEN, 0, at(7, Surface));
    let summon = |state: &GameState| {
        abilities(state, vivien)
            .into_iter()
            .find(|ability| matches!(ability, Activation::Printed { .. }))
    };
    let mana = state.available_mana(0);
    for count in 1..=2 {
        let ability = summon(&state).expect("one summon per Necromancer");
        use_ability(&mut state, vivien, ability);
        assert_eq!(state.available_mana(0), mana - count);
        assert_eq!(
            state
                .units
                .iter()
                .filter(|u| u.card == card("Skeleton") && u.sq == 7)
                .count(),
            usize::from(count)
        );
        assert!(!state.has_pending_response());
    }
    assert_eq!(summon(&state), None);
}

#[test]
fn vivien_keeps_only_the_unspent_movers_swap() {
    let (mut state, vivien) = vivien_against("Sorcerer");
    let first = put(&mut state, "Mover of Mountains", 1, at(17, Surface));
    let second = put(&mut state, "Mover of Mountains", 1, at(18, Surface));
    for sq in [6, 8] {
        site(&mut state, sq, 0, "Spire");
    }
    let swap = Activation::SwapSites {
        first: 6,
        second: 8,
    };
    use_ability(&mut state, vivien, swap);
    for leaving in [first, second] {
        let mut trial = state.clone();
        sorcery_engine::effects::banish_minion(&mut trial, leaving, false);
        if leaving == first {
            use_ability(&mut trial, vivien, swap);
        }
        assert!(!abilities(&trial, vivien).contains(&swap));
    }
}

#[test]
fn kairos_restores_one_spent_swap_and_both_reset_next_turn() {
    let (mut state, vivien) = vivien_against("Sorcerer");
    for sq in [17, 18] {
        put(&mut state, "Mover of Mountains", 1, at(sq, Surface));
    }
    for sq in [6, 8] {
        site(&mut state, sq, 0, "Spire");
    }
    let swap = Activation::SwapSites {
        first: 6,
        second: 8,
    };
    use_ability(&mut state, vivien, swap);
    cast_minion(&mut state, "Kairos the Archivist", at(12, Surface));
    use_ability(&mut state, vivien, swap);
    assert!(!abilities(&state, vivien).contains(&swap));
    cast_magic(&mut state, "Lightning Bolt", Some(12), None);
    use_ability(&mut state, vivien, swap);
    assert!(!abilities(&state, vivien).contains(&swap));

    pass_turn(&mut state);
    pass_turn(&mut state);
    for _ in 0..2 {
        use_ability(&mut state, vivien, swap);
    }
    assert!(!abilities(&state, vivien).contains(&swap));
}
