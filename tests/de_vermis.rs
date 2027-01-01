use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::{NoopRegistry, summon_token_at};
use sorcery_engine::engine::CastTarget;
use sorcery_engine::engine::MinionCost;
use sorcery_engine::engine::{Action, CastSource, DeckSpec, apply_action_without_hooks, create_game_in_format};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Artifact, Aura, GameFormat, GameState, Phase, Site};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatar: &str) -> GameState {
    let decks = [avatar, "Avatar of Air"].map(|avatar| DeckSpec {
        avatar: card(avatar),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state = create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Pond"), u8::from(sq == 9), sq as u8));
    }
    state
}

fn cast(source: CastSource, caster_id: u16, sq: u8, harbinger: bool) -> Action {
    Action::CastSpell {
        source,
        caster_id,
        target: CastTarget::Minion {
            dest: Loc {
                sq,
                region: Region::Surface,
            },
            cost: MinionCost {
                alternate: true,
                use_mark: harbinger,
            },
        },
    }
}

fn attach(state: &mut GameState, name: &str, bearer: u16) {
    let unit = state.units[state.unit_index(bearer).unwrap()];
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: unit.owner,
        controller: unit.controller,
        carried_by: Some(bearer),
        sq: unit.sq,
        region: unit.region,
        facing: 0,
        tapped: false,
    });
}

#[test]
fn the_book_gives_only_its_spellcaster_an_optional_five_mana_quote() {
    let mut state = realm("Avatar of Air");
    let avatar = state.players[0].avatar_unit_id;
    let caster = summon_token_at(&mut state, "Apprentice Wizard", 0, 7, Region::Surface).unwrap();
    let spell = card("Bosk Troll");
    state.players[0]
        .hand
        .extend([card("De Vermis Mysteriis"), spell]);
    apply_action_without_hooks(
        &mut state,
        0,
        Action::CastCarriedArtifact {
            hand_idx: 0,
            unit_id: caster,
        },
    )
    .unwrap();
    let alternate = cast(CastSource::Hand(0), caster, 6, false);
    let ordinary = Action::CastMinionWithCaster {
        hand_idx: 0,
        caster_id: caster,
        sq: 6,
        region: Region::Surface,
    };
    let wrong_caster = cast(CastSource::Hand(0), avatar, 6, false);
    let enemy_site = cast(CastSource::Hand(0), caster, 9, false);
    let offers = expand_actions_with(&state, 0, &NoopRegistry);
    assert!(offers.contains(&alternate));
    assert!(!offers.contains(&ordinary));
    assert!(!offers.contains(&wrong_caster));
    assert!(!offers.contains(&enemy_site));
    let mana = state.available_mana(0);
    for illegal in [ordinary, wrong_caster, enemy_site] {
        assert!(apply_action_without_hooks(&mut state, 0, illegal).is_err());
        assert_eq!(state.available_mana(0), mana);
        assert_eq!(state.players[0].hand.as_slice(), &[spell]);
    }

    let mut with_threshold = state.clone();
    with_threshold.sites[1] = Some(Site::played(card("Valley"), 0, 1));
    let offers = expand_actions_with(&with_threshold, 0, &NoopRegistry);
    assert!(offers.contains(&ordinary) && offers.contains(&alternate));
    let mana = with_threshold.available_mana(0);
    apply_action_without_hooks(&mut with_threshold, 0, ordinary).unwrap();
    assert_eq!(with_threshold.available_mana(0), mana - 2);

    let mut suppressed = state.clone();
    let id = suppressed.alloc_id();
    suppressed.auras.push(Aura {
        id,
        card: card("Acid Rain"),
        sq_mask: bit(7),
        owner: 1,
        controller: 1,
        entered_turn: 1,
        entered_at: 0,
        border: None,
        mesmerism: None,
        animation: None,
        copied_from: None,
    });
    assert!(!expand_actions_with(&suppressed, 0, &NoopRegistry).contains(&alternate));
    assert!(apply_action_without_hooks(&mut suppressed, 0, alternate).is_err());
    assert_eq!(
        suppressed.available_mana(0),
        mana,
        "suppression did not charge for the rejected cast"
    );

    apply_action_without_hooks(&mut state, 0, alternate).unwrap();
    assert_eq!(state.available_mana(0), 11);
    assert!(state.players[0].hand.is_empty());
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == spell && unit.sq == 6)
    );
}

#[test]
fn the_book_stacks_with_philosophers_stone_and_the_harbinger_discount() {
    let mut state = realm("Harbinger");
    let caster = state.players[0].avatar_unit_id;
    for site in state.sites.iter_mut().flatten() {
        site.controller = u8::from(![1, 2, 6].contains(&site.sq));
    }
    state.harbinger_squares[0] = bit(3) | bit(11) | bit(18);
    attach(&mut state, "De Vermis Mysteriis", caster);
    attach(&mut state, "Philosopher's Stone", caster);
    state.players[0]
        .hand
        .extend([card("Bosk Troll"), card("Bosk Troll")]);
    let action = cast(CastSource::Hand(0), caster, 3, true);
    assert_eq!(state.available_mana(0), 3);
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&action));
    apply_action_without_hooks(&mut state, 0, action).unwrap();
    assert_eq!(state.available_mana(0), 0);
    assert_eq!(state.sites[3].unwrap().controller, 1);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == card("Bosk Troll") && unit.sq == 3)
    );

    for site in state.sites.iter_mut().flatten() {
        site.controller = 0;
    }
    let retry = cast(CastSource::Hand(0), caster, 11, true);
    assert!(apply_action_without_hooks(&mut state, 0, retry).is_err());
    let ordinary_site = cast(CastSource::Hand(0), caster, 6, false);
    let mana = state.available_mana(0);
    apply_action_without_hooks(&mut state, 0, ordinary_site).unwrap();
    assert_eq!(
        state.available_mana(0),
        mana - 5,
        "the first Earth cast spent the Stone discount"
    );
}

#[test]
fn the_books_cemetery_cast_keeps_taxes_and_cannot_grant_cemetery_access() {
    let mut state = realm("Avatar of Air");
    let caster = state.players[0].avatar_unit_id;
    attach(&mut state, "De Vermis Mysteriis", caster);
    state.sites[7] = Some(Site::played(card("Bureau of Occult Control"), 1, 7));
    state.sites[8] = Some(Site::played(card("Court of Equity"), 1, 8));
    let bell = state.alloc_id();
    state.artifacts.push(Artifact {
        id: bell,
        card: card("Maddening Bells"),
        owner: 1,
        controller: 1,
        sq: 3,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });
    let specter = card("Recurring Specter");
    let troll = card("Bosk Troll");
    state.players[0].cemetery.extend([specter, troll]);
    let action = cast(CastSource::Cemetery(0), caster, 6, false);
    let invalid = cast(CastSource::Cemetery(1), caster, 6, false);
    let mana = state.available_mana(0);
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&action));
    assert!(apply_action_without_hooks(&mut state, 0, invalid).is_err());
    assert_eq!(state.available_mana(0), mana);
    apply_action_without_hooks(&mut state, 0, action).unwrap();
    assert_eq!(state.available_mana(0), mana - 10);
    assert_eq!(state.players[0].cemetery.as_slice(), &[troll]);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == specter && unit.sq == 6)
    );
}

#[test]
fn morgana_uses_the_book_for_her_private_minion_without_exposing_the_slot() {
    let mut state = realm("Avatar of Air");
    let avatar = state.players[0].avatar_unit_id;
    attach(&mut state, "De Vermis Mysteriis", avatar);
    let morgana = card("Morgana le Fay");
    let troll = card("Bosk Troll");
    state.players[0].hand.push(morgana);
    state.players[0]
        .spellbook
        .extend([card("Zap!"), card("Research"), troll]);
    apply_action_without_hooks(&mut state, 0, cast(CastSource::Hand(0), avatar, 6, false)).unwrap();
    let caster = *state
        .units
        .iter()
        .find(|unit| unit.card == morgana)
        .unwrap();
    apply_action_without_hooks(&mut state, 0, Action::OrderGenesis { unit_id: caster.id }).unwrap();
    let book = state
        .artifacts
        .iter_mut()
        .find(|artifact| artifact.card == card("De Vermis Mysteriis"))
        .unwrap();
    book.carried_by = Some(caster.id);
    book.sq = caster.sq;
    let slot = (0..3)
        .find(|&index| state.private_spell_at(caster.id, index, 0) == Some(troll))
        .unwrap();
    let action = cast(CastSource::Private(slot), caster.id, 10, false);
    let own = observe_for_policy(&state, 0u8.try_into().unwrap(), &NoopRegistry);
    let opponent = observe_for_policy(&state, 1u8.try_into().unwrap(), &NoopRegistry);
    assert!(own.visible_choices.contains(&action));
    assert!(opponent.visible_choices.is_empty());
    assert!(opponent.private_spells.is_empty());
    let mana = state.available_mana(0);
    apply_action_without_hooks(&mut state, 0, action).unwrap();
    assert_eq!(state.available_mana(0), mana - 5);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == troll && unit.sq == 10 && unit.owner == 0)
    );
}

#[test]
fn the_books_stolen_minion_projects_a_viewer_local_choice_and_keeps_its_owner() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::ecs::observation::{StolenCast, resolve_stolen_cast};

    let mut state = realm("Avatar of Air");
    let avatar = state.players[0].avatar_unit_id;
    attach(&mut state, "De Vermis Mysteriis", avatar);
    let imp_card = card("Pith Imp");
    let troll = card("Bosk Troll");
    state.players[0].hand.push(imp_card);
    state.players[1].hand.push(troll);
    apply_action_without_hooks(&mut state, 0, cast(CastSource::Hand(0), avatar, 6, false)).unwrap();
    let imp = state
        .units
        .iter_mut()
        .find(|unit| unit.card == imp_card)
        .unwrap();
    imp.extra_keywords.0 |= Keywords::SPELLCASTER;
    let imp = *imp;
    let book = state
        .artifacts
        .iter_mut()
        .find(|artifact| artifact.card == card("De Vermis Mysteriis"))
        .unwrap();
    book.carried_by = Some(imp.id);
    book.sq = imp.sq;

    let payer = 0u8.try_into().unwrap();
    let other = 1u8.try_into().unwrap();
    let own = observe_for_policy(&state, payer, &NoopRegistry);
    let hostile = observe_for_policy(&state, other, &NoopRegistry);
    let action = cast(CastSource::Stolen(0), imp.id, 10, false);
    assert!(!own.visible_choices.contains(&action));
    assert!(hostile.stolen_choices.is_empty());
    let choice = own
        .stolen_choices
        .iter()
        .find(|choice| {
            choice.card == troll
                && matches!(
                    choice.cast,
                    StolenCast::Declared(CastTarget::Minion {
                        dest: Loc {
                            sq: 10,
                            region: Region::Surface
                        },
                        cost: MinionCost {
                            alternate: true,
                            use_mark: false
                        },
                    })
                )
        })
        .copied()
        .expect("viewer-local alternate cast");
    assert_eq!(
        resolve_stolen_cast(&state, payer, choice, &NoopRegistry),
        Some(action)
    );
    assert_eq!(
        resolve_stolen_cast(&state, other, choice, &NoopRegistry),
        None
    );
    apply_action_without_hooks(&mut state, 0, action).unwrap();
    let summoned = state.units.iter().find(|unit| unit.card == troll).unwrap();
    assert_eq!(
        (summoned.owner, summoned.controller, summoned.sq),
        (1, 0, 10)
    );
}

#[test]
fn moving_the_book_invalidates_the_previous_bearers_quote() {
    let mut state = realm("Avatar of Air");
    let old = summon_token_at(&mut state, "Apprentice Wizard", 0, 7, Region::Surface).unwrap();
    let new = state.players[0].avatar_unit_id;
    state.players[0].hand.push(card("Bosk Troll"));
    attach(&mut state, "De Vermis Mysteriis", old);
    let quote = |caster| cast(CastSource::Hand(0), caster, 6, false);
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&quote(old)));
    let sq = state.avatar_of(0).unwrap().sq;
    let book = state.artifacts.last_mut().unwrap();
    book.carried_by = Some(new);
    book.sq = sq;
    let mana = state.available_mana(0);
    assert!(apply_action_without_hooks(&mut state, 0, quote(old)).is_err());
    assert_eq!(state.available_mana(0), mana);
    assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&quote(new)));
    apply_action_without_hooks(&mut state, 0, quote(new)).unwrap();
    assert_eq!(state.available_mana(0), mana - 5);
}
