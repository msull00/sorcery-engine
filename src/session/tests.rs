use super::*;
use crate::{
    effects::summon_token_at,
    grid::Region,
    state::{Artifact, Site},
};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}
fn realm() -> Session {
    let deck = DeckSpec {
        avatar: card("Sorcerer"),
        atlas: vec![card("Valley"); 10],
        spellbook: vec![card("Bosk Troll"); 30],
        collection: vec![],
    };
    let mut game = Session::for_study(GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        seed: 17,
        first_player: Player::P0,
        format: GameFormat::Constructed,
        tournament: Default::default(),
    })
    .unwrap();
    let s = &mut game.state;
    s.phase = Phase::Main;
    s.turn = 3;
    for (sq, site) in s.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    s.players[0].hand.clear();
    game
}
#[test]
fn a_blind_reveal_is_bound_to_the_committed_source() {
    use crate::engine::Activation;

    let mut game = realm();
    let player = 0.try_into().unwrap();
    let avatar = game.state.avatar_of_mut(0).unwrap();
    avatar.card = card("Pathfinder");
    avatar.tapped = false;
    let source = avatar.id;
    let reveal = Action::activate(source, Activation::RevealAtlas);
    let before = game.decision(player).unwrap();
    let policy = observe_for_policy(&game.state, player, &*crate::RULES);
    assert!(!policy.visible_choices.contains(&reveal));
    assert_eq!(before.special_choices(), &[SpecialChoice::CommitAtlas { source }]);
    assert!(!before.observation().visible_choices.contains(&reveal));
    assert_eq!(game.unrepresented_actions(&before), Ok(vec![]));
    assert_eq!(game.check_projection(&before), Ok(()));
    game.submit(player, &before, Choice::Special(0)).unwrap();

    let after = game.decision(player).unwrap();
    assert_eq!(after.observation().visible_choices, [reveal]);
    assert_eq!(game.unrepresented_actions(&after), Ok(vec![]));
    assert_eq!(game.check_projection(&after), Ok(()));
    game.submit(player, &after, Choice::Visible(0)).unwrap();
    assert_eq!(game.state.players[0].revealed_atlas_top(), Some(card("Valley")));
}

#[test]
fn cargo_round_trips_by_live_id() {
    let mut game = realm();
    let p = 0.try_into().unwrap();
    for name in ["Bull Whip", "Flaming Sword"] {
        let id = game.state.alloc_id();
        game.state.artifacts.push(Artifact {
            facing: 0,
            id,
            card: card(name),
            owner: 1,
            controller: 1,
            sq: 2,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
        });
    }
    let ids = game
        .state
        .artifacts
        .iter()
        .map(|a| a.id)
        .collect::<Vec<_>>();
    for pickup in [true, false] {
        let d = game.decision(p).unwrap();
        assert_eq!(game.check_projection(&d), Ok(()));
        assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
        let i=d.special_choices().iter().position(|choice|matches!(choice,SpecialChoice::Cargo{pickup:take,artifacts,..} if *take==pickup && *artifacts==ids)).unwrap();
        game.submit(p, &d, Choice::Special(i)).unwrap();
        assert!(
            game.state
                .artifacts
                .iter()
                .all(|a| a.carried_by.is_some() == pickup)
        );
    }
}
#[test]
fn search_uses_identity_and_suspends_the_parent() {
    let p = 0.try_into().unwrap();
    let mut previous: Option<(Observation, Vec<SpecialChoice>)> = None;
    for index in [0, 5] {
        let mut game = realm();
        let s = &mut game.state;
        let name = "Adept Illusionist";
        s.players[0].spellbook[index] = crate::cards::CardRef(card(name).0, 77, 3);
        let id = summon_token_at(s, name, 0, 6, Region::Surface).unwrap();
        let slot = s.unit_index(id).unwrap();
        s.units[slot].entered_turn = 1;
        let d = game.decision(p).unwrap();
        assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
        let i = d
            .observation()
            .visible_choices
            .iter()
            .position(|a| matches!(a,Action::ActivateAbility{source_id,..} if *source_id==id))
            .unwrap();
        game.submit(p, &d, Choice::Visible(i)).unwrap();
        let d = game.decision(p).unwrap();
        assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
        let start = d.observation().visible_choices.iter().position(|a| *a == Action::SearchSpellbook).unwrap();
        assert!(d.special_choices().is_empty());
        assert!(!d.observation().visible_choices.iter().any(|a| matches!(a,
            Action::ChooseFoundCard { card: Some(crate::engine::SearchPick::Spellbook(_)) }
        )));
        game.submit(p, &d, Choice::Visible(start)).unwrap();
        let d = game.decision(p).unwrap();
        assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
        if let Some((view, choices)) = previous {
            assert_eq!(d.observation(), &view);
            assert_eq!(d.special_choices(), &choices[..]);
        }
        previous = Some((d.observation().clone(), d.special_choices().to_vec()));
        let i = d.observation().visible_choices.iter().position(|choice| {
            matches!(choice, Action::ChooseFoundCard {
                card: Some(crate::engine::SearchPick::Spellbook(crate::cards::CardRef(id, 0, 0)))
            } if *id == card(name).0)
        }).unwrap();
        game.submit(p, &d, Choice::Visible(i)).unwrap();
        assert!(
            game.decision(p)
                .unwrap()
                .observation()
                .visible_choices
                .iter()
                .any(|a| matches!(a, Action::ChooseDestination { .. }))
        );
    }
}

#[test]
fn stolen_cast_resolves_through_the_host() {
    use crate::catalog::pith_imp::StolenSpell;
    let mut game = realm();
    let s = &mut game.state;
    s.sites[4] = Some(Site::played(card("Spire"), 0, 4));
    let imp = summon_token_at(s, "Pith Imp", 0, 4, Region::Surface).unwrap();
    let slot = s.unit_index(imp).unwrap();
    s.units[slot].extra_keywords.0 |= crate::cards::Keywords::SPELLCASTER;
    let target = s.players[1].avatar_unit_id;
    s.pith_spells.push(StolenSpell {
        imp,
        owner: 1,
        card: card("Zap!"),
    });
    let p = 0.try_into().unwrap();
    let d = game.decision(p).unwrap();
    assert_eq!(game.unrepresented_actions(&d), Ok(vec![]));
    assert_eq!(d.stolen.len(), d.observation().stolen_choices.len());
    for (&action, &choice) in d.stolen.iter().zip(&d.observation().stolen_choices) {
        assert_eq!(
            crate::ecs::observation::resolve_stolen_cast(&game.state, p, choice, &*crate::RULES),
            Some(action)
        );
    }
    #[cfg(feature = "serde")]
    assert!(serde_json::to_value(&d).unwrap().get("stolen").is_none());
    let i=d.observation().stolen_choices.iter().position(|c|matches!(c.cast,crate::ecs::observation::StolenCast::Declared(crate::engine::CastTarget::Magic { target_unit: Some(t), .. }) if t==target)).unwrap();
    game.submit(p, &d, Choice::Stolen(i)).unwrap();
    assert!(game.state.pith_spells.is_empty());
}

#[test]
fn reed_cord_can_draw_while_the_parent_cast_is_suspended() {
    let mut game = realm();
    let s = &mut game.state;
    for (i, site) in s.sites.iter_mut().enumerate() {
        *site = Some(Site::played(
            card(["Valley", "Spire", "Arid Desert", "Stream"][i % 4]),
            0,
            i as u8,
        ));
    }
    s.sites[10] = None;
    s.players[0].hand = vec![card("Ghost Town"), card("Reed Cord Measurer")];
    let before = s.players[0].atlas.len();
    s.apply(
        Player::P0,
        Action::CastMinion {
            hand_idx: 1,
            sq: 6,
            region: Region::Surface,
        },
    )
    .unwrap();
    assert!(s.has_pending_response());
    let p = Player::try_from(0).unwrap();
    let request = game.decision(p).unwrap();
    assert_eq!(game.unrepresented_actions(&request), Ok(vec![]));
    let actions = &request.observation().visible_choices;
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::AvatarPlaySite { .. }))
    );
    let draw = actions
        .iter()
        .position(|a| *a == Action::AvatarDrawSite)
        .unwrap();
    game.submit(p, &request, Choice::Visible(draw)).unwrap();
    assert_eq!(game.state.players[0].atlas.len(), before - 1);
    assert!(!game.state.has_pending_response());
}

#[test]
fn rubble_follow_up_preserves_offer_order_and_expires_on_commit() {
    let mut game = realm();
    let viewer = 0.try_into().unwrap();
    let state = &mut game.state;
    state.sites.fill(None);
    let avatar = state.players[0].avatar_unit_id;
    state.site_follow_up = Some(crate::sites::play::SiteFollowUp::ChooseRubble { avatar });
    let offers = state.actions(Player::P0);
    assert!(offers.len() > 1);
    let request = game.decision(viewer).unwrap();
    assert_eq!(game.unrepresented_actions(&request), Ok(vec![]));
    assert_eq!(request.observation().visible_choices, offers);
    assert!(game.decision(1.try_into().unwrap()).is_none());
    assert_eq!(request.observation().choice_purpose, Some(crate::engine::ChoicePurpose::CreateSite));
    let Action::ChooseSquare { sq: Some(sq) } = offers[1] else { panic!("expected Rubble") };
    game.submit(viewer, &request, Choice::Visible(1)).unwrap();
    assert!(game.state.sites[usize::from(sq)].unwrap().is_rubble);
    assert!(game.state.site_follow_up.is_none());
    assert_eq!(game.submit(viewer, &request, Choice::Visible(0)), Err(SubmitError::Stale));
}

#[test]
fn audit_detects_partial_requests_and_rejects_foreign_decisions() {
    let game = realm();
    let viewer = Player::try_from(0).unwrap();
    let mut request = game.decision(viewer).unwrap();
    assert_eq!(game.unrepresented_actions(&request), Ok(vec![]));
    assert_eq!(game.check_projection(&request), Ok(()));
    request.view.visible_choices.reverse();
    let duplicate = request.view.visible_choices[0];
    request.view.visible_choices.push(duplicate);
    assert_eq!(game.check_projection(&request), Ok(()));
    request.view.visible_choices.pop();
    request.view.visible_choices.push(Action::KeepHand);
    assert_eq!(game.check_projection(&request), Err(ProjectionError::IllegalVisible));
    request.view.visible_choices.pop();
    request.view.visible_choices.reverse();
    let omitted = request.view.visible_choices.pop().unwrap();
    assert!(request.has_choices());
    assert_eq!(game.check_projection(&request), Err(ProjectionError::Incomplete { missing: 1 }));
    assert_eq!(game.unrepresented_actions(&request), Ok(vec![omitted]));
    let other = Session::from_study_state(game.state.clone());
    assert_eq!(other.unrepresented_actions(&request), Err(SubmitError::Stale));
    assert_eq!(other.check_projection(&request), Err(ProjectionError::Stale));
    request.view.visible_choices.clear();
    assert_eq!(game.check_projection(&request), Err(ProjectionError::NoChoices));
}

#[test]
fn generic_hand_targets_require_visibility_at_the_caster() {
    let mut game = realm();
    let s = &mut game.state;
    s.gain_mana(0, 30);
    for (sq, slot) in s.sites.iter_mut().enumerate() {
        let name = ["Pond", "Observatory", "Active Volcano", "Valley"][sq % 4];
        *slot = Some(Site::played(card(name), 0, sq as u8));
    }
    let caster_id = s.players[0].avatar_unit_id;
    let victim = summon_token_at(s, "Bosk Troll", 1, 5, Region::Surface).unwrap();
    s.players[0].hand.push(card("Undead Ambush"));
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(5),
        target_unit: Some(victim),
    };
    let viewer = 0.try_into().unwrap();
    let visible = |host: &Session| {
        host.decision(viewer).unwrap().observation().visible_choices.contains(&action)
    };
    assert!(visible(&game));
    let slot = game.state.unit_index(victim).unwrap();
    game.state.units[slot].stealth = true;
    assert!(!visible(&game));
}

#[test]
fn discard_cost_tracks_a_revealed_card_beyond_the_first_256_hand_slots() {
    use crate::engine::Activation;
    let mut game = realm();
    let s = &mut game.state;
    let source_id = summon_token_at(s, "Ignis Rex", 0, 6, Region::Surface).unwrap();
    let fire = card("Flame Strike");
    s.players[0].hand = vec![card("Valley"); 256];
    s.players[0].reveal_into_hand(fire);
    let owner = 0u8.try_into().unwrap();
    let opponent = 1u8.try_into().unwrap();
    let blast = |hand_idx| Action::ActivateAbility { source_id, ability: Activation::DiscardAt { hand_idx, sq: 7 } };
    for index in [0, usize::MAX] {
        assert!(game.state.apply(Player::P0, blast(index)).is_err());
    }
    assert_eq!(game.observe(opponent).players[0].revealed_hand, [fire]);
    let decision = game.decision(owner).unwrap();
    let index = decision.observation().visible_choices.iter().position(|a| *a == blast(256)).unwrap();
    game.submit(owner, &decision, Choice::Visible(index)).unwrap();
    assert_eq!(game.state.players[0].hand, vec![card("Valley"); 256]);
    assert_eq!(game.state.players[0].cemetery.last(), Some(&fire));
    assert!(game.observe(opponent).players[0].revealed_hand.is_empty());
}

#[test]
fn banishment_search_hides_order_multiplicity_and_copy_metadata() {
    use crate::cards::CardRef;
    use crate::engine::SearchPick;
    let p = 0.try_into().unwrap();
    let other = 1.try_into().unwrap();
    let owl = card("Ominous Owl");
    let worm = card("Sand Worm");
    let mut previous = None;
    for (index, second, duplicate) in [(0, 255, false), (288, 2, true)] {
        let mut game = realm();
        game.state.sites[7] = Some(Site::played(card("Stream"), 0, 7));
        game.state.players[0].hand.push(card("Kingswood Poachers"));
        let mut pile = vec![card("Ogre Goons"); 300];
        pile[index] = CardRef(owl.0, 77, 3);
        pile[second] = worm;
        if duplicate {
            pile[299] = worm;
        }
        game.state.players[1].spellbook = pile.into();
        let unit_id = game.state.next_id;
        for action in [
            Action::CastMinion { hand_idx: 0, sq: 7, region: Region::Surface },
            Action::OrderEntryKeyword { unit_id },
            Action::ChoosePlayer { player: 1 },
        ] {
            let decision = game.decision(p).unwrap();
            let choice = decision.observation().visible_choices.iter().position(|&a| a == action).unwrap();
            game.submit(p, &decision, Choice::Visible(choice)).unwrap();
        }
        let decision = game.decision(p).unwrap();
        assert!(game.decision(other).is_none());
        assert!(game.observe(other).visible_choices.is_empty());
        assert_eq!(game.unrepresented_actions(&decision), Ok(vec![]));
        let observation = decision.observation();
        if let Some(first) = previous {
            assert_eq!(observation, &first);
        }
        previous = Some(observation.clone());
        assert_eq!(observation.visible_choices.len(), 3);
        let i = observation.visible_choices.iter().position(|a| matches!(a,
            Action::ChooseFoundCard { card: Some(SearchPick::Spellbook(CardRef(id, 0, 0))) }
                if *id == owl.0
        )).unwrap();
        game.submit(p, &decision, Choice::Visible(i)).unwrap();
        assert_eq!(game.submit(p, &decision, Choice::Visible(i)), Err(SubmitError::Stale));
        assert!(matches!(&game.state.players[1].banished[..], [CardRef(id, 77, 3)] if *id == owl.0));
        assert_eq!(game.state.players[1].spellbook.len(), 299);
    }
}

#[test]
fn a_controlled_turn_projects_the_same_activation_once_before_a_private_look() {
    use crate::engine::Activation;
    let mut game = realm();
    let owner = 0u8.try_into().unwrap();
    let controller = 1u8.try_into().unwrap();
    let state = &mut game.state;
    let source = summon_token_at(state, "Clairvoyant", 0, 6, Region::Surface).unwrap();
    let index = state.unit_index(source).unwrap();
    state.units[index].entered_turn = 1;
    state.players[1].cemetery.push(card("Foot Soldier"));
    state.players[0].spellbook.push(card("Firebolts"));
    let banish = Action::activate(source, Activation::BanishFromCemetery { owner: 1, index: 0 });
    let wrong = Action::activate(state.players[0].avatar_unit_id, Activation::BanishFromCemetery { owner: 1, index: 0 });
    assert!(state.apply(Player::P0, wrong).is_err());
    state.turn_controlled = true;

    assert!(game.decision(owner).is_none());
    let decision = game.decision(controller).unwrap();
    let view = decision.observation();
    assert_eq!(decision.seat(), owner);
    assert_eq!(view.visible_choices, view.controlled.as_ref().unwrap().visible_choices);
    let policy = observe_for_policy(&game.state, controller, &*crate::RULES);
    assert_eq!(policy.visible_choices, view.visible_choices);
    let mut matching = view.visible_choices.iter().enumerate().filter(|(_, a)| **a == banish);
    let (slot, _) = matching.next().expect("typed cemetery ability");
    assert!(matching.next().is_none());
    assert!(!view.visible_choices.contains(&wrong));
    assert_eq!(game.unrepresented_actions(&decision), Ok(vec![]));
    assert_eq!(game.submit(owner, &decision, Choice::Visible(slot)), Err(SubmitError::WrongViewer));
    game.submit(controller, &decision, Choice::Visible(slot)).unwrap();

    let follow = game.decision(controller).unwrap();
    assert_eq!(follow.seat(), owner);
    let top = Action::ChooseBottom { bottom: false };
    let bottom = Action::ChooseBottom { bottom: true };
    assert_eq!(follow.observation().visible_choices, [top, bottom]);
    let controlled = follow.observation().controlled.as_ref().unwrap();
    assert_eq!(controlled.known_spellbook.unwrap().top, Some(card("Firebolts")));
    assert!(game.observe(owner).visible_choices.is_empty());
    assert_eq!(game.unrepresented_actions(&follow), Ok(vec![]));
    assert_eq!(game.submit(controller, &decision, Choice::Visible(slot)), Err(SubmitError::Stale));
    game.submit(controller, &follow, Choice::Visible(1)).unwrap();
    assert_eq!(game.state.players[0].spellbook.first().copied(), Some(card("Firebolts")));
    assert_eq!(game.state.players[1].banished.as_slice(), [card("Foot Soldier")]);
}

#[test]
fn events_redact_hidden_draws_by_viewer() {
    let p0: Player = 0.try_into().unwrap();
    let p1: Player = 1.try_into().unwrap();
    let site = card("Steppe");
    let minion = card("Sand Worm");
    let deck = DeckSpec {
        avatar: card("Ironclad"),
        atlas: vec![site; 30],
        spellbook: vec![minion; 60],
        collection: vec![],
    };
    let mut game = Session::for_study(GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        first_player: Player::P0,
        seed: 7,
        format: GameFormat::Constructed,
        tournament: Default::default(),
    })
    .unwrap();
    // Both seats keep.
    for seat in [p0, p1] {
        let d = game.decision(seat).unwrap();
        let keep = d
            .observation()
            .visible_choices
            .iter()
            .position(|a| *a == Action::KeepHand)
            .unwrap();
        game.submit(seat, &d, Choice::Visible(keep)).unwrap();
    }
    // Seat 0 plays a site on its home square, then ends turn so seat 1 draws on turn 1.
    let d = game.decision(p0).unwrap();
    let play_site = d
        .observation()
        .visible_choices
        .iter()
        .position(|a| matches!(a, Action::AvatarPlaySite { .. }))
        .unwrap();
    game.submit(p0, &d, Choice::Visible(play_site)).unwrap();

    // Check site play emitted public ZoneMove + Mana + Threshold deltas.
    let site_events = game.last_events(Viewer::spectator());
    assert!(site_events.iter().any(|e| matches!(
        e.kind,
        EventKind::ZoneMove {
            owner,
            card: Some(c),
            entity: Some(EntityRef::Site(_)),
            from: Zone::Hand,
            to: Zone::Realm(Placement::Square(_)),
        } if owner == p0 && c == site
    )));
    assert!(site_events.iter().any(|e| matches!(
        e.kind,
        EventKind::ValueDelta {
            target: ValueTarget::Player(p),
            kind: ValueKind::Mana,
            delta: 1,
            value: 1,
        } if p == p0
    )));

    // End seat 0's turn, then seat 1 draws from Spellbook.
    let d = game.decision(p0).unwrap();
    let end = d
        .observation()
        .visible_choices
        .iter()
        .position(|a| *a == Action::EndTurn)
        .unwrap();
    game.submit(p0, &d, Choice::Visible(end)).unwrap();

    let d = game.decision(p1).unwrap();
    let draw = d
        .observation()
        .visible_choices
        .iter()
        .position(|a| matches!(a, Action::DrawChoice { deck: DeckChoice::Spellbook }))
        .unwrap();
    game.submit(p1, &d, Choice::Visible(draw)).unwrap();

    // Seat 1 sees its own drawn card; seat 0 and public spectator see card: None.
    let own = game.last_events(p1);
    let opp = game.last_events(p0);
    let spec = game.last_events(Viewer::spectator());
    let spec_p1 = game.last_events(Viewer::spectator_with_hands([false, true]));

    assert!(own.iter().any(|e| matches!(
        e.kind,
        EventKind::ZoneMove { owner, card: Some(c), from: Zone::Spellbook, to: Zone::Hand, .. }
            if owner == p1 && c == minion
    )));
    assert!(opp.iter().any(|e| matches!(
        e.kind,
        EventKind::ZoneMove { owner, card: None, from: Zone::Spellbook, to: Zone::Hand, .. }
            if owner == p1
    )));
    assert!(spec.iter().any(|e| matches!(
        e.kind,
        EventKind::ZoneMove { owner, card: None, from: Zone::Spellbook, to: Zone::Hand, .. }
            if owner == p1
    )));
    assert!(spec_p1.iter().any(|e| matches!(
        e.kind,
        EventKind::ZoneMove { owner, card: Some(c), from: Zone::Spellbook, to: Zone::Hand, .. }
            if owner == p1 && c == minion
    )));

    // Cursor semantics: since_revision == current returns empty; 0 returns all.
    assert!(game.events_since(p0, game.revision()).is_empty());
    assert!(!game.events_since(p0, 0).is_empty());
}

#[cfg(feature = "serde")]
#[test]
fn events_serialize_as_flat_discriminated_json() {
    let p0: Player = 0.try_into().unwrap();
    let event = Event {
        revision: 3,
        kind: EventKind::ZoneMove {
            owner: p0,
            card: None,
            entity: None,
            from: Zone::Spellbook,
            to: Zone::Hand,
        },
    };
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["revision"], 3);
    assert_eq!(json["type"], "zone_move");
    assert_eq!(json["from"], "spellbook");
    assert_eq!(json["to"], "hand");
    assert!(json["card"].is_null());
}

#[test]
fn decision_choice_source_groups_prompt_hand_and_deck_offers() {
    let p0: Player = 0.try_into().unwrap();
    let p1: Player = 1.try_into().unwrap();
    let deck = DeckSpec {
        avatar: card("Ironclad"),
        atlas: vec![card("Steppe"); 30],
        spellbook: vec![card("Sand Worm"); 60],
        collection: vec![],
    };
    let mut game = Session::for_study(GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        first_player: Player::P0,
        seed: 7,
        format: GameFormat::Constructed,
        tournament: Default::default(),
    })
    .unwrap();

    // Opening: KeepHand is a Prompt source; out-of-bounds returns None.
    let d0 = game.decision(p0).unwrap();
    let prompt_choices = d0.choices_from(ChoiceSource::Prompt);
    assert!(!prompt_choices.is_empty());
    assert_eq!(d0.choice_source(Choice::Visible(usize::MAX)), None);

    for seat in [p0, p1] {
        let d = game.decision(seat).unwrap();
        let keep = d
            .observation()
            .visible_choices
            .iter()
            .position(|a| *a == Action::KeepHand)
            .unwrap();
        assert_eq!(d.choice_source(Choice::Visible(keep)), Some(ChoiceSource::Prompt));
        game.submit(seat, &d, Choice::Visible(keep)).unwrap();
    }

    // Turn 1 Main: playing a Site from Hand maps to ChoiceSource::Hand.
    let d = game.decision(p0).unwrap();
    let site_idx = d
        .observation()
        .visible_choices
        .iter()
        .position(|a| matches!(a, Action::AvatarPlaySite { .. }))
        .unwrap();
    let src = d.choice_source(Choice::Visible(site_idx)).unwrap();
    assert!(matches!(src, ChoiceSource::Hand { .. }));
    assert!(d.choices_from(src).contains(&Choice::Visible(site_idx)));
    game.submit(p0, &d, Choice::Visible(site_idx)).unwrap();

    // End turn -> seat 1 Start: DrawChoice maps to ChoiceSource::Deck.
    let d = game.decision(p0).unwrap();
    let end = d
        .observation()
        .visible_choices
        .iter()
        .position(|a| *a == Action::EndTurn)
        .unwrap();
    game.submit(p0, &d, Choice::Visible(end)).unwrap();

    let d = game.decision(p1).unwrap();
    let spell_draws = d.choices_from(ChoiceSource::Deck {
        deck: DeckChoice::Spellbook,
    });
    assert_eq!(spell_draws.len(), 1);

    // Each listed option appears once, and its source leads back to it.
    let options: Vec<_> = d.options().collect();
    assert_eq!(options.len(), d.observation().visible_choices.len());
    for &(choice, source) in &options {
        assert_eq!(d.choice_source(choice), Some(source));
        assert!(d.choices_from(source).contains(&choice));
    }
}

#[test]
fn concede_ends_match_emits_outcome_and_rejects_second_concede() {
    let p0: Player = 0.try_into().unwrap();
    let p1: Player = 1.try_into().unwrap();
    let deck = DeckSpec {
        avatar: card("Magician"),
        atlas: vec![],
        spellbook: vec![card("Grey Wolves"); 60],
        collection: vec![],
    };
    let mut game = Session::new(GameConfig {
        references: [None; 2],
        decks: [deck.clone(), deck],
        first_player: Player::P0,
        seed: 11,
        format: GameFormat::Constructed,
        tournament: Default::default(),
    })
    .unwrap();

    game.concede(p0).unwrap();
    assert_eq!(game.revision(), 1);
    assert_eq!(game.pending_players().count(), 0);
    assert_eq!(game.state().winner, Some(1));
    assert_eq!(
        game.last_events(Viewer::spectator()),
        vec![Event {
            revision: 1,
            kind: EventKind::Outcome {
                winner: Some(p1),
                reason: EndReason::Concede,
            },
        }]
    );
    assert_eq!(game.concede(p1), Err(SubmitError::InvalidChoice));
}

#[test]
fn study_receipts_match_committed_public_effects_without_consuming_the_decision() {
    let mut game = realm();
    let player = Player::try_from(0).unwrap();
    let live = game.decision(player).unwrap();
    let index = live.observation().visible_choices.iter().position(|a| *a == Action::EndTurn).unwrap();
    let choice = Choice::Visible(index);
    let mut fork = game.fork_for_study();
    assert_eq!(fork.submit(player, &live, choice), Err(SubmitError::Stale));
    let decision = fork.decision(player).unwrap();
    let preview = fork.submit_with_receipt(player, &decision, choice).unwrap();
    assert_eq!(game.revision(), 0);
    assert_eq!(preview.action, Some(Action::EndTurn));
    assert!(!preview.events.is_empty());
    let applied = game.submit_with_receipt(player, &live, choice).unwrap();
    assert_eq!(applied.revision, 1);
    assert_eq!(applied.events, preview.events);
    assert_eq!(applied.events, game.last_events(Viewer::spectator()));
    assert!(matches!(game.submit_with_receipt(player, &live, choice), Err(SubmitError::Stale)));
}

// Codex, Move. Basic movement may take a detour, even with millions of routes.
#[test]
fn seven_league_boots_allow_a_long_detour_without_listing_every_route() {
    let mut game = realm();
    let player = 0.try_into().unwrap();
    let other = 1.try_into().unwrap();
    let state = &mut game.state;
    state.sites[19] = Some(Site::played(card("Bottomless Pit"), 1, 19));
    state.sites[12] = Some(Site::played(card("Dark Alley"), 1, 12));
    let id = summon_token_at(state, "Cloud Spirit", 0, 6, Region::Surface).unwrap();
    let slot = state.unit_index(id).unwrap();
    state.units[slot].entered_turn = 1;
    let boots = state.alloc_id();
    state.artifacts.push(Artifact {
        id: boots, card: card("Seven-League Boots"), owner: 0, controller: 0,
        sq: 6, region: Region::Surface, carried_by: Some(id), tapped: false, facing: 0,
    });
    let decision = game.decision(player).unwrap();
    assert_eq!(game.check_projection(&decision), Ok(()));
    let routes: Vec<_> = decision.observation().visible_choices.iter().filter_map(|a| match a {
        Action::MoveByPath { unit_id, path, .. } if *unit_id == id => Some(*path),
        _ => None,
    }).collect();
    assert!(routes.len() < 300);
    let at = |sq| crate::grid::Loc { sq, region: Region::Surface };
    for sq in 0..20 {
        assert!(routes.iter().any(|path| path.destination() == Some(at(sq))), "missing {sq}");
    }
    let mut path = MovePath::default();
    assert_eq!(game.route_extensions(other, &decision, id, path), Err(SubmitError::WrongViewer));
    for sq in [7, 8, 13, 12, 11, 16, 17, 18] {
        path = game.route_extensions(player, &decision, id, path).unwrap().into_iter()
            .find(|path| path.destination() == Some(at(sq))).expect("legal next step");
    }
    assert!(!routes.contains(&path));
    let invalid = MovePath::from_steps(&[7, 8, 7, 8].map(at)).unwrap();
    let bad = decision.route_choice(id, invalid).unwrap();
    assert!(game.submit(player, &decision, bad).is_err());
    assert_eq!(game.state.units[slot].sq, 6);
    let choice = decision.route_choice(id, path).unwrap();
    #[cfg(feature = "serde")]
    assert_eq!(serde_json::from_value::<Choice>(serde_json::to_value(choice).unwrap()).unwrap(), choice);
    game.submit(player, &decision, choice).unwrap();
    assert_eq!(game.state.units[slot].sq, 18);
    assert!(game.state.units[slot].stealth, "the selected detour visits Dark Alley");
    assert_eq!(game.state.artifacts[0].sq, 18);
    assert_eq!(game.route_extensions(player, &decision, id, path), Err(SubmitError::Stale));
}

#[test]
fn card_debug_keeps_copies_with_different_serials_distinct() {
    let map = card("Treasure Map");
    let copy = crate::cards::CardRef(map.0, 77, 3);
    assert_eq!(copy, map);
    assert_eq!(format!("{copy:?}"), format!("CardId({}, \"Treasure Map\", serial: 77, mark: 3)", map.0));
    // Marks from a corrupt log still format.
    assert!(!crate::cards::CardRef(u16::MAX, 1, u8::MAX).to_string().is_empty());
}
