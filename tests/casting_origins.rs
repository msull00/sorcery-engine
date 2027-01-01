use sorcery_engine::engine::CostChoice;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Keywords, card_by_name};
use sorcery_engine::ecs::{observation::observe_for_policy, world::Player};
use sorcery_engine::effects::{banish_minion, summon_token_at};
use sorcery_engine::engine::{
    Action, CastSource, CastTarget, DeckChoice, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{CardinalDirection, Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm(avatar: &str) -> GameState {
    let deck = |name| DeckSpec {
        avatar: card(name),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(avatar), deck("Avatar of Earth")],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, name) in [
        "Spire",
        "Spire",
        "Spire",
        "Active Volcano",
        "Active Volcano",
        "Active Volcano",
        "Valley",
        "Valley",
    ]
    .into_iter()
    .enumerate()
    {
        state.sites[sq] = Some(Site::played(card(name), 0, sq as u8));
    }
    state
}

fn apply(state: &mut GameState, player: u8, action: Action) -> Result<(), &'static str> {
    apply_action_with::<true, _>(
        state,
        player,
        action,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
}

fn offered(state: &GameState, action: Action) -> bool {
    expand_actions_with(state, state.active_player, &StaticScriptRegistry::build())
        .contains(&action)
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn spell(source: CastSource, caster_id: u16, target: CastTarget) -> Action {
    Action::CastSpell {
        source,
        caster_id,
        target,
    }
}

#[test]
fn explicit_permanent_cast_interacts_with_the_chosen_caster_only() {
    for (name, target) in [
        ("Toolbox", CastTarget::CarriedArtifact { unit_id: 3 }),
        ("Flood", CastTarget::Aura { anchor_sq: 2 }),
    ] {
        let mut state = realm("Avatar of Earth");
        state.players[0].hand.push(card(name));
        state.sites[8] = Some(Site::played(card("Floodplain"), 0, 8));
        state.sites[9] = Some(Site::played(card("Floodplain"), 0, 9));
        let caster =
            summon_token_at(&mut state, "Apprentice Wizard", 0, 6, Region::Surface).unwrap();
        let avatar = state.players[0].avatar_unit_id;
        state
            .units
            .iter_mut()
            .filter(|unit| unit.controller == 0)
            .for_each(|unit| unit.stealth = true);
        let action = spell(CastSource::Hand(0), caster, target);
        assert!(offered(&state, action));
        assert!(
            apply(
                &mut state.clone(),
                0,
                spell(CastSource::Hand(0), state.players[1].avatar_unit_id, target)
            )
            .is_err()
        );
        apply(&mut state, 0, action).unwrap();
        assert!(
            state
                .units
                .iter()
                .find(|unit| unit.id == avatar)
                .unwrap()
                .stealth
        );
        assert!(
            !state
                .units
                .iter()
                .find(|unit| unit.id == caster)
                .unwrap()
                .stealth
        );
    }
}

#[test]
fn morgana_draws_to_a_private_zone_that_follows_her_control() {
    let mut state = realm("Avatar of Earth");
    let frost = card("Toolbox");
    let zap = card("Zap!");
    state.players[0].spellbook.extend([frost, frost, zap]);
    state.players[0].hand.push(card("Morgana le Fay"));
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 3,
        region: Region::Surface,
    };
    apply(&mut state, 0, cast).unwrap();
    let morgana = *state
        .units
        .iter()
        .find(|unit| unit.card == card("Morgana le Fay"))
        .unwrap();
    apply(&mut state, 0, Action::OrderGenesis { unit_id: morgana.id }).unwrap();
    assert!(state.players[0].hand.is_empty());
    let registry = StaticScriptRegistry::build();
    let visible = observe_for_policy(&state, Player::try_from(0).unwrap(), &registry);
    assert_eq!(visible.private_spells[0].cards, [zap, frost, frost]);
    assert!(
        observe_for_policy(&state, Player::try_from(1).unwrap(), &registry)
            .private_spells
            .is_empty()
    );
    let private = spell(
        CastSource::Private(1),
        morgana.id,
        CastTarget::Artifact(surface(2)),
    );
    assert!(offered(&state, private));
    apply(&mut state, 0, private).unwrap();
    state
        .units
        .iter_mut()
        .find(|unit| unit.id == morgana.id)
        .unwrap()
        .controller = 1;
    assert_eq!(state.private_spell_at(morgana.id, 0, 0), None);
    assert_eq!(state.private_spell_at(morgana.id, 0, 1), Some(zap));
    banish_minion(&mut state, morgana.id, false);
    assert_eq!(state.players[0].cemetery.as_slice(), &[zap, frost]);
    assert!(state.players[1].cemetery.is_empty());
}

#[test]
fn stolen_permanents_keep_their_owner_and_order_blocks_the_stolen_minion() {
    for name in ["Toolbox", "Field Laborers"] {
        let mut state = realm("Avatar of Earth");
        state.players[0].hand.push(card("Pith Imp"));
        state.players[1].hand.push(card(name));
        state.sites[0] = Some(Site::played(card("Valley"), 0, 0));
        summon_token_at(&mut state, "Order of the White Wing", 1, 4, Region::Surface).unwrap();
        apply(
            &mut state,
            0,
            Action::CastMinion {
                hand_idx: 0,
                sq: 3,
                region: Region::Surface,
            },
        )
        .unwrap();
        let imp = state
            .units
            .iter_mut()
            .find(|unit| unit.card == card("Pith Imp"))
            .unwrap();
        imp.extra_keywords.0 |= Keywords::SPELLCASTER;
        let imp = imp.id;
        let target = if name == "Toolbox" {
            CastTarget::CarriedArtifact { unit_id: imp }
        } else {
            CastTarget::minion(surface(3))
        };
        let cast = spell(CastSource::Stolen(0), imp, target);
        assert!(offered(&state, cast));
        apply(&mut state, 0, cast).unwrap();
        if name == "Toolbox" {
            let artifact = state.artifacts.last().unwrap();
            assert_eq!(
                (artifact.owner, artifact.controller, artifact.carried_by),
                (1, 0, Some(imp))
            );
        } else {
            assert_eq!(state.players[1].banished.as_slice(), &[card(name)]);
            assert!(!state.units.iter().any(|unit| unit.card == card(name)));
        }
    }
}

#[test]
fn a_cemetery_copy_can_discard_any_hand_card_even_when_the_names_match() {
    let mercenaries = card("Aramos Mercenaries");
    for payment in [mercenaries, card("Zap!")] {
        let mut state = realm("Deathspeaker");
        assert!(state.pay_mana(0, state.available_mana(0) as u8));
        state.players[1].cemetery.push(mercenaries);
        let cast = spell(
            CastSource::BanishForCopy { owner: 1, index: 0 },
            state.players[0].avatar_unit_id,
            CastTarget::minion(surface(3)),
        );
        assert!(!offered(&state, cast));
        state.players[0].hand.push(payment);
        assert!(offered(&state, cast), "missing alternate payment with {payment:?}");
        apply(&mut state, 0, cast).unwrap();
        assert_eq!(state.players[0].hand.as_slice(), &[payment]);
        let alternatives = state.actions(Player::P0);
        assert_eq!(alternatives, [Action::ChooseCost { choice: CostChoice::DiscardRandom }]);
        apply(&mut state, 0, alternatives[0]).unwrap();
        assert_eq!(state.available_mana(0), 0);
        assert!(state.players[0].hand.is_empty());
        assert_eq!(state.players[0].cemetery.as_slice(), &[payment]);
        assert_eq!(state.players[1].banished.as_slice(), &[mercenaries]);
    }
}

#[test]
fn deathspeaker_uses_one_cemetery_copy_and_keeps_the_original_banished() {
    let mut state = realm("Deathspeaker");
    let wizard = card("Apprentice Wizard");
    let toolbox = card("Toolbox");
    state.players[1].cemetery.extend([wizard, wizard]);
    state.players[0].spellbook.push(toolbox);
    let cast = spell(
        CastSource::BanishForCopy { owner: 1, index: 0 },
        state.players[0].avatar_unit_id,
        CastTarget::minion(surface(3)),
    );
    assert!(offered(&state, cast));
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(state.players[0].hand.as_slice(), &[toolbox]);
    assert_eq!(state.players[1].banished.as_slice(), &[wizard]);
    assert_eq!(state.players[1].cemetery.as_slice(), &[wizard]);
    assert!(!state.units.iter().any(|unit| unit.card == wizard));
    assert!(!offered(&state, cast));
    assert!(apply(&mut state, 0, cast).is_err());
}

#[test]
fn vivien_borrows_the_opposing_deathspeakers_copy() {
    for (name, silenced, legal) in [("Vivien the Enchantress", false, true), ("Vivien the Enchantress", true, false), ("Bosk Troll", false, false)] {
        let mut state = realm("Sorcerer");
        let enemy = state.unit_index(state.players[1].avatar_unit_id).unwrap();
        state.units[enemy].card = card("Deathspeaker");
        let vivien = sorcery_engine::effects::summon_token_at(&mut state, name, 0, 3, Region::Surface).unwrap();
        let slot = state.unit_index(vivien).unwrap();
        state.units[slot].silenced = silenced;
        let wizard = card("Apprentice Wizard");
        state.players[1].cemetery.extend([wizard, wizard]);
        state.players[0].spellbook.push(card("Toolbox"));
        let cast = spell(
            CastSource::BanishForCopy { owner: 1, index: 0 },
            state.players[0].avatar_unit_id,
            CastTarget::minion(surface(3)),
        );
        assert_eq!(offered(&state, cast), legal, "{name} {silenced}");
        if legal {
            apply(&mut state, 0, cast).unwrap();
            assert_eq!(state.players[1].banished.as_slice(), &[wizard]);
            assert_eq!(state.players[0].hand.as_slice(), &[card("Toolbox")]);
            assert!(!offered(&state, cast), "once each turn");
        }
    }
}

#[test]
fn deathspeaker_simulacrum_uses_the_selected_minions_genesis_before_banishment() {
    let mut state = realm("Deathspeaker");
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let simulacrum = card("Selfsame Simulacrum");
    let wizard =
        summon_token_at(&mut state, "Apprentice Wizard", 1, 3, Region::Surface).unwrap();
    let soldier = summon_token_at(&mut state, "Foot Soldier", 0, 4, Region::Surface).unwrap();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Chains of Prometheus"),
        owner: 0,
        controller: 0,
        sq: 3,
        region: Region::Surface,
        carried_by: None,
        facing: 0,
        tapped: false,
    });
    let drawn = card("Toolbox");
    state.players[1].cemetery.extend([simulacrum; 2]);
    state.players[0].spellbook.push(drawn);
    let cast = spell(
        CastSource::BanishForCopy { owner: 1, index: 0 },
        state.players[0].avatar_unit_id,
        CastTarget::minion(surface(3)),
    );
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(state.players[1].cemetery.as_slice(), &[simulacrum]);
    assert_eq!(state.players[1].banished.as_slice(), &[simulacrum]);
    assert!(state.players[0].hand.is_empty());
    let choose = Action::ChooseEntity { entity_id: Some(wizard) };
    assert!(offered(&state, choose));
    assert!(apply(&mut state, 1, choose).is_err());
    assert!(
        apply(
            &mut state,
            0,
            Action::ChooseEntity { entity_id: Some(u16::MAX) }
        )
        .is_err()
    );

    let mut decline = state.clone();
    apply(&mut decline, 0, Action::ChooseEntity { entity_id: None }).unwrap();
    assert!(decline.players[0].hand.is_empty());
    assert!(decline.players[0].cemetery.is_empty());
    assert!(!decline.units.iter().any(|u| u.card == simulacrum));

    apply(&mut state, 0, choose).unwrap();
    let temporary = *state
        .units
        .iter()
        .find(|u| u.physical_card() == simulacrum)
        .unwrap();
    assert_eq!(
        (temporary.card, temporary.owner, temporary.controller),
        (card("Apprentice Wizard"), 0, 0)
    );
    assert!(offered(
        &state,
        Action::ChooseUnit { unit_id: soldier }
    ));
    apply(&mut state, 0, Action::ChooseUnit { unit_id: soldier }).unwrap();
    assert!(state.unit_index(temporary.id).is_none());
    assert_eq!(state.players[0].hand.as_slice(), &[drawn]);
    assert!(state.players[0].cemetery.is_empty());
    assert!(state.players[0].banished.is_empty());
    assert_eq!(state.players[1].banished.as_slice(), &[simulacrum]);
    assert_eq!(
        state
            .units
            .iter()
            .filter(|u| u.card == card("Apprentice Wizard"))
            .count(),
        1
    );
    assert!(!state.has_pending_response());
}

#[test]
fn water_omphalos_casts_its_private_simulacrum_and_keeps_the_physical_card() {
    let mut state = realm("Sorcerer");
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Pond"), 0, sq as u8));
    }
    let simulacrum = card("Selfsame Simulacrum");
    let drawn = card("Toolbox");
    state.players[0].spellbook.extend([drawn, simulacrum]);
    state.players[0].atlas.push(card("Pond"));
    state.players[1].spellbook.push(card("Bone Spear"));
    state.players[0].hand.push(card("Algor Omphalos"));
    apply(
        &mut state,
        0,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 3,
            region: Region::Surface,
        },
    )
    .unwrap();
    let holder = state.artifacts.last().unwrap().id;
    apply(&mut state, 0, Action::EndTurn).unwrap();
    apply(
        &mut state,
        1,
        Action::DrawChoice {
            deck: DeckChoice::Spellbook,
        },
    )
    .unwrap();
    apply(&mut state, 1, Action::EndTurn).unwrap();
    apply(
        &mut state,
        0,
        Action::DrawChoice {
            deck: DeckChoice::Atlas,
        },
    )
    .unwrap();
    assert_eq!(state.private_spell_at(holder, 0, 0), Some(simulacrum));
    let wizard =
        summon_token_at(&mut state, "Apprentice Wizard", 1, 3, Region::Surface).unwrap();
    let cast = spell(
        CastSource::Private(0),
        holder,
        CastTarget::minion(surface(3)),
    );
    let elsewhere = spell(
        CastSource::Private(0),
        holder,
        CastTarget::minion(surface(4)),
    );
    assert!(offered(&state, cast));
    assert!(!offered(&state, elsewhere));
    assert!(apply(&mut state, 0, elsewhere).is_err());
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(state.private_spell_at(holder, 0, 0), None);
    apply(
        &mut state,
        0,
        Action::ChooseEntity { entity_id: Some(wizard) },
    )
    .unwrap();
    let copy = *state
        .units
        .iter()
        .find(|u| u.physical_card() == simulacrum)
        .unwrap();
    assert_eq!(
        (copy.card, copy.owner, copy.controller, copy.sq),
        (card("Apprentice Wizard"), 0, 0, 3)
    );
    assert!(state.players[0].hand.contains(&drawn));
    banish_minion(&mut state, copy.id, false);
    assert_eq!(state.players[0].banished.as_slice(), &[simulacrum]);
}

#[test]
fn deathspeaker_copy_of_mephistopheles_persists_as_the_new_avatar() {
    for owner in [0, 1] {
        let mut state = realm("Deathspeaker");
        let mephistopheles = card("Mephistopheles");
        let original = *state.avatar_of(0).unwrap();
        let destination = surface(original.sq);
        let old = state.unit_index(original.id).unwrap();
        state.units[old].life = 7;
        state.players[usize::from(owner)]
            .cemetery
            .push(mephistopheles);
        let source = CastSource::BanishForCopy { owner, index: 0 };
        let caster =
            summon_token_at(&mut state, "Apprentice Wizard", 0, 4, Region::Surface).unwrap();
        let cast = spell(source, caster, CastTarget::minion(destination));
        let wrong_site = spell(source, caster, CastTarget::minion(surface(3)));
        assert!(offered(&state, cast));
        assert!(!offered(&state, wrong_site));
        let mana = state.available_mana(0);
        assert!(apply(&mut state, 0, wrong_site).is_err());

        let mut enemy_site = state.clone();
        enemy_site.sites[usize::from(destination.sq)]
            .as_mut()
            .unwrap()
            .controller = 1;
        assert!(!offered(&enemy_site, cast));
        assert!(apply(&mut enemy_site, 0, cast).is_err());
        assert_eq!(
            enemy_site.players[usize::from(owner)].cemetery.as_slice(),
            &[mephistopheles]
        );

        apply(&mut state, 0, cast).unwrap();
        assert_eq!(state.available_mana(0), mana - 6);
        assert!(state.players[usize::from(owner)].cemetery.is_empty());
        assert!(state.unit_index(original.id).is_none());
        let replacement = *state.avatar_of(0).unwrap();
        assert_eq!(
            (replacement.card, replacement.owner, replacement.controller),
            (mephistopheles, 0, 0)
        );
        assert_eq!((replacement.life, replacement.sq), (7, destination.sq));
        assert!(replacement.is_avatar);
        let count = |seat: usize, card| {
            state.players[seat]
                .banished
                .iter()
                .filter(|&&c| c == card)
                .count()
        };
        assert_eq!(count(usize::from(owner), mephistopheles), 1);
        assert_eq!(count(0, card("Deathspeaker")), 1);
        for player in [0u8, 1] {
            let viewer = player.try_into().unwrap();
            let observed = observe_for_policy(&state, viewer, &StaticScriptRegistry::build());
            assert!(
                observed
                    .units
                    .iter()
                    .find(|u| u.id == replacement.id)
                    .unwrap()
                    .copied_token
            );
        }

        banish_minion(&mut state, replacement.id, false);
        state.players[0].hand.push(card("Bull Demons of Adum"));
        let summons = Action::SummonEvil {
            source_id: replacement.id,
            hand_idx: 0,
            dest: surface(3),
        };
        assert!(offered(&state, summons));
        apply(&mut state, 0, summons).unwrap();
        apply(&mut state, 0, Action::EndTurn).unwrap();
        assert_eq!(state.avatar_of(0).unwrap().id, replacement.id);
        assert!(!state.has_pending_response());
    }
}

#[test]
fn deathspeaker_mephistopheles_retains_deaths_door_and_leaves_no_card_when_replaced() {
    let mut state = realm("Deathspeaker");
    let mephistopheles = card("Mephistopheles");
    let old = state.players[0].avatar_unit_id;
    let slot = state.unit_index(old).unwrap();
    state.units[slot].life = 0;
    state.units[slot].deaths_door = true;
    state.units[slot].door_turn = state.turn;
    let at = state.units[slot].sq;
    state.players[1].cemetery.push(mephistopheles);
    state.players[0].hand.push(mephistopheles);
    let ring = state.alloc_id();
    let caster =
        summon_token_at(&mut state, "Apprentice Wizard", 0, 4, Region::Surface).unwrap();
    state.artifacts.push(Artifact {
        id: ring,
        owner: 0,
        controller: 0,
        card: card("Ring of Morrigan"),
        sq: 4,
        region: Region::Surface,
        carried_by: Some(caster),
        facing: 0,
        tapped: false,
    });
    let cast = spell(
        CastSource::BanishForCopy { owner: 1, index: 0 },
        caster,
        CastTarget::minion(surface(at)),
    );
    let mana = state.available_mana(0);
    let mut missing_threshold = state.clone();
    missing_threshold.sites[0] = Some(Site::played(card("Valley"), 0, 0));
    assert!(!offered(&missing_threshold, cast));
    assert!(apply(&mut missing_threshold, 0, cast).is_err());
    assert_eq!(
        missing_threshold.players[1].cemetery.as_slice(),
        &[mephistopheles]
    );

    assert!(offered(&state, cast));
    apply(&mut state, 0, cast).unwrap();
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(state.avatar_of(0).unwrap().id, old);
    assert_eq!(state.players[1].banished.as_slice(), &[mephistopheles]);
    assert!(state.players[0].banished.is_empty());
    let decline = Action::ChooseTarget { target_id: None };
    assert!(offered(&state, decline));
    apply(&mut state, 0, decline).unwrap();
    let token = *state.avatar_of(0).unwrap();
    assert_ne!(token.id, old);
    assert_eq!(
        (token.life, token.deaths_door, token.door_turn),
        (0, true, state.turn)
    );

    apply(
        &mut state,
        0,
        Action::CastMinion {
            hand_idx: 0,
            sq: at,
            region: Region::Surface,
        },
    )
    .unwrap();
    assert!(state.unit_index(token.id).is_none());
    let actual = *state.avatar_of(0).unwrap();
    assert_eq!(actual.card, mephistopheles);
    assert_eq!(
        (actual.life, actual.deaths_door, actual.door_turn),
        (0, true, state.turn)
    );
    assert_eq!(state.available_mana(0), mana - 6);
    assert_eq!(
        state.players[0].banished.as_slice(),
        &[card("Deathspeaker")]
    );
    assert_eq!(state.players[1].banished.as_slice(), &[mephistopheles]);
    let view = observe_for_policy(
        &state,
        0u8.try_into().unwrap(),
        &StaticScriptRegistry::build(),
    );
    assert!(
        !view
            .units
            .iter()
            .find(|u| u.id == actual.id)
            .unwrap()
            .copied_token
    );
}

#[cfg(feature = "serde")]
#[test]
fn deathspeaker_mephistopheles_replay_keeps_the_token_and_physical_card_distinct() {
    use sorcery_engine::ecs::snapshot::{attempt, capture};
    let registry = StaticScriptRegistry::build();
    let [first, replay] = [(); 2].map(|()| {
        let mut state = realm("Deathspeaker");
        let mephistopheles = card("Mephistopheles");
        let avatar = *state.avatar_of(0).unwrap();
        state.players[1].cemetery.push(mephistopheles);
        let source = CastSource::BanishForCopy { owner: 1, index: 0 };
        let invalid = spell(source, avatar.id, CastTarget::minion(surface(3)));
        let legal = spell(source, avatar.id, CastTarget::minion(surface(avatar.sq)));
        let before = capture(&state);
        let refused = attempt(&mut state, 0, 0, invalid, &registry);
        assert_eq!(refused["snapshot"], before);
        assert_eq!(refused["result"]["variant"], "Refused");
        assert_eq!(refused["offers_before"], refused["offers"]);
        let replaced = attempt(&mut state, 1, 0, legal, &registry);
        assert_eq!(replaced["result"]["variant"], "Advanced");
        assert_eq!(replaced["boundary"], "action");
        let new = state.players[0].avatar_unit_id;
        assert_ne!(avatar.id, new);
        assert_eq!(replaced["snapshot"]["copied_tokens"][0], new);
        assert_eq!(state.players[1].banished.as_slice(), &[mephistopheles]);
        assert_eq!(
            state.players[0].banished.as_slice(),
            &[card("Deathspeaker")]
        );
        [refused, replaced]
    });
    assert_eq!(first, replay);
}

#[test]
fn ghostfire_uses_one_projectile_and_banishes_only_the_cemetery_cast() {
    let mut state = realm("Avatar of Earth");
    let ghostfire = card("Ghostfire");
    state.players[0].hand.push(ghostfire);
    let caster_id = state.players[0].avatar_unit_id;
    let hand = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: None,
    };
    let cemetery = Action::CastCemeteryMagic {
        cemetery_idx: 0,
        caster_id,
    };
    let direction = Action::ChooseDirection {
        direction: CardinalDirection::East,
    };
    apply(&mut state, 0, hand).unwrap();
    assert!(state.players[0].cemetery.is_empty());
    apply(&mut state, 0, direction).unwrap();
    assert_eq!(state.players[0].cemetery.as_slice(), &[ghostfire]);
    assert!(offered(&state, cemetery));
    apply(&mut state, 0, cemetery).unwrap();
    assert!(state.players[0].banished.is_empty());
    apply(&mut state, 0, direction).unwrap();
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(state.players[0].banished.as_slice(), &[ghostfire]);
}

#[test]
fn mephistopheles_replaces_the_avatar_and_inherits_the_life_total() {
    let mut state = realm("Avatar of Earth");
    let old = state.players[0].avatar_unit_id;
    state
        .units
        .iter_mut()
        .find(|unit| unit.id == old)
        .unwrap()
        .life = 7;
    state.players[0].hand.push(card("Mephistopheles"));
    let destination = state.avatar_of(0).unwrap().sq;
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: destination,
        region: Region::Surface,
    };
    assert!(offered(&state, cast));
    apply(&mut state, 0, cast).unwrap();
    let avatar = state.avatar_of(0).unwrap();
    assert_eq!(avatar.card, card("Mephistopheles"));
    assert_eq!((avatar.life, avatar.sq), (7, destination));
    assert!(avatar.is_avatar);
    assert!(state.unit_index(old).is_none());
    assert_eq!(
        state.players[0].banished.as_slice(),
        &[card("Avatar of Earth")]
    );
    assert!(apply(&mut state, 0, Action::AvatarDrawSite).is_err());
}

#[test]
fn omphalos_uses_its_own_drawn_spell_and_only_summons_at_its_location() {
    let mut state = realm("Avatar of Earth");
    let apprentice = card("Apprentice Wizard");
    state.players[0]
        .spellbook
        .extend([card("Toolbox"), apprentice]);
    state.players[0].hand.push(card("Char Omphalos"));
    apply(
        &mut state,
        0,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 3,
            region: Region::Surface,
        },
    )
    .unwrap();
    let omphalos = state.artifacts.last().unwrap().id;
    apply(&mut state, 0, Action::EndTurn).unwrap();
    assert_eq!(state.private_spell_at(omphalos, 0, 0), Some(apprentice));
    assert_eq!(state.private_spell_at(omphalos, 0, 1), None);
    state.active_player = 0;
    state.phase = Phase::Main;
    let source = CastSource::Private(0);
    let elsewhere = spell(source, omphalos, CastTarget::minion(surface(4)));
    assert!(!offered(&state, elsewhere));
    assert!(apply(&mut state, 0, elsewhere).is_err());
    let here = spell(source, omphalos, CastTarget::minion(surface(3)));
    assert!(offered(&state, here));
    apply(&mut state, 0, here).unwrap();
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == apprentice && unit.sq == 3)
    );
    assert_eq!(state.players[0].hand.as_slice(), &[card("Toolbox")]);
}

#[test]
fn mephistopheles_summons_once_as_an_avatar_or_a_minion_without_casting() {
    for replace in [false, true] {
        let mut s = realm("Avatar of Earth");
        let old = s.players[0].avatar_unit_id;
        let sq = s.avatar_of(0).unwrap().sq;
        let source_id = if replace {
            s.players[0].hand.push(card("Mephistopheles"));
            apply(
                &mut s,
                0,
                Action::CastMinion {
                    hand_idx: 0,
                    sq,
                    region: Region::Surface,
                },
            )
            .unwrap();
            assert_ne!(old, s.players[0].avatar_unit_id);
            s.players[0].avatar_unit_id
        } else {
            let id = summon_token_at(&mut s, "Mephistopheles", 0, sq, Region::Surface).unwrap();
            assert_eq!(s.players[0].avatar_unit_id, old);
            id
        };
        let evil = card("Bull Demons of Adum");
        s.players[0].hand.extend([evil, evil, card("Bosk Troll")]);
        let summon = |hand_idx, sq| Action::SummonEvil {
            source_id,
            hand_idx,
            dest: surface(sq),
        };
        let mana = s.available_mana(0);
        let action = summon(0, sq + 1);
        assert!(offered(&s, action));
        let mut exhausted = s.clone();
        exhausted.next_id = 0;
        assert!(!offered(&exhausted, action));
        let unchanged = format!("{exhausted:?}");
        assert!(apply(&mut exhausted, 0, action).is_err());
        assert_eq!(format!("{exhausted:?}"), unchanged);
        let before = format!("{s:?}");
        for invalid in [summon(2, sq), summon(0, sq + 2), summon(0, 255)] {
            assert!(!offered(&s, invalid));
            assert!(apply(&mut s, 0, invalid).is_err());
        }
        assert_eq!(format!("{s:?}"), before);
        apply(&mut s, 0, action).unwrap();
        assert!(s.units.iter().any(|u| u.card == evil && u.sq == sq + 1));
        assert_eq!(s.available_mana(0), mana);
        assert!(!offered(&s, action));
        assert!(apply(&mut s, 0, action).is_err());
    }
}

#[test]
fn ghostfire_reaches_its_final_zone_when_its_projectile_ends_the_game() {
    let mut state = realm("Avatar of Earth");
    let ghostfire = card("Ghostfire");
    state.players[0].cemetery.push(ghostfire);
    let caster = *state.avatar_of(0).unwrap();
    let enemy_id = state.players[1].avatar_unit_id;
    let enemy = state
        .units
        .iter_mut()
        .find(|unit| unit.id == enemy_id)
        .unwrap();
    enemy.sq = caster.sq;
    enemy.region = caster.region;
    enemy.life = 0;
    enemy.deaths_door = true;
    enemy.door_turn = 1;
    apply(
        &mut state,
        0,
        Action::CastCemeteryMagic {
            cemetery_idx: 0,
            caster_id: caster.id,
        },
    )
    .unwrap();
    apply(
        &mut state,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::East,
        },
    )
    .unwrap();
    assert_eq!(state.winner, Some(0));
    assert_eq!(state.players[0].banished.as_slice(), &[ghostfire]);
}

#[test]
fn direct_summons_can_enter_a_region_that_the_minion_could_not_be_cast_to() {
    let mut state = realm("Avatar of Earth");
    let minion = card("Field Laborers");
    state.players[1].cemetery.push(minion);
    state.players[0].hand.extend([minion, card("Raise Dead")]);
    let dest = Loc {
        sq: 3,
        region: Region::Underground,
    };
    let from_hand = Action::CastMinion {
        hand_idx: 0,
        sq: dest.sq,
        region: dest.region,
    };
    assert!(!offered(&state, from_hand));
    assert!(apply(&mut state, 0, from_hand).is_err());
    let caster_id = state.players[0].avatar_unit_id;
    apply(
        &mut state,
        0,
        Action::CastMagic {
            hand_idx: 1,
            caster_id,
            target_sq: None,
            target_unit: None,
        },
    )
    .unwrap();
    let summoned = Action::RaiseMinion { dest };
    assert!(offered(&state, summoned));
    apply(&mut state, 0, summoned).unwrap();
    assert!(!state.units.iter().any(|unit| unit.card == minion));
    assert_eq!(state.players[1].cemetery.as_slice(), &[minion]);
}

#[test]
fn deathspeaker_cannot_banish_from_a_protected_cemetery() {
    let mut s = realm("Deathspeaker");
    let wizard = card("Apprentice Wizard");
    s.players[1].cemetery.push(wizard);
    s.players[0].spellbook.push(card("Toolbox"));
    let cast = spell(
        CastSource::BanishForCopy { owner: 1, index: 0 },
        s.players[0].avatar_unit_id,
        CastTarget::minion(surface(3)),
    );
    for sq in [16, 17, 18] {
        s.sites[sq] = Some(Site::played(card("Valley"), 1, sq as u8));
    }
    s.sites[19] = Some(Site::played(card("Wormelow Tump"), 1, 19));
    assert!(!s.actions(Player::P0).contains(&cast));
    assert!(s.apply(Player::P0, cast).is_err());
    assert_eq!(s.players[1].cemetery.as_slice(), [wizard]);
    s.sites[15] = Some(Site::played(card("Mismanaged Mortuary"), 1, 15));
    assert!(s.actions(Player::P0).contains(&cast));
    s.apply(Player::P0, cast).unwrap();
    assert_eq!(s.players[1].banished, [wizard]);
}

// Craterize discards a site as an additional cost, whoever casts it.
#[test]
fn a_private_craterize_needs_a_site_to_discard() {
    for site in [false, true] {
        let mut state = realm("Avatar of Earth");
        for sq in 8..16 {
            state.sites[sq] = Some(Site::played(card("Valley"), 0, sq as u8));
        }
        state.players[0].spellbook.extend([card("Craterize"); 3]);
        state.players[0].hand.push(card("Morgana le Fay"));
        let cast = Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface };
        apply(&mut state, 0, cast).unwrap();
        state.gain_mana(0, 20);
        let unit_id = state.units.last().unwrap().id;
        apply(&mut state, 0, Action::OrderGenesis { unit_id }).unwrap();
        if site {
            state.players[0].hand.push(card("Pond"));
        }
        let casts = expand_actions_with(&state, 0, &StaticScriptRegistry::build()).into_iter()
            .filter(|action| matches!(action, Action::CastSpell { source: CastSource::Private(_), .. }))
            .collect::<Vec<_>>();
        assert_eq!(!casts.is_empty(), site);
        for cast in casts {
            apply(&mut state.clone(), 0, cast).unwrap();
        }
    }
}

/// FAQ 4040ae41-c53f-457d-ad90-c31f7b2ebf3c (Morgana le Fay): transformed, "the hand will continue to exist", but a form
/// that can't cast spells "will not be able to cast them, but if she becomes a spellcaster again she will still have
/// access to her hand". FAQ c6f4c2d1-2deb-4cc5-9353-d34bfddbfd29 says the same while she is silenced or disabled.
#[test]
fn morgana_casts_her_hand_only_while_she_is_a_spellcaster() {
    let mut state = realm("Avatar of Earth");
    state.players[0].spellbook.extend([card("Toolbox"); 3]);
    state.players[0].hand.push(card("Morgana le Fay"));
    apply(&mut state, 0, Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface }).unwrap();
    let id = state.units.iter().find(|unit| unit.card == card("Morgana le Fay")).unwrap().id;
    apply(&mut state, 0, Action::OrderGenesis { unit_id: id }).unwrap();
    let private = spell(CastSource::Private(0), id, CastTarget::Artifact(surface(2)));
    let morgana = |state: &mut GameState, change: fn(&mut sorcery_engine::state::Unit)| {
        change(state.units.iter_mut().find(|unit| unit.id == id).unwrap());
    };
    assert!(offered(&state, private));
    morgana(&mut state, |unit| unit.card = card("Frog"));
    assert!(!offered(&state, private) && apply(&mut state.clone(), 0, private).is_err(), "a Frog can't cast spells");
    assert_eq!(state.private_spell_at(id, 0, 0), Some(card("Toolbox")), "her hand still exists");
    morgana(&mut state, |unit| unit.card = card("Apprentice Wizard"));
    assert!(offered(&state, private), "another Spellcaster can");
    morgana(&mut state, |unit| (unit.card, unit.silenced) = (card("Morgana le Fay"), true));
    assert!(!offered(&state, private));
    assert_eq!(state.private_spell_at(id, 0, 0), Some(card("Toolbox")));
    morgana(&mut state, |unit| unit.silenced = false);
    apply(&mut state, 0, private).unwrap();
}
