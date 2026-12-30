use sorcery_engine::engine::CemeteryCard;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{observation::observe_for_policy};
use sorcery_engine::effects::{NoopRegistry, summon_token_at};
use sorcery_engine::engine::{
    Action, CastTarget, DeckChoice, DeckSpec, apply_action_without_hooks, create_game_in_format,
};
use sorcery_engine::grid::{CardinalDirection, Region};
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

fn realm() -> GameState {
    let deck = |avatar| DeckSpec {
        avatar: card(avatar),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck("Archimago"), deck("Avatar of Earth")],
        12,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    state
}

fn offering(index: usize) -> Action {
    Action::ChooseCemeteryCard { card: Some(CemeteryCard { owner: 0, index }) }
}

fn select_three(state: &mut GameState, indices: [usize; 3]) {
    let source_id = state.players[0].avatar_unit_id;
    apply_action_without_hooks(state, 0, Action::CopyFromCemetery { source_id }).unwrap();
    for index in indices {
        apply_action_without_hooks(state, 0, offering(index)).unwrap();
    }
}

fn choose_magic(state: &GameState, name: &str, caster_id: u16, target_unit: Option<u16>) -> Action {
    let copies = state.magic_copies(0).unwrap();
    let index = copies.iter().position(|&id| id == card(name)).unwrap() as u8;
    let actions = expand_actions_with(state, 0, &NoopRegistry);
    actions.iter().copied().find(|action| {
        matches!(
            action,
            Action::CastCopiedMagic {
                index: offered_index,
                caster_id: offered_caster,
                target: CastTarget::Magic { target_unit: offered_unit, .. },
                ..
            } if (*offered_index, *offered_caster, *offered_unit) == (index, caster_id, target_unit)
        )
    }).unwrap_or_else(|| panic!("{name} must offer the requested cast in {actions:?}"))
}

// FAQ, Archimago: casting the copy still costs mana. Codex, Cost: the total includes additional
// costs, such as "discarding a site for Craterize".
#[test]
fn archimago_pays_the_additional_cost_of_the_copy() {
    for held in [true, false] {
        let mut state = realm();
        let caster = state.players[0].avatar_unit_id;
        for sq in 0..20 {
            state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state.gain_mana(0, 20);
        state.players[0].cemetery = vec![card("Craterize"), card("Zap!"), card("Blink")].into();
        state.players[0].hand = if held { vec![card("Pond"), card("Spire")] } else { vec![card("Zap!")] };
        select_three(&mut state, [0, 1, 2]);
        // Craterize is the only one of the 3 these sites allow, so without its discard nothing is left to cast.
        let copies = state.magic_copies(0);
        assert_eq!(copies.is_some(), held, "a copy whose cost can't be paid can't be cast");
        let Some(copies) = copies else { continue };
        let craterize = copies.iter().position(|&id| id == card("Craterize")).unwrap() as u8;
        let cast = expand_actions_with(&state, 0, &NoopRegistry).into_iter().find(|action| {
            matches!(action, Action::CastCopiedMagic { index, target: CastTarget::Magic { target_sq: Some(12), .. }, .. }
                if *index == craterize)
        }).expect("Craterize can target the site on 12");
        assert_eq!(cast, Action::CastCopiedMagic {
            index: craterize, caster_id: caster, origin: None,
            target: CastTarget::Magic { target_sq: Some(12), target_unit: None },
        });
        apply_action_without_hooks(&mut state, 0, cast).unwrap();
        let discards = expand_actions_with(&state, 0, &NoopRegistry);
        assert_eq!(discards.len(), 2, "1 for each site in hand: {discards:?}");
        apply_action_without_hooks(&mut state, 0, discards[0]).unwrap();
        assert_eq!(state.players[0].hand.len(), 1);
        assert_eq!(state.players[0].cemetery.len(), 2, "the discarded site and the destroyed one");
        assert!(state.sites[12].unwrap().is_rubble);
    }
}

#[test]
fn archimago_banishes_exact_occurrences_and_casts_a_copy_with_normal_cost_and_a_chosen_caster() {
    #[cfg(feature = "ecs-replay")]
    let mut expected_prompt = None;
    for _ in 0..(1 + usize::from(cfg!(feature = "ecs-replay"))) {
        let mut state = realm();
        state.sites[0] = Some(Site::played(card("Bureau of Occult Control"), 1, 0));
        let avatar = state.players[0].avatar_unit_id;
        let index = state.unit_index(avatar).unwrap();
        state.units[index].tapped = true;
        let caster =
            summon_token_at(&mut state, "Apprentice Wizard", 0, 6, Region::Surface).unwrap();
        let target = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
        state.players[0]
            .cemetery
            .extend(["Zap!", "Wild Boars", "Zap!", "Dodge Roll"].map(card));
        let mana = state.available_mana(0);
        let mut before_draw = state.clone();
        before_draw.phase = Phase::Start;
        assert!(apply_action_without_hooks(&mut before_draw, 0, Action::CopyFromCemetery { source_id: avatar }).is_err());
        assert_eq!(before_draw.phase, Phase::Start);
        assert_eq!(before_draw.players[0].cemetery, state.players[0].cemetery);
        assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&Action::CopyFromCemetery { source_id: avatar }));
        apply_action_without_hooks(&mut state, 0, Action::CopyFromCemetery { source_id: avatar }).unwrap();
        assert!(apply_action_without_hooks(&mut state, 1, offering(0)).is_err());
        assert!(apply_action_without_hooks(&mut state, 0, offering(1)).is_err());
        apply_action_without_hooks(&mut state, 0, offering(0)).unwrap();
        assert!(apply_action_without_hooks(&mut state, 0, offering(0)).is_err());
        assert_eq!(state.available_mana(0), mana);
        let mut decline = state.clone();
        apply_action_without_hooks(
            &mut decline,
            0,
            Action::ChooseCemeteryCard { card: None },
        )
        .unwrap();
        assert_eq!(decline.players[0].cemetery, state.players[0].cemetery);
        assert!(decline.players[0].banished.is_empty());
        assert!(!decline.has_pending_response());

        apply_action_without_hooks(&mut state, 0, offering(3)).unwrap();
        apply_action_without_hooks(&mut state, 0, offering(2)).unwrap();
        assert_eq!(state.available_mana(0), mana - 2);
        #[cfg(feature = "ecs-replay")]
        {
            let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
            if let Some(expected) = &expected_prompt {
                let difference = sorcery_engine::ecs::snapshot::first_difference(expected, &snapshot);
                assert!(difference.is_none(), "Frames {difference:?}");
            } else {
                expected_prompt = Some(snapshot);
            }
        }
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Wild Boars")]);
        assert_eq!(
            state.players[0].banished.as_slice(),
            [card("Dodge Roll"), card("Zap!"), card("Zap!")]
        );
        let view = observe_for_policy(&state, 0u8.try_into().unwrap(), &NoopRegistry);
        assert_eq!(view.magic_copies, state.magic_copies(0));
        assert!(state.magic_copies(1).is_none());
        let copied = choose_magic(&state, "Zap!", caster, Some(target));
        assert!(view.visible_choices.contains(&copied));
        assert!(
            !view
                .visible_choices
                .iter()
                .any(|choice| matches!(choice, Action::CastCopiedMagic { index: 0 | 2, .. }))
        );
        apply_action_without_hooks(&mut state, 0, copied).unwrap();
        assert_eq!(state.available_mana(0), mana - 3);
        assert_eq!(state.units[state.unit_index(target).unwrap()].damage, 1);
        assert_eq!(state.players[0].cemetery.as_slice(), [card("Wild Boars")]);
        assert_eq!(state.players[0].banished.len(), 3);
        assert!(apply_action_without_hooks(&mut state, 0, copied).is_err());
    }
}

#[test]
fn copied_pact_retains_its_draw_completion_through_deckout() {
    let mut state = realm();
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Wasteland"), 0, sq as u8));
    }
    let avatar = state.players[0].avatar_unit_id;
    state.players[0]
        .cemetery
        .extend(["Pact with the Devil", "Valor", "Dodge Roll"].map(card));
    select_three(&mut state, [0, 1, 2]);
    let pact = choose_magic(&state, "Pact with the Devil", avatar, None);
    apply_action_without_hooks(&mut state, 0, pact).unwrap();
    apply_action_without_hooks(
        &mut state,
        0,
        Action::ChooseSacrifice { sacrifice: false },
    )
    .unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, 10);
    apply_action_without_hooks(&mut state, 0, Action::DeclareDrawSplit { sites: 0 }).unwrap();
    let draw = Action::DrawChoice {
        deck: DeckChoice::Spellbook,
    };
    let mut terminal = state.clone();
    apply_action_without_hooks(&mut terminal, 0, draw).unwrap();
    assert_eq!(terminal.winner, Some(1));
    assert!(terminal.players[0].cemetery.is_empty());
    assert_eq!(terminal.players[0].banished.len(), 3);
    assert!(!terminal.has_pending_response());

    state.players[0].spellbook.extend([card("Zap!"); 3]);
    for _ in 0..3 {
        apply_action_without_hooks(&mut state, 0, draw).unwrap();
    }
    assert_eq!(state.players[0].hand.as_slice(), [card("Zap!"); 3]);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished.len(), 3);
}

#[test]
fn archimago_keeps_the_offerings_banished_when_no_spell_is_castable() {
    let mut state = realm();
    state.players[0]
        .cemetery
        .extend(["Major Explosion", "Valor", "Dodge Roll"].map(card));
    let mana = state.available_mana(0);
    select_three(&mut state, [2, 0, 1]);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(
        state.players[0].banished.as_slice(),
        ["Dodge Roll", "Valor", "Major Explosion"].map(card)
    );
    assert_eq!(state.available_mana(0), mana);
    assert!(!state.has_pending_response());
}

#[test]
fn a_copied_projectile_and_a_canceled_copy_never_add_a_card_to_a_zone() {
    let mut state = realm();
    state.sites[0] = Some(Site::played(card("Wasteland"), 0, 0));
    let avatar = state.players[0].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 6;
    let target = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    state.players[0]
        .cemetery
        .extend(["Ghostfire", "Zap!", "Valor"].map(card));
    select_three(&mut state, [0, 1, 2]);

    let mut canceled = realm();
    let wizard =
        summon_token_at(&mut canceled, "Apprentice Wizard", 0, 11, Region::Surface).unwrap();
    summon_token_at(&mut canceled, "Sturmgeist", 1, 10, Region::Surface).unwrap();
    let victim = summon_token_at(&mut canceled, "Bosk Troll", 1, 7, Region::Surface).unwrap();
    canceled.players[0]
        .cemetery
        .extend(["Ghostfire", "Zap!", "Valor"].map(card));
    select_three(&mut canceled, [0, 1, 2]);
    let zap = choose_magic(&canceled, "Zap!", wizard, Some(victim));
    apply_action_without_hooks(&mut canceled, 0, zap).unwrap();
    assert!(canceled.unit_index(wizard).is_none());
    assert_eq!(
        canceled.units[canceled.unit_index(victim).unwrap()].damage,
        0
    );
    assert_eq!(
        canceled.players[0].cemetery.as_slice(),
        [card("Apprentice Wizard")]
    );
    assert_eq!(canceled.players[0].banished.len(), 3);

    let ghostfire = choose_magic(&state, "Ghostfire", avatar, None);
    apply_action_without_hooks(&mut state, 0, ghostfire).unwrap();
    apply_action_without_hooks(
        &mut state,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    )
    .unwrap();
    assert_eq!(state.units[state.unit_index(target).unwrap()].damage, 1);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished.len(), 3);
    assert!(!state.has_pending_response());
}

#[test]
fn copied_blink_survives_draw_prompts_without_a_physical_card_to_finalize() {
    let mut state = realm();
    let avatar = state.players[0].avatar_unit_id;
    state.players[0]
        .cemetery
        .extend(["Blink", "Valor", "Dodge Roll"].map(card));
    select_three(&mut state, [0, 1, 2]);
    let blink = choose_magic(&state, "Blink", avatar, None);
    apply_action_without_hooks(&mut state, 0, blink).unwrap();
    let step = expand_actions_with(&state, 0, &NoopRegistry)
        .into_iter()
        .find(|action| matches!(action, Action::Teleport { .. }))
        .unwrap();
    apply_action_without_hooks(&mut state, 0, step).unwrap();
    let mut terminal = state.clone();
    apply_action_without_hooks(
        &mut terminal,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    )
    .unwrap();
    assert_eq!(terminal.winner, Some(1));
    assert!(terminal.players[0].cemetery.is_empty());
    assert_eq!(terminal.players[0].banished.len(), 3);
    assert!(!terminal.has_pending_response());

    state.players[0].spellbook.push(card("Zap!"));
    apply_action_without_hooks(
        &mut state,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    )
    .unwrap();
    assert_eq!(state.players[0].hand.as_slice(), [card("Zap!")]);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished.len(), 3);
}

#[test]
fn copied_golden_dawn_still_grants_charge_after_its_minions_enter() {
    let mut state = realm();
    for sq in [0, 1, 2, 3] {
        state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let avatar = state.players[0].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].life = 0;
    state.units[index].deaths_door = true;
    state.players[0].spellbook.push(card("Wild Boars"));
    state.players[0]
        .cemetery
        .extend(["Golden Dawn", "Valor", "Dodge Roll"].map(card));
    select_three(&mut state, [0, 1, 2]);
    let dawn = choose_magic(&state, "Golden Dawn", avatar, None);
    apply_action_without_hooks(&mut state, 0, dawn).unwrap();
    deal(&mut state, &NoopRegistry);
    let boar = state
        .units
        .iter()
        .find(|unit| unit.card == card("Wild Boars"))
        .unwrap();
    assert!(boar.extra_keywords.has(Keywords::CHARGE));
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished.len(), 3);
}

#[test]
fn copied_area_declares_all_sites_before_spending_mana() {
    let mut state = realm();
    for sq in 0..4 {
        state.sites[sq] = Some(Site::played(card("Arid Desert"), 0, sq as u8));
    }
    let caster = state.players[0].avatar_unit_id;
    state.players[0].cemetery.extend([card("Meteor Shower"); 3]);
    select_three(&mut state, [0, 1, 2]);
    let cast = choose_magic(&state, "Meteor Shower", caster, None);
    let mana = state.available_mana(0);
    apply_action_without_hooks(&mut state, 0, cast).unwrap();
    let pick = |sq| Action::ChooseSquare { sq: Some(sq) };
    assert_eq!(state.available_mana(0), mana);
    let targets = expand_actions_with(&state, 0, &NoopRegistry);
    assert_eq!(state.response_player(), Some(0));
    assert!(targets.contains(&pick(17)));
    assert!(targets.iter().all(|a| matches!(a, Action::ChooseSquare { .. })));
    assert!(expand_actions_with(&state, 1, &NoopRegistry).is_empty());
    assert!(apply_action_without_hooks(&mut state, 0, cast).is_err());
    assert_eq!(expand_actions_with(&state, 0, &NoopRegistry), targets);
    assert!(apply_action_without_hooks(&mut state, 1, pick(17)).is_err());
    apply_action_without_hooks(&mut state, 0, pick(17)).unwrap();
    assert!(apply_action_without_hooks(&mut state, 0, pick(16)).is_err());
    apply_action_without_hooks(&mut state, 0, pick(4)).unwrap();
    assert_eq!(state.available_mana(0), mana);
    apply_action_without_hooks(&mut state, 0, pick(0)).unwrap();
    assert_eq!(state.avatar_of(1).unwrap().life, 13);
    assert_eq!(state.available_mana(0), mana - 9);
    assert!(state.players[0].cemetery.is_empty());
    assert!(!state.has_pending_response());
}

#[test]
fn copied_magic_requires_the_secondary_minion_before_payment() {
    let mut state = realm();
    for sq in 0..5 {
        state.sites[sq] = Some(Site::played(card("Arid Desert"), 0, sq as u8));
    }
    let caster = state.players[0].avatar_unit_id;
    let mover = sorcery_engine::effects::summon_token_at(&mut state, "Bosk Troll", 0, 7, Region::Surface).unwrap();
    let victim = sorcery_engine::effects::summon_token_at(&mut state, "Pudge Butcher", 1, 8, Region::Surface).unwrap();
    let slot = state.unit_index(victim).unwrap();
    state.units[slot].tapped = true;
    state.players[0].cemetery.extend([card("Backstab"); 3]);
    select_three(&mut state, [0, 1, 2]);
    let cast = choose_magic(&state, "Backstab", caster, Some(mover));
    let mana = state.available_mana(0);
    apply_action_without_hooks(&mut state, 0, cast).unwrap();
    assert_eq!(state.available_mana(0), mana);
    apply_action_without_hooks(&mut state, 0, Action::ChooseUnit { unit_id: victim }).unwrap();
    assert_eq!(state.units[slot].damage, 3);
    assert!(state.players[0].cemetery.is_empty());
    assert!(!state.has_pending_response());
}

#[test]
fn borrowed_cemetery_copy_preserves_the_grant_across_the_selection() {
    use sorcery_engine::abilities_layer::{GrantDuration, grant_abilities, remove_mask};
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::engine::apply_action_with;
    let mut state = realm();
    let source_id = state.players[0].avatar_unit_id;
    let host = state.unit_index(source_id).unwrap();
    state.units[host].card = card("Sorcerer");
    state.players[0].cemetery.extend([card("Zap!"); 3]);
    let start = Action::CopyFromCemetery { source_id };
    assert!(apply_action_without_hooks(&mut state, 0, start).is_err());
    grant_abilities(&mut state, source_id, card("Archimago"), GrantDuration::Mask);
    let wrong = Action::CopyFromCemetery { source_id: state.players[1].avatar_unit_id };
    assert!(apply_action_without_hooks(&mut state, 0, wrong).is_err());
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&start));
    apply_action_without_hooks(&mut state, 0, start).unwrap();
    assert_eq!(state.units[host].card, card("Sorcerer"));
    apply_action_without_hooks(&mut state, 0, offering(2)).unwrap();
    apply_action_without_hooks(&mut state, 0, offering(1)).unwrap();
    let mut expired = state.clone();
    remove_mask(&mut expired, source_id);
    assert!(apply_action_without_hooks(&mut expired, 0, offering(0)).is_err());
    assert_eq!(expired.players[0].cemetery, state.players[0].cemetery);
    assert!(expired.players[0].banished.is_empty());
    apply_action_without_hooks(&mut expired, 0, Action::ChooseCemeteryCard { card: None }).unwrap();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, offering(0), &NoopRegistry, &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card == card("Archimago") && hit.hook_kind == HookKind::Activate));
    assert_eq!(state.players[0].banished.as_slice(), [card("Zap!"); 3]);
    assert_eq!(state.units[host].card, card("Sorcerer"));
    assert!(state.magic_copies(0).is_some());
}

#[test]
fn copying_from_a_swapped_cemetery_keeps_physical_selection_and_banishment() {
    let mut state = realm();
    state.sites[2] = Some(Site::played(card("Mismanaged Mortuary"), 0, 2));
    state.players[1].cemetery.extend(["Major Explosion", "Valor", "Dodge Roll"].map(card));
    let source_id = state.players[0].avatar_unit_id;
    apply_action_without_hooks(&mut state, 0, Action::CopyFromCemetery { source_id }).unwrap();
    for index in [2, 0, 1] {
        assert!(!state.actions(0).contains(&offering(index)));
        apply_action_without_hooks(&mut state, 0, Action::ChooseCemeteryCard {
            card: Some(CemeteryCard { owner: 1, index }),
        }).unwrap();
    }
    assert_eq!(state.players[1].banished, ["Dodge Roll", "Valor", "Major Explosion"].map(card));
    assert!(state.players[1].cemetery.is_empty() && state.players[0].banished.is_empty());
    assert!(!state.has_pending_response());
}
