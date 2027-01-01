use sorcery_engine::session::Player;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};

use sorcery_engine::effects::{TraceHit, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, slot) in state.sites.iter_mut().enumerate() {
        *slot = Some(Site::played(card("Fertile Earth"), 0, sq as u8));
    }
    state.gain_mana(0, 20);
    state
}

fn minion(state: &mut GameState, name: &str, player: u8, at: Loc) -> u16 {
    let id = summon_token_at(state, name, player, at.sq, at.region).unwrap();
    let index = state.unit_index(id).unwrap();
    state.units[index].entered_turn = 1;
    id
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

#[track_caller]
fn act(state: &mut GameState, registry: &StaticScriptRegistry, action: Action) -> Vec<TraceHit> {
    assert!(
        expand_actions_with(state, 0, registry).contains(&action),
        "missing {action:?}"
    );
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, 0, action, registry, &mut trace).unwrap();
    trace
}

fn artifact(s: &mut GameState, name: &str, bearer: u16) -> u16 {
    let id = s.next_id;
    s.next_id += 1;
    let sq = unit(s, bearer).sq;
    s.artifacts.push(sorcery_engine::state::Artifact {
        id,
        card: card(name),
        owner: 0,
        controller: 0,
        sq,
        region: Region::Surface,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    id
}
fn air(s: &mut GameState) {
    for sq in 14..17 {
        s.sites[sq] = Some(Site::played(card("Windmill"), 0, sq as u8))
    }
}
fn play(s: &mut GameState, r: &StaticScriptRegistry, name: &str, sq: u8) {
    let hand_idx = s.players[0].hand.len() as u8;
    s.players[0].hand.push(card(name));
    act(
        s,
        r,
        Action::CastMinion {
            hand_idx,
            sq,
            region: Region::Surface,
        },
    );
}
#[test]
fn book_raises_one_physical_enemy_card_and_banishes_it_on_death() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let caster_id = s.players[0].avatar_unit_id;
    let artifact_id = artifact(&mut s, "Book of the Dead", caster_id);
    let c = card("Field Laborers");
    s.players[1].cemetery.extend([c, c]);
    let a = Action::CastSpell {
        caster_id,
        source: CastSource::Document {
            artifact_id,
            owner: 1,
            index: 0,
        },
        target: CastTarget::minion(surface(6)),
    };
    act(&mut s, &r, a);
    assert!(!expand_actions_with(&s, 0, &r).contains(&a));
    let u = *s.units.iter().find(|u| u.card == c).unwrap();
    assert_eq!((u.controller, u.owner), (0, 1));
    let ordinary = minion(&mut s, "Field Laborers", 0, surface(4));
    assert_ne!(unit(&s, ordinary).minion_types(), u.minion_types());
    sorcery_engine::effects::kill_unit_id(&mut s, u.id);
    sorcery_engine::engine::check_state_based_with::<false, _>(&mut s, &r, &mut vec![]);
    assert_eq!(s.players[1].cemetery.len(), 1);
    assert!(s.players[1].banished.contains(&c));
}
#[test]
fn malleus_rechecks_bearer_and_spellcaster_target() {
    let mut s = realm();
    air(&mut s);
    let r = StaticScriptRegistry::build();
    let caster_id = minion(&mut s, "Field Laborers", 0, surface(6));
    let artifact_id = artifact(&mut s, "The Malleus Maleficarum", caster_id);
    let enemy = s.players[1].avatar_unit_id;
    let other = minion(&mut s, "Field Laborers", 1, surface(6));
    s.players[0].collection.push(card("Zap!"));
    let cast = |id| Action::CastSpell {
        caster_id,
        source: CastSource::Document {
            artifact_id,
            owner: 0,
            index: 0,
        },
        target: CastTarget::Magic {
            target_sq: Some(if id == enemy { 17 } else { 6 }),
            target_unit: Some(id),
        },
    };
    assert!(!expand_actions_with(&s, 0, &r).contains(&cast(other)));
    let mut stale = s.clone();
    stale.artifacts[0].carried_by = None;
    assert!(apply_action_with::<false, _>(&mut stale, 0, cast(enemy), &r, &mut vec![]).is_err());
    act(&mut s, &r, cast(enemy));
    assert!(s.players[0].collection.is_empty());
}

// The Malleus Maleficarum: "cast a magic from your collection that targets an enemy Spellcaster, or their location or
// site". An Omphalos and a River of Flame are Spellcasters (Dream-Quest FAQ dadbf02c-ff9f-4d39-9b16-9a32a4da010c), and a
// spell targets only if it uses that word (Blasted Oak FAQ FWsVZ4rxgHCtjTP73mTsBS), which Unravel doesn't.
#[test]
fn malleus_aims_only_targeting_spells_and_also_at_a_spellcaster_that_is_not_a_unit() {
    let r = StaticScriptRegistry::build();
    for controller in [0, 1] {
        let mut s = realm();
        air(&mut s);
        s.gain_mana(0, 20);
        let caster_id = minion(&mut s, "Field Laborers", 0, surface(6));
        artifact(&mut s, "The Malleus Maleficarum", caster_id);
        sorcery_engine::effects::conjure_artifact_for(&mut s, "Torrid Omphalos", controller, 7, Region::Surface, None);
        let omphalos = s.artifacts.last().unwrap().id;
        s.sites[2] = Some(Site::played(card("River of Flame"), controller, 2));
        s.players[0].hand.push(card("Valley"));
        let aimed = |s: &mut GameState, name: &str| {
            s.players[0].collection = vec![card(name)].into();
            expand_actions_with(s, 0, &r).into_iter().filter_map(|a| match a {
                Action::CastSpell { source: CastSource::Document { .. }, target: CastTarget::Magic { target_sq, target_unit }, .. } =>
                    Some((target_unit, target_sq)),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let enemy = controller == 1;
        assert_eq!(aimed(&mut s, "Shatter").iter().any(|t| t.0 == Some(omphalos)), enemy);
        for sq in [2, 7] {
            assert_eq!(aimed(&mut s, "Craterize").contains(&(None, Some(sq))), enemy, "{sq}");
        }
        assert!(!aimed(&mut s, "Craterize").contains(&(None, Some(8))));
        assert!(aimed(&mut s, "Unravel").is_empty());
    }
}
#[test]
fn jack_binds_a_mortal_and_keeps_stealth() {
    let mut s = realm();
    air(&mut s);
    let r = StaticScriptRegistry::build();
    let victim = minion(&mut s, "Field Laborers", 1, surface(6));
    let caster_id = s.players[0].avatar_unit_id;
    let mut ordinary = s.clone();
    play(&mut ordinary, &r, "Jack the Ripper", 6);
    assert!(ordinary.unit_index(victim).is_some());
    s.players[0].hand.push(card("Jack the Ripper"));
    act(
        &mut s,
        &r,
        Action::CastSpell {
            caster_id,
            source: CastSource::Hand(0),
            target: CastTarget::AtMortal {
                victim,
                at: surface(6),
            },
        },
    );
    assert!(s.unit_index(victim).is_none());
    let jack = s
        .units
        .iter()
        .find(|u| u.card == card("Jack the Ripper"))
        .unwrap();
    assert!(s.unit_keywords(jack).has(Keywords::STEALTH));
}
#[test]
fn squirrel_hides_only_nearby_carryable_artifacts() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let u = minion(&mut s, "Field Laborers", 1, surface(7));
    let far = minion(&mut s, "Field Laborers", 1, surface(19));
    let artifact_id = artifact(&mut s, "Book of the Dead", u);
    artifact(&mut s, "Book of the Dead", far);
    play(&mut s, &r, "Frisky Red Squirrel", 6);
    assert_eq!(
        expand_actions_with(&s, 0, &r),
        vec![Action::HideArtifact { artifact_id }]
    );
    act(&mut s, &r, Action::HideArtifact { artifact_id });
    let item = s.artifacts[0];
    assert_eq!(
        (item.sq, item.region, item.carried_by),
        (6, Region::Underground, None)
    );
}
#[test]
fn lacuna_has_both_printed_movement_keywords() {
    let mut s = realm();
    let id = minion(&mut s, "Lacuna Entity", 0, surface(6));
    let i = s.unit_index(id).unwrap();
    for flag in [Keywords::SUBMERGE, Keywords::VOIDWALK] {
        s.units[i].silenced = false;
        assert!(s.unit_keywords(&s.units[i]).has(flag));
        s.units[i].silenced = true;
        assert!(!s.unit_keywords(&s.units[i]).has(flag));
    }
}
#[test]
fn tower_merges_draws_and_offers_the_physical_spell() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let id = minion(&mut s, "Field Laborers", 0, surface(6));
    s.sites[6] = Some(Site::played(card("The Base of Babel"), 0, 6));
    s.players[0].hand.push(card("The Apex of Babel"));
    let c = card("Field Laborers");
    s.players[0].spellbook.push(c);
    let mana = s.source_mana(0);
    let th = s.thresholds_of(0);
    assert!(
        !expand_actions_with(&s, 0, &r).contains(&Action::AvatarPlaySite { hand_idx: 0, sq: 7 })
    );
    act(&mut s, &r, Action::AvatarPlaySite { hand_idx: 0, sq: 6 });
    assert_eq!(s.sites[6].unwrap().name(), "The Tower of Babel");
    assert_eq!(unit(&s, id).sq, 6);
    assert_eq!(s.source_mana(0), mana + 1);
    assert_eq!(s.thresholds_of(0).earth, th.earth);
    assert_eq!(s.thresholds_of(0).air, th.air + 1);
    assert!(s.players[0].hand.contains(&c));
    let a = expand_actions_with(&s, 0, &r)
        .into_iter()
        .find(|a| matches!(a,Action::CastFree{card,..} if *card==c))
        .unwrap();
    act(&mut s, &r, a);
    assert!(!s.players[0].hand.contains(&c));
}
#[test]
fn chants_taps_sick_ally_and_bottoms_the_remainder() {
    let mut s = realm();
    air(&mut s);
    let r = StaticScriptRegistry::build();
    let caster_id = s.players[0].avatar_unit_id;
    let sq = unit(&s, caster_id).sq;
    let unit_id = summon_token_at(&mut s, "Field Laborers", 0, sq, Region::Surface).unwrap();
    s.players[0].hand.push(card("Dhol Chants"));
    let c = card("Field Laborers");
    let other = card("Zap!");
    s.players[0].spellbook.extend([other, c]);
    act(
        &mut s,
        &r,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
    for id in [unit_id, caster_id] {
        act(&mut s, &r, Action::TapForReveal { unit_id: id });
    }
    act(&mut s, &r, Action::FinishSelection);
    let a = expand_actions_with(&s, 0, &r)
        .into_iter()
        .find(|a| matches!(a,Action::CastFree{card,..} if *card==c))
        .unwrap();
    act(&mut s, &r, a);
    act(&mut s, &r, Action::BottomRevealed { card: other });
    assert_eq!(s.players[0].spellbook.as_slice(), &[other]);
    assert!(unit(&s, unit_id).tapped);
}
#[test]
fn inquisition_opponent_can_summon_after_reveal_once() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    for sq in 10..13 {
        s.sites[sq] = Some(Site::played(card("Red Desert"), 0, sq as u8))
    }
    s.sites[19] = Some(Site::played(card("Fertile Earth"), 1, 19));
    let c = card("The Inquisition");
    s.players[1].hand.push(c);
    s.players[0].hand.push(card("Field Laborers"));
    play(&mut s, &r, "The Inquisition", 6);
    act(&mut s, &r, Action::FinishSelection);
    let a = Action::SummonRevealed { card: card("The Inquisition"), sq: 19, region: Region::Surface };
    assert!(expand_actions_with(&s, 1, &r).contains(&a));
    apply_action_with::<false, _>(&mut s, 1, a, &r, &mut vec![]).unwrap();
    apply_action_with::<false, _>(
        &mut s,
        1,
        Action::BanishRevealed { index: 0 },
        &r,
        &mut vec![],
    )
    .unwrap();
    assert!(s.players[0].banished.contains(&card("Field Laborers")));
    assert!(s.players[1].hand.is_empty());
}
/// Each is a trigger, so the non-active player decides first.
#[test]
fn doomsday_cult_shows_two_inquisitions_and_the_non_active_player_answers_first() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    for sq in 10..13 {
        s.sites[sq] = Some(Site::played(card("Red Desert"), 0, sq as u8))
    }
    for player in &mut s.players {
        player.spellbook.push(card("The Inquisition"));
    }
    play(&mut s, &r, "Doomsday Cult", 6);
    for player in [1, 0] {
        assert!(expand_actions_with(&s, 1 - player, &r).is_empty());
        let offered = expand_actions_with(&s, player, &r);
        assert!(offered.iter().any(|action| matches!(action, Action::SummonRevealed { .. })));
        apply_action_with::<false, _>(&mut s, player, Action::FinishSelection, &r, &mut vec![]).unwrap();
    }
}
/// Player 1 may summon The Inquisition from a hand player 0 has just seen.
fn revealed_inquisition(change: impl FnOnce(&mut GameState)) -> (GameState, StaticScriptRegistry, Vec<Loc>) {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    for sq in 10..13 {
        s.sites[sq] = Some(Site::played(card("Red Desert"), 0, sq as u8))
    }
    change(&mut s);
    s.players[1].hand.push(card("The Inquisition"));
    play(&mut s, &r, "The Inquisition", 6);
    act(&mut s, &r, Action::FinishSelection);
    let offered = expand_actions_with(&s, 1, &r)
        .into_iter()
        .filter_map(|action| match action {
            Action::SummonRevealed { sq, region, .. } => Some(Loc { sq, region }),
            _ => None,
        })
        .collect();
    (s, r, offered)
}
#[test]
fn inquisition_may_be_summoned_to_any_location_in_any_region() {
    let (mut s, r, offered) = revealed_inquisition(|s| {
        s.sites[19] = Some(Site::played(card("Fertile Earth"), 1, 19));
        let mut rubble = Site::played(card("Fertile Earth"), 1, 7);
        rubble.is_rubble = true;
        s.sites[7] = Some(rubble);
        s.sites[8] = None;
    });
    // An enemy site, its own site, Rubble, underground and the void.
    for at in [
        surface(6),
        surface(19),
        surface(7),
        Loc { sq: 6, region: Region::Underground },
        Loc { sq: 8, region: Region::Void },
    ] {
        assert!(offered.contains(&at), "missing {at:?}");
    }
    let inquisition = card("The Inquisition");
    let summon = Action::SummonRevealed { card: inquisition, sq: 5, region: Region::Surface };
    apply_action_with::<false, _>(&mut s, 1, summon, &r, &mut vec![]).unwrap();
    assert!(s.units.iter().any(|u| u.card == inquisition && u.controller == 1 && (u.sq, u.region) == (5, Region::Surface)));
}
#[test]
fn inquisition_needs_no_site_of_its_own() {
    let (_, _, offered) = revealed_inquisition(|_| {});
    assert!(offered.contains(&surface(19)));
}
#[test]
fn inquisition_omits_locations_that_forbid_summoning() {
    let (_, _, offered) = revealed_inquisition(|s| {
        s.sites[7] = Some(Site::played(card("No Man's Land"), 1, 7));
    });
    assert!(offered.contains(&surface(6)));
    assert!(!offered.contains(&surface(7)));
}
#[test]
fn golem_steps_on_either_turn_without_tapping() {
    for p in [0, 1] {
        let mut s = realm();
        let r = StaticScriptRegistry::build();
        let id = minion(&mut s, "Crave Golem", p, surface(5));
        minion(&mut s, "Field Laborers", 0, surface(8));
        act(&mut s, &r, Action::EndTurn);
        assert_eq!(unit(&s, id).sq, 6);
        assert!(!unit(&s, id).tapped);
    }
}
#[test]
fn apex_alone_does_not_draw() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    s.sites[7] = None;
    s.players[0].hand.push(card("The Apex of Babel"));
    s.players[0].spellbook.push(card("Zap!"));
    act(&mut s, &r, Action::AvatarPlaySite { hand_idx: 0, sq: 7 });
    assert_eq!(s.players[0].spellbook.len(), 1);
}
#[test]
fn golem_may_attack_an_ally_but_not_itself() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let id = minion(&mut s, "Crave Golem", 0, surface(6));
    let ally = minion(&mut s, "Field Laborers", 0, surface(7));
    act(&mut s, &r, Action::EndTurn);
    assert_eq!(unit(&s, id).sq, 7);
    assert!(!unit(&s, id).tapped);
    assert!(s.unit_index(ally).is_none() || s.has_pending_response());
}
#[test]
fn golem_controller_breaks_step_ties() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let id = minion(&mut s, "Crave Golem", 0, surface(6));
    minion(&mut s, "Field Laborers", 1, surface(12));
    act(&mut s, &r, Action::EndTurn);
    let a = Action::ChooseDestination { dest: surface(7) };
    assert!(
        expand_actions_with(&s, 0, &r)
            .contains(&Action::ChooseDestination { dest: surface(11) })
    );
    act(&mut s, &r, a);
    assert_eq!(unit(&s, id).sq, 7)
}
#[test]
fn chants_can_reveal_nothing_or_bottom_uncastable_cards() {
    for count in [0, 1] {
        let mut s = realm();
        let r = StaticScriptRegistry::build();
        air(&mut s);
        let caster_id = s.players[0].avatar_unit_id;
        s.players[0].hand.push(card("Dhol Chants"));
        let c = card("The Apex of Babel");
        s.players[0].spellbook.push(c);
        act(
            &mut s,
            &r,
            Action::CastMagic {
                hand_idx: 0,
                caster_id,
                target_sq: None,
                target_unit: None,
            },
        );
        if count == 1 {
            act(&mut s, &r, Action::TapForReveal { unit_id: caster_id });
        }
        act(&mut s, &r, Action::FinishSelection);
        if count == 1 {
            act(&mut s, &r, Action::FinishSelection);
            act(&mut s, &r, Action::BottomRevealed { card: c });
        }
        assert_eq!(s.players[0].spellbook.as_slice(), &[c]);
        assert!(!s.has_pending_response());
    }
}
#[test]
fn frog_forms_have_submerge() {
    for name in ["Frog (Blue)", "Frog (Green)", "Frog (Red)"] {
        let mut s = realm();
        let id = minion(&mut s, name, 0, surface(6));
        assert!(s.unit_keywords(unit(&s, id)).has(Keywords::SUBMERGE));
    }
}
#[test]
fn poachers_only_trigger_after_searching_the_opponents_book() {
    for owner in [0, 1] {
        let mut s = realm();
        let r = StaticScriptRegistry::build();
        for sq in 10..14 {
            s.sites[sq] = Some(Site::played(card("Stream"), 0, sq as u8))
        }
        s.sites[19] = Some(Site::played(card("Fertile Earth"), 1, 19));
        s.players[1].spellbook.push(card("The Inquisition"));
        play(&mut s, &r, "Kingswood Poachers", 6);
        let unit_id = s.units.last().unwrap().id;
        act(&mut s, &r, Action::OrderEntryKeyword { unit_id });
        let action = Action::SummonRevealed { card: card("The Inquisition"), sq: 19, region: Region::Surface };
        assert!(!expand_actions_with(&s, 1, &r).contains(&action));
        act(
            &mut s,
            &r,
            Action::ChoosePlayer { player: owner },
        );
        assert_eq!(expand_actions_with(&s, 1, &r).contains(&action), owner == 1);
    }
}
#[test]
fn free_magic_uses_one_physical_card_and_no_mana() {
    let mut s = realm();
    air(&mut s);
    let r = StaticScriptRegistry::build();
    let caster_id = s.players[0].avatar_unit_id;
    s.players[0].hand.push(card("Dhol Chants"));
    let c = card("Zap!");
    s.players[0].spellbook.push(c);
    act(
        &mut s,
        &r,
        Action::CastMagic {
            hand_idx: 0,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    );
    act(&mut s, &r, Action::TapForReveal { unit_id: caster_id });
    act(&mut s, &r, Action::FinishSelection);
    let spent = s.available_mana(0);
    let a = expand_actions_with(&s, 0, &r)
        .into_iter()
        .find(|a| matches!(a,Action::CastFree{card,..} if *card==c))
        .unwrap();
    assert_eq!(sorcery_engine::engine::offered_spell(&s, 0, a), Some(c));
    act(&mut s, &r, a);
    assert_eq!(s.available_mana(0), spent);
    assert_eq!(s.players[0].cemetery.iter().filter(|&&x| x == c).count(), 1);
}
#[test]
fn golem_cannot_hunt_airborne_or_stealthed_minions() {
    let mut s = realm();
    let r = StaticScriptRegistry::build();
    let id = minion(&mut s, "Crave Golem", 1, surface(6));
    minion(&mut s, "Jack the Ripper", 0, surface(7));
    minion(&mut s, "Plumed Pegasus", 0, surface(11));
    act(&mut s, &r, Action::EndTurn);
    assert_eq!(unit(&s, id).sq, 6);
}

#[test]
fn book_cannot_raise_a_card_from_a_protected_cemetery() {
    let mut s = realm();
    let caster_id = s.players[0].avatar_unit_id;
    let artifact_id = artifact(&mut s, "Book of the Dead", caster_id);
    let c = card("Field Laborers");
    s.players[1].cemetery.push(c);
    let cast = Action::CastSpell {
        caster_id,
        source: CastSource::Document { artifact_id, owner: 1, index: 0 },
        target: CastTarget::minion(surface(6)),
    };
    for sq in [16, 17, 18] {
        s.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    s.sites[19] = Some(Site::played(card("Wormelow Tump"), 1, 19));
    assert!(!s.actions(Player::P0).contains(&cast));
    assert!(s.apply(Player::P0, cast).is_err());
    assert_eq!(s.players[1].cemetery.as_slice(), [c]);
    s.sites[15] = Some(Site::played(card("Mismanaged Mortuary"), 1, 15));
    assert!(s.actions(Player::P0).contains(&cast));
    s.apply(Player::P0, cast).unwrap();
    assert!(s.players[1].cemetery.is_empty());
}

// Codex, Target and Simultaneous Triggers. Declare both targets before
// resolving either Genesis. The second target is no longer nearby.
#[test]
fn two_squirrels_cannot_hide_the_same_artifact_in_one_entry_batch() {
    let r = StaticScriptRegistry::build();
    for reverse in [false, true] {
        let mut state = realm();
        let mut summon = |name, sq| sorcery_engine::effects::summon_token(
            &mut state, card(name), 0, sq, Region::Surface,
        ).unwrap();
        let first = summon("Frisky Red Squirrel", 7);
        let second = summon("Frisky Red Squirrel", 12);
        let stag = summon("Sacred Stag", 11);
        let artifact_id = artifact(&mut state, "Merlin's Staff", stag);
        let slot = state.unit_index(stag).unwrap();
        state.units[slot].damage = 4;
        sorcery_engine::engine::check_state_based_with::<false, _>(&mut state, &r, &mut Vec::new());
        let ward = Action::ChooseWard { bearer: Some(sorcery_engine::engine::WardBearer::Site(11)) };
        act(&mut state, &r, ward);
        let chosen = if reverse { second } else { first };
        act(&mut state, &r, Action::OrderGenesis { unit_id: chosen });
        act(&mut state, &r, Action::HideArtifact { artifact_id });
        assert_eq!(state.artifacts[0].region, Region::Surface);
        act(&mut state, &r, Action::HideArtifact { artifact_id });
        assert!(!state.has_pending_response());
        assert_eq!(state.artifacts[0].sq, unit(&state, chosen).sq);
        assert_eq!(state.artifacts[0].region, Region::Underground);
        assert!(state.sites[11].unwrap().ward);
    }
}
