use sorcery_engine::engine::PreventionKind;
use sorcery_engine::engine::CastSource;
use sorcery_engine::engine::ResponseTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::{
    EffectCtx, HookFn, HookKind, NoopRegistry, ScriptRegistry, SiteMovementHook,
    deal_damage_to_unit_id, summon_token_at,
};
use sorcery_engine::engine::{
    Action, DeckSpec, apply_action_without_hooks, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Aura, GameFormat, GameState, Phase, Site, Unit};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    realm_with_avatars(["Avatar of Air"; 2])
}

fn realm_with_avatars(avatars: [&str; 2]) -> GameState {
    let deck = |avatar| DeckSpec {
        avatar: card(avatar),
        spellbook: vec![],
        atlas: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        avatars.map(deck),
        17,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Spire"), 0, sq as u8));
    }
    state.players[0].hand.push(card("Zap!"));
    state
}

fn summon(state: &mut GameState, name: &str, player: u8, square: u8) -> u16 {
    summon_token_at(state, name, player, square, Region::Surface).unwrap()
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn move_avatar(state: &mut GameState, square: u8) -> u16 {
    let id = state.players[0].avatar_unit_id;
    let index = state.unit_index(id).unwrap();
    state.units[index].sq = square;
    id
}

fn zap(caster_id: u16, target_unit: u16) -> Action {
    Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: None,
        target_unit: Some(target_unit),
    }
}

fn act(state: &mut GameState, player: u8, action: Action, registry: &impl ScriptRegistry) {
    apply_action_with::<true, _>(state, player, action, registry, &mut vec![]).unwrap();
}

fn flood(state: &mut GameState) -> u16 {
    let id = state.alloc_id();
    state.auras.push(Aura {
        id,
        card: card("Flood"),
        sq_mask: bit(11) | bit(12) | bit(16) | bit(17),
        controller: 0,
        owner: 0,
        entered_turn: 1,
        entered_at: 0,
        border: None,
        mesmerism: None,
        animation: None,
        copied_from: None,
    });
    id
}

fn open_dodge_roll(state: &mut GameState) -> u16 {
    for sq in [0, 1] {
        state.sites[sq] = Some(Site::played(card("Pond"), 1, sq as u8));
    }
    state.players[1].hand.push(card("Dodge Roll"));
    let attacker = summon(state, "Bosk Troll", 0, 3);
    let target = summon(state, "Foot Soldier", 1, 3);
    let index = state.unit_index(attacker).unwrap();
    state.units[index].entered_turn = 1;
    act(
        state,
        0,
        Action::AttackUnit {
            attacker_id: attacker,
            target_id: target,
        },
        &NoopRegistry,
    );
    target
}

fn dodge_roll(caster_id: u16) -> Action {
    Action::CastResponse { source: CastSource::Hand(0), caster_id, target: ResponseTarget::AttackedAlly }
}

struct OpensAttack {
    cast_in_hook: bool,
}

impl ScriptRegistry for OpensAttack {
    fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
        fn open_attack(
            state: &mut GameState,
            site: Site,
            id: u16,
            from: Option<Loc>,
            to: Loc,
        ) -> bool {
            let mover = unit(state, id);
            if from.is_none()
                || to.sq != 7
                || site.sq != 7
                || mover.controller != 1
                || mover.card != card_by_name("Sturmgeist").unwrap()
            {
                return false;
            }
            let attacker_id = state
                .units
                .iter()
                .find(|unit| unit.controller == 0 && unit.sq == 3)
                .unwrap()
                .id;
            let target_id = state
                .units
                .iter()
                .find(|unit| unit.controller == 1 && unit.sq == 3)
                .unwrap()
                .id;
            apply_action_without_hooks(
                state,
                0,
                Action::AttackUnit {
                    attacker_id,
                    target_id,
                },
            )
            .unwrap();
            true
        }
        fn attack(state: &mut GameState, site: Site, id: u16, from: Option<Loc>, to: Loc, _: bool) {
            open_attack(state, site, id, from, to);
        }
        fn attack_and_cast(
            state: &mut GameState,
            site: Site,
            id: u16,
            from: Option<Loc>,
            to: Loc,
            _: bool,
        ) {
            if open_attack(state, site, id, from, to) {
                let caster = state.players[1].avatar_unit_id;
                apply_action_without_hooks(state, 1, dodge_roll(caster)).unwrap();
            }
        }
        (card.def().name == "Spire").then_some(if self.cast_in_hook {
            attack_and_cast
        } else {
            attack
        })
    }
}

#[test]
fn nested_dodge_roll_preserves_the_outer_paid_cast_through_return_and_game_over() {
    for cast_in_hook in [false, true] {
        check_nested_dodge_roll(&OpensAttack { cast_in_hook });
    }
}

fn check_nested_dodge_roll(registry: &OpensAttack) {
    #[cfg(feature = "ecs-replay")]
    let mut expected_child = None;
    for _ in 0..(1 + usize::from(cfg!(feature = "ecs-replay"))) {
        let mut state = realm();
        let outer_caster = move_avatar(&mut state, 7);
        let child_caster = state.players[1].avatar_unit_id;
        let outer = summon(&mut state, "Sturmgeist", 1, 6);
        let outer_second = summon(&mut state, "Sturmgeist", 1, 7);
        let left = summon(&mut state, "Sturmgeist", 0, 16);
        let right = summon(&mut state, "Sturmgeist", 0, 18);
        let attacker = summon(&mut state, "Bosk Troll", 0, 3);
        let attacker_slot = state.unit_index(attacker).unwrap();
        state.units[attacker_slot].entered_turn = 1;
        summon(&mut state, "Foot Soldier", 1, 3);
        let victim = summon(&mut state, "Atlas Wanderers", 1, 19);
        for sq in [0, 1] {
            state.sites[sq] = Some(Site::played(card("Pond"), 1, sq as u8));
        }
        state.players[1].hand.push(card("Dodge Roll"));

        let zap = Action::CastMagic {
            hand_idx: 0,
            caster_id: outer_caster,
            target_sq: Some(19),
            target_unit: Some(victim),
        };
        assert!(expand_actions_with(&state, 0, registry).contains(&zap));
        let mut outer_trace = vec![];
        apply_action_with::<true, _>(&mut state, 0, zap, registry, &mut outer_trace).unwrap();
        let outer_order =
            [outer, outer_second].map(|source_id| Action::OrderCastReaction { source_id });
        assert_eq!(expand_actions_with(&state, 1, registry), outer_order);
        apply_action_with::<true, _>(&mut state, 1, outer_order[0], registry, &mut outer_trace)
            .unwrap();
        assert!(outer_trace.iter().any(
            |hit| matches!(hit.hook_kind, HookKind::MovementStep { mover, .. } if mover == outer)
        ));
        assert_eq!(state.action_player(), u8::from(!registry.cast_in_hook));
        assert!(state.players[0].hand.is_empty());
        assert!(state.players[0].cemetery.is_empty());
        assert_eq!(unit(&state, victim).damage, 0);

        for terminal in [false, true] {
            let mut branch = state.clone();
            if terminal {
                let slot = branch.unit_index(child_caster).unwrap();
                branch.units[slot].life = 0;
                branch.units[slot].deaths_door = true;
                branch.units[slot].door_turn = 2;
            }
            if !registry.cast_in_hook {
                let roll = dodge_roll(child_caster);
                assert!(expand_actions_with(&branch, 1, registry).contains(&roll));
                act(&mut branch, 1, roll, registry);
            }
            let order = [left, right].map(|source_id| Action::OrderCastReaction { source_id });
            assert_eq!(expand_actions_with(&branch, 0, registry), order);
            assert!(expand_actions_with(&branch, 1, registry).is_empty());
            let before = format!("{branch:?}");
            assert!(
                apply_action_with::<true, _>(&mut branch, 1, order[0], registry, &mut vec![])
                    .is_err()
            );
            assert_eq!(format!("{branch:?}"), before);
            #[cfg(feature = "ecs-replay")]
            if !terminal {
                let raw = sorcery_engine::ecs::snapshot::capture(&branch);
                let [parent] = raw["cast_reaction_parents"].as_array().unwrap().as_slice() else {
                    panic!("one suspended parent cast")
                };
                let outer_frame = &parent["progress"]["frames"]["root"];
                let child_frame = &raw["cast_reactions"]["progress"]["frames"]["root"];
                assert!(!outer_frame.is_null() && !child_frame.is_null());
                assert_ne!(outer_frame, child_frame);
                let child = raw;
                if let Some(expected) = &expected_child {
                    assert_eq!(&child, expected);
                } else {
                    expected_child = Some(child);
                }
            }

            let seed = branch.seed;
            let mut trace = vec![];
            apply_action_with::<true, _>(&mut branch, 0, order[0], registry, &mut trace).unwrap();
            assert!(trace.iter().any(
                |hit| matches!(hit.hook_kind, HookKind::MovementStep { mover, .. } if mover == left)
            ));
            if terminal {
                assert_eq!(branch.phase, Phase::Over);
                assert_eq!(unit(&branch, victim).damage, 0);
                assert_eq!(branch.seed, seed);
                let settled = format!("{branch:?}");
                let mut refused = Vec::new();
                assert!(apply_action_with::<true, _>(&mut branch, 0, order[0], registry, &mut refused).is_err());
                assert!(refused.is_empty());
                assert_eq!(format!("{branch:?}"), settled);
                assert!(branch.players.iter().all(|p| !p.hand.contains(&card("Zap!")) && !p.hand.contains(&card("Dodge Roll"))));
            } else {
                let dodge = Action::Evade {
                    dest: Some(Loc {
                        sq: 4,
                        region: Region::Surface,
                    }),
                };
                assert!(expand_actions_with(&branch, 1, registry).contains(&dodge));
                assert!(branch.players[0].cemetery.is_empty());
                assert_eq!(unit(&branch, victim).damage, 0);
                let mut landed = vec![];
                apply_action_with::<true, _>(&mut branch, 1, dodge, registry, &mut landed).unwrap();
                assert_eq!(unit(&branch, victim).damage, 1);
                assert_eq!(
                    landed
                        .iter()
                        .filter(|hit| hit.card == card("Zap!") && hit.hook_kind == HookKind::Cast)
                        .count(),
                    1
                );
            }
            assert_eq!(branch.players[0].cemetery.as_slice(), [card("Zap!")]);
            assert_eq!(branch.players[1].cemetery.as_slice(), [card("Dodge Roll")]);
            assert!(!branch.has_pending_response());
        }
    }
}

#[test]
fn active_enchantress_binds_after_sturmgeist_order_and_resolves_after_strikes() {
    let mut state = realm_with_avatars(["Enchantress", "Avatar of Air"]);
    let caster = summon(&mut state, "Apprentice Wizard", 0, 7);
    let first = summon(&mut state, "Sturmgeist", 1, 6);
    let second = summon(&mut state, "Sturmgeist", 1, 8);
    let target = summon(&mut state, "Bosk Troll", 1, 19);
    let aura = flood(&mut state);
    let animate = Action::AnimateAura {
        aura_id: Some(aura),
    };
    act(&mut state, 0, zap(caster, target), &NoopRegistry);
    assert_eq!(state.action_player(), 1);
    assert!(state.unit_index(aura).is_none());
    assert_eq!(
        expand_actions_with(&state, 1, &NoopRegistry),
        [first, second].map(|source_id| Action::OrderCastReaction { source_id })
    );
    act(
        &mut state,
        1,
        Action::OrderCastReaction { source_id: first },
        &NoopRegistry,
    );
    assert_eq!(unit(&state, first).sq, 6);
    assert_eq!(state.action_player(), 0);
    act(&mut state, 0, animate, &NoopRegistry);
    assert!(state.unit_index(caster).is_none());
    assert!(state.unit_index(aura).is_some());
    assert_eq!(unit(&state, first).sq, 7);
    assert_eq!(unit(&state, second).sq, 8);
    assert_eq!(unit(&state, target).damage, 0);
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        [card("Apprentice Wizard"), card("Zap!")]
    );
}

#[test]
fn nonactive_enchantress_resolves_after_order_declaration_and_before_sturmgeist_strikes() {
    #[cfg(feature = "ecs-replay")]
    let mut expected_pause = None;
    for _ in 0..(1 + usize::from(cfg!(feature = "ecs-replay"))) {
        let mut state = realm_with_avatars(["Avatar of Air", "Enchantress"]);
        let caster = state.players[1].avatar_unit_id;
        let index = state.unit_index(caster).unwrap();
        state.units[index].sq = 7;
        let first = summon(&mut state, "Sturmgeist", 0, 6);
        let second = summon(&mut state, "Sturmgeist", 0, 8);
        let aura = flood(&mut state);
        let target = open_dodge_roll(&mut state);
        act(&mut state, 1, dodge_roll(caster), &NoopRegistry);
        assert_eq!(state.action_player(), 1);
        assert_eq!(unit(&state, first).sq, 6);
        assert_eq!(unit(&state, second).sq, 8);
        #[cfg(feature = "ecs-replay")]
        {
            let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
            if let Some(expected) = &expected_pause {
                let difference = sorcery_engine::ecs::snapshot::first_difference(expected, &snapshot);
                assert!(difference.is_none(), "Frames {difference:?}");
            } else {
                expected_pause = Some(snapshot);
            }
        }
        let animate = Action::AnimateAura {
            aura_id: Some(aura),
        };
        act(&mut state, 1, animate, &NoopRegistry);
        assert!(state.unit_index(aura).is_none());
        assert_eq!(state.action_player(), 0);
        assert_eq!(
            expand_actions_with(&state, 0, &NoopRegistry),
            [first, second].map(|source_id| Action::OrderCastReaction { source_id })
        );
        let mut trace = Vec::new();
        apply_action_with::<true, _>(&mut state, 0,
            Action::OrderCastReaction { source_id: second }, &NoopRegistry, &mut trace).unwrap();
        assert_eq!(trace[0].card, card("Enchantress"));
        assert!(state.unit_index(aura).is_some());
        assert_eq!(unit(&state, caster).life, 14);
        assert_eq!(unit(&state, first).sq, 7);
        assert_eq!(unit(&state, second).sq, 7);
        assert!(state.players[1].cemetery.is_empty());
        let dest = Loc {
            sq: 4,
            region: Region::Surface,
        };
        act(
            &mut state,
            1,
            Action::Evade { dest: Some(dest) },
            &NoopRegistry,
        );
        assert_eq!(unit(&state, target).sq, dest.sq);
        assert_eq!(state.players[1].cemetery.as_slice(), [card("Dodge Roll")]);
    }
}

#[test]
fn losing_the_dodge_roll_caster_discards_the_spell_and_returns_to_combat() {
    let mut state = realm();
    let caster = summon(&mut state, "Apprentice Wizard", 1, 7);
    let geist = summon(&mut state, "Sturmgeist", 0, 6);
    let target = open_dodge_roll(&mut state);
    act(&mut state, 1, dodge_roll(caster), &NoopRegistry);
    assert_eq!(unit(&state, geist).sq, 7);
    assert!(state.unit_index(caster).is_none());
    assert_eq!(state.players[1].hand.as_slice(), []);
    assert_eq!(
        state.players[1]
            .cemetery
            .iter()
            .filter(|&&card_id| card_id == card("Dodge Roll"))
            .count(),
        1
    );
    assert!(
        !expand_actions_with(&state, 1, &NoopRegistry)
            .iter()
            .any(|action| matches!(action, Action::Evade { .. }))
    );
    assert!(
        state
            .unit_index(target)
            .is_none_or(|index| state.units[index].sq == 3)
    );
}

#[test]
fn lethal_dodge_roll_reaction_closes_the_attack_and_finalizes_the_spell() {
    let mut state = realm();
    let caster = state.players[1].avatar_unit_id;
    let index = state.unit_index(caster).unwrap();
    state.units[index].sq = 7;
    state.units[index].life = 0;
    state.units[index].deaths_door = true;
    state.units[index].door_turn = 1;
    summon(&mut state, "Sturmgeist", 0, 6);
    let target = open_dodge_roll(&mut state);
    act(&mut state, 1, dodge_roll(caster), &NoopRegistry);
    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.winner, Some(0));
    assert_eq!(unit(&state, target).damage, 0);
    assert_eq!(state.players[1].cemetery.as_slice(), [card("Dodge Roll")]);
    assert!(!state.has_pending_response());
}

#[test]
fn sturmgeist_cancels_paid_magic_when_its_caster_dies_before_resolution() {
    let mut state = realm();
    let caster = summon(&mut state, "Apprentice Wizard", 0, 7);
    let spirit = summon(&mut state, "Sturmgeist", 1, 6);
    let target = summon(&mut state, "Bosk Troll", 1, 19);
    let before = state.available_mana(0);
    act(&mut state, 0, zap(caster, target), &NoopRegistry);
    assert!(state.players[0].hand.is_empty());
    assert_eq!(state.available_mana(0), before - 1);
    assert_eq!(unit(&state, spirit).sq, 7);
    assert!(state.unit_index(caster).is_none());
    assert_eq!(unit(&state, target).damage, 0);
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        [card("Apprentice Wizard"), card("Zap!")]
    );
    assert!(!state.has_pending_response());
}

#[test]
fn a_terminal_cast_reaction_discards_the_paid_spell_once() {
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    let index = state.unit_index(caster).unwrap();
    state.units[index].life = 0;
    state.units[index].deaths_door = true;
    state.units[index].door_turn = 1;
    summon(&mut state, "Sturmgeist", 1, 6);
    let target = summon(&mut state, "Bosk Troll", 1, 19);

    act(&mut state, 0, zap(caster, target), &NoopRegistry);

    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.winner, Some(1));
    assert_eq!(unit(&state, target).damage, 0);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Zap!")]);
    assert!(!state.has_pending_response());
}

#[test]
fn simultaneous_cast_reactions_keep_order_and_step_choices_with_their_controller() {
    let mut state = realm();
    let caster = move_avatar(&mut state, 13);
    let first = summon(&mut state, "Sturmgeist", 1, 0);
    let second = summon(&mut state, "Sturmgeist", 1, 17);
    let target = summon(&mut state, "Bosk Troll", 1, 19);
    act(&mut state, 0, zap(caster, target), &NoopRegistry);
    let offers = [first, second].map(|source_id| Action::OrderCastReaction { source_id });
    assert_eq!(expand_actions_with(&state, 1, &NoopRegistry), offers);
    assert!(expand_actions_with(&state, 0, &NoopRegistry).is_empty());
    assert_eq!(
        observe_for_policy(&state, 1u8.try_into().unwrap(), &NoopRegistry).visible_choices,
        offers
    );
    act(&mut state, 1, offers[0], &NoopRegistry);
    let steps = expand_actions_with(&state, 1, &NoopRegistry);
    assert!(steps.len() > 1);
    assert!(
        steps
            .iter()
            .all(|action| matches!(action, Action::ChooseStep { .. }))
    );
    let decline = Action::ChooseStep { dest: None };
    assert!(!steps.contains(&decline));
    assert!(apply_action_with::<false, _>(&mut state, 1, decline, &NoopRegistry, &mut vec![]).is_err());
    let forged = Action::ChooseStep { dest: Some(Loc {
            sq: 19,
            region: Region::Surface,
        }) };
    assert!(
        apply_action_with::<false, _>(&mut state, 1, forged, &NoopRegistry, &mut vec![])
            .is_err()
    );
    assert_eq!(expand_actions_with(&state, 1, &NoopRegistry), steps);
    assert_eq!(unit(&state, target).damage, 0);

    for step in steps {
        let mut branch = state.clone();
        let Action::ChooseStep { dest: Some(dest) } = step else {
            unreachable!()
        };
        act(&mut branch, 1, step, &NoopRegistry);
        assert_eq!(unit(&branch, first).sq, dest.sq);
        assert_eq!(unit(&branch, second).sq, 13);
        assert_eq!(unit(&branch, target).damage, 1);
        assert_eq!(branch.players[0].cemetery.as_slice(), [card("Zap!")]);
    }
}

#[test]
fn arrival_deathrites_interrupt_the_reaction_before_the_original_spell() {
    struct Registry;
    impl ScriptRegistry for Registry {
        fn site_movement(&self, source: CardId) -> Option<SiteMovementHook> {
            fn arrival(
                state: &mut GameState,
                site: Site,
                _: u16,
                from: Option<Loc>,
                to: Loc,
                _: bool,
            ) {
                if from.is_none() || site.sq != to.sq {
                    return;
                }
                let victims: Vec<_> = state
                    .units
                    .iter()
                    .filter(|unit| unit.card == card("Apprentice Wizard"))
                    .map(|unit| unit.id)
                    .collect();
                for id in victims {
                    deal_damage_to_unit_id(state, id, 3);
                }
            }
            (source == card("Briar Patch")).then_some(arrival)
        }
        fn deathrite(&self, source: CardId) -> Option<HookFn> {
            fn noop(_: &mut GameState, _: &EffectCtx) {}
            (source == card("Apprentice Wizard")).then_some(noop)
        }
    }
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    state.sites[7] = Some(Site::played(card("Briar Patch"), 0, 7));
    let spirit = summon(&mut state, "Sturmgeist", 1, 6);
    let victims = [0, 4].map(|sq| summon(&mut state, "Apprentice Wizard", 1, sq));
    let target = summon(&mut state, "Bosk Troll", 1, 19);
    let life = unit(&state, caster).life;
    act(&mut state, 0, zap(caster, target), &Registry);
    assert_eq!(unit(&state, spirit).sq, 7);
    assert_eq!(unit(&state, caster).life, life);
    assert_eq!(unit(&state, target).damage, 0);
    assert!(state.players[0].cemetery.is_empty());
    assert_eq!(
        expand_actions_with(&state, 1, &Registry),
        victims.map(|unit_id| Action::OrderDeathrite { unit_id })
    );
    act(
        &mut state,
        1,
        Action::OrderDeathrite {
            unit_id: victims[1],
        },
        &Registry,
    );
    assert_eq!(unit(&state, caster).life, life - 3);
    assert_eq!(unit(&state, target).damage, 1);
    assert_eq!(state.players[0].cemetery.as_slice(), [card("Zap!")]);
    assert!(!state.has_pending_response());
}

fn attach_ring(state: &mut GameState, bearer: u16) -> u16 {
    let unit = *unit(state, bearer);
    let id = state.alloc_id();
    state.artifacts.push(sorcery_engine::state::Artifact {
        id,
        card: card("Ring of Morrigan"),
        owner: unit.owner,
        controller: unit.controller,
        sq: unit.sq,
        region: unit.region,
        carried_by: Some(bearer),
        tapped: false,
        facing: 0,
    });
    id
}

fn ring_target(target: u16) -> Action {
    Action::ChooseTarget {
        target_id: Some(target),
    }
}

#[test]
fn ring_binds_a_nearby_target_before_the_spell_and_heals_only_when_damage_lands() {
    for ward in [false, true] {
        let mut state = realm();
        let caster = move_avatar(&mut state, 7);
        attach_ring(&mut state, caster);
        let caster_slot = state.unit_index(caster).unwrap();
        state.units[caster_slot].life = 10;
        let victim = summon(&mut state, "Bosk Troll", 1, 8);
        let far = summon(&mut state, "Bosk Troll", 1, 19);
        let subterranean = summon(&mut state, "Bosk Troll", 1, 7);
        let index = state.unit_index(subterranean).unwrap();
        state.units[index].region = Region::Underground;
        let index = state.unit_index(victim).unwrap();
        state.units[index].ward = ward;
        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: Some(8),
            target_unit: Some(victim),
        };
        assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&cast));
        act(&mut state, 0, cast, &NoopRegistry);
        let offers = expand_actions_with(&state, 0, &NoopRegistry);
        let refuse = Action::ChooseTarget { target_id: None };
        assert_eq!(state.pending_choice_source(0, refuse), Some(card("Ring of Morrigan")));
        assert_eq!(state.pending_choice_source(0, ring_target(far)), None);
        assert!(offers.contains(&ring_target(victim)));
        assert!(offers.contains(&refuse));
        assert!(!offers.contains(&ring_target(far)));
        assert!(!offers.contains(&ring_target(subterranean)));
        assert!(expand_actions_with(&state, 1, &NoopRegistry).is_empty());
        assert_eq!(unit(&state, victim).damage, 0);
        assert!(state.players[0].hand.is_empty());
        assert!(state.players[0].cemetery.is_empty());
        assert!(apply_action_without_hooks(&mut state, 0, ring_target(far)).is_err());
        let mut declined = state.clone();
        act(&mut declined, 0, refuse, &NoopRegistry);
        assert_eq!(declined.avatar_of(0).unwrap().life, 10);
        assert_eq!(unit(&declined, victim).damage, i16::from(!ward));

        let mut hits = vec![];
        apply_action_with::<true, _>(
            &mut state,
            0,
            ring_target(victim),
            &NoopRegistry,
            &mut hits,
        )
        .unwrap();
        assert_eq!(hits[0].card, card("Ring of Morrigan"));
        assert_eq!(state.avatar_of(0).unwrap().life, 10 + i16::from(!ward));
        assert_eq!(unit(&state, victim).damage, if ward { 1 } else { 2 });
        assert!(!unit(&state, victim).ward);
        assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
    }
}

struct RingDeathrite;

impl ScriptRegistry for RingDeathrite {
    fn deathrite(&self, card: CardId) -> Option<HookFn> {
        fn spawn(state: &mut GameState, ctx: &EffectCtx) {
            summon(state, "Field Laborers", ctx.controller, ctx.sq);
        }
        (card.def().name == "Field Laborers").then_some(spawn)
    }
}

#[test]
fn ring_waits_for_redirect_and_prevention_and_only_heals_on_its_bound_target() {
    use sorcery_engine::engine::{DamagePrevention, DamageRedirect};
    for protected in [false, true] {
        let mut state = realm();
        let caster = move_avatar(&mut state, 7);
        let slot = state.unit_index(caster).unwrap();
        state.units[slot].life = 10;
        attach_ring(&mut state, caster);
        let queen = summon(&mut state, "Queen Guinevere", 1, 8);
        let guard = summon(&mut state, "Royal Bodyguard", 1, 9);
        let zap_target = summon(&mut state, "Bosk Troll", 1, 6);
        if protected {
            let slot = state.unit_index(guard).unwrap();
            state.units[slot].ward = true;
            let id = state.alloc_id();
            state.artifacts.push(sorcery_engine::state::Artifact {
                id,
                card: card("Plate of the Whale"),
                owner: 1,
                controller: 1,
                sq: 9,
                region: Region::Surface,
                carried_by: Some(guard),
                tapped: false,
                facing: 0,
            });
        }
        let cast = zap(caster, zap_target);
        act(&mut state, 0, cast, &NoopRegistry);
        act(&mut state, 0, ring_target(queen), &NoopRegistry);
        let redirect = Action::ChooseDamageRedirect {
            from: queen,
            choice: Some(DamageRedirect::Printed { unit_id: guard }),
        };
        let keep = Action::ChooseDamageRedirect {
            from: queen,
            choice: None,
        };
        assert_eq!(
            expand_actions_with(&state, 1, &NoopRegistry),
            [redirect, keep]
        );
        assert!(state.players[0].cemetery.is_empty());
        assert_eq!(unit(&state, zap_target).damage, 0);

        let mut direct = state.clone();
        act(&mut direct, 1, keep, &NoopRegistry);
        assert!(direct.unit_index(queen).is_none());
        assert_eq!(direct.avatar_of(0).unwrap().life, 11);
        assert_eq!(unit(&direct, zap_target).damage, 1);

        act(&mut state, 1, redirect, &NoopRegistry);
        if protected {
            let consume =
                [DamagePrevention::Spend(PreventionKind::Bearer), DamagePrevention::Ward].map(|effect| {
                    Action::ChooseDamagePrevention {
                        unit_id: guard,
                        effect,
                    }
                });
            assert_eq!(expand_actions_with(&state, 1, &NoopRegistry), consume);
            assert!(state.players[0].cemetery.is_empty());
            assert_eq!(unit(&state, zap_target).damage, 0);
            act(&mut state, 1, consume[0], &NoopRegistry);
            assert!(unit(&state, guard).ward);
        }
        assert_eq!(unit(&state, queen).damage, 0);
        assert_eq!(unit(&state, guard).damage, i16::from(!protected));
        assert_eq!(state.avatar_of(0).unwrap().life, 10);
        assert_eq!(unit(&state, zap_target).damage, 1);
        assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
        assert!(!state.has_pending_response());
    }
}

#[test]
fn poisonous_dagger_makes_the_ring_bearers_damage_lethal() {
    use sorcery_engine::cards::Keywords;
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    let slot = state.unit_index(caster).unwrap();
    state.units[slot].life = 10;
    state.players[0]
        .hand
        .splice(0..0, [card("Poisonous Dagger"), card("Ring of Morrigan")]);
    let equip = Action::CastCarriedArtifact {
        hand_idx: 0,
        unit_id: caster,
    };
    for _ in 0..2 {
        assert!(expand_actions_with(&state, 0, &NoopRegistry).contains(&equip));
        act(&mut state, 0, equip, &NoopRegistry);
    }
    assert!(
        state
            .unit_keywords(unit(&state, caster))
            .has(Keywords::LETHAL)
    );
    let victim = summon(&mut state, "Bosk Troll", 1, 8);
    let other = summon(&mut state, "Bosk Troll", 1, 6);
    act(&mut state, 0, zap(caster, other), &NoopRegistry);
    act(&mut state, 0, ring_target(victim), &NoopRegistry);
    assert!(state.unit_index(victim).is_none());
    assert_eq!(state.avatar_of(0).unwrap().life, 11);
    assert_eq!(unit(&state, other).damage, 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
}

/// Ring of Morrigan: "Whenever this unit casts a spell, they may deal 1 damage", so the bearer deals it.
/// Panpipes of Pnom: "Damage caused by nearby units is increased to 2."
#[test]
fn panpipes_of_pnom_raises_the_ring_bearers_damage() {
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    attach_ring(&mut state, caster);
    let victim = summon(&mut state, "Bosk Troll", 1, 8);
    let other = summon(&mut state, "Bosk Troll", 1, 6);
    let id = attach_ring(&mut state, caster);
    let pipes = state.artifacts.iter_mut().find(|artifact| artifact.id == id).unwrap();
    (pipes.card, pipes.carried_by) = (card("Panpipes of Pnom"), None);
    act(&mut state, 0, zap(caster, other), &NoopRegistry);
    act(&mut state, 0, ring_target(victim), &NoopRegistry);
    assert_eq!(unit(&state, victim).damage, 2);
}

#[test]
fn ring_settles_a_death_from_lost_ward_before_the_paid_magic() {
    struct WardOnDeath;
    impl ScriptRegistry for WardOnDeath {
        fn deathrite(&self, source: CardId) -> Option<HookFn> {
            (source == card("Angel Ascendant")).then_some(
                |state: &mut GameState, _ctx: &EffectCtx| {
                    let troll = state
                        .units
                        .iter_mut()
                        .find(|unit| unit.card == card("Bosk Troll"))
                        .unwrap();
                    troll.ward = true;
                },
            )
        }
    }
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    attach_ring(&mut state, caster);
    let angel = summon(&mut state, "Angel Ascendant", 1, 8);
    let troll = summon(&mut state, "Bosk Troll", 1, 6);
    let index = state.unit_index(angel).unwrap();
    let base = i16::from(card("Angel Ascendant").def().defence.unwrap());
    state.units[index].ward = true;
    state.units[index].damage = base;
    assert!(state.unit_defence(unit(&state, angel)) > base);
    act(&mut state, 0, zap(caster, troll), &WardOnDeath);
    act(&mut state, 0, ring_target(angel), &WardOnDeath);
    assert!(state.unit_index(angel).is_none());
    assert_eq!(unit(&state, troll).damage, 0);
    assert!(!unit(&state, troll).ward);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
}

#[test]
fn ring_resolves_before_a_permanent_enters_and_renews_the_paid_entry_after_deathrites() {
    let mut state = realm();
    let caster = move_avatar(&mut state, 7);
    attach_ring(&mut state, caster);
    let sturmgeist = summon(&mut state, "Sturmgeist", 1, 6);
    let victim = summon(&mut state, "Field Laborers", 1, 8);
    let victim_slot = state.unit_index(victim).unwrap();
    state.units[victim_slot].damage = 1;
    state.players[0].hand[0] = card("Plumed Pegasus");
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 8,
        region: Region::Surface,
    };
    assert!(expand_actions_with(&state, 0, &RingDeathrite).contains(&cast));
    let id_at_payment = state.next_id;
    act(&mut state, 0, cast, &RingDeathrite);
    assert!(state.players[0].hand.is_empty());
    assert!(
        state
            .units
            .iter()
            .all(|unit| unit.card != card("Plumed Pegasus"))
    );
    act(&mut state, 0, ring_target(victim), &RingDeathrite);
    assert_eq!(unit(&state, sturmgeist).sq, 6);
    assert!(state.unit_index(victim).is_none());
    assert_eq!(unit(&state, id_at_payment).card, card("Field Laborers"));
    let summoned = unit(&state, id_at_payment + 1);
    assert_eq!(summoned.card, card("Plumed Pegasus"));
    assert_eq!(summoned.sq, 8);
}

#[test]
fn ring_and_enchantress_bind_before_an_opposing_sturmgeist_can_remove_the_bearer() {
    let mut state = realm_with_avatars(["Enchantress", "Avatar of Air"]);
    let caster = summon(&mut state, "Apprentice Wizard", 0, 7);
    let avatar = state.players[0].avatar_unit_id;
    let ring = attach_ring(&mut state, caster);
    let aura = flood(&mut state);
    let first = summon(&mut state, "Sturmgeist", 1, 6);
    let second = summon(&mut state, "Sturmgeist", 1, 8);
    let target = summon(&mut state, "Bosk Troll", 1, 19);
    act(&mut state, 0, zap(caster, target), &NoopRegistry);
    let enemy_order = [first, second].map(|source_id| Action::OrderCastReaction { source_id });
    assert_eq!(expand_actions_with(&state, 1, &NoopRegistry), enemy_order);
    act(&mut state, 1, enemy_order[0], &NoopRegistry);
    assert_eq!(unit(&state, first).sq, 6);
    let own_order = [avatar, ring].map(|source_id| Action::OrderCastReaction { source_id });
    assert_eq!(expand_actions_with(&state, 0, &NoopRegistry), own_order);
    act(&mut state, 0, own_order[1], &NoopRegistry);
    act(&mut state, 0, ring_target(first), &NoopRegistry);
    assert!(state.unit_index(caster).is_some());
    let mut hits = vec![];
    apply_action_with::<true, _>(&mut state, 0, Action::AnimateAura { aura_id: Some(aura) },
        &NoopRegistry, &mut hits).unwrap();
    assert!(hits.iter().all(|hit| hit.card != card("Ring of Morrigan")));
    assert_eq!(unit(&state, first).damage, 0);
    assert!(state.unit_index(caster).is_none());
    assert!(state.unit_index(aura).is_some());
}

#[test]
fn ring_rechecks_the_bound_unit_after_a_nested_move() {
    let mut state = realm_with_avatars(["Enchantress", "Avatar of Air"]);
    let caster = move_avatar(&mut state, 7);
    let ring = attach_ring(&mut state, caster);
    flood(&mut state);
    let victim = summon(&mut state, "Bosk Troll", 1, 8);
    let replacement = summon(&mut state, "Bosk Troll", 1, 18);
    let spell_target = summon(&mut state, "Bosk Troll", 1, 19);
    act(&mut state, 0, zap(caster, spell_target), &NoopRegistry);
    act(&mut state, 0, Action::OrderCastReaction { source_id: ring }, &NoopRegistry);
    act(&mut state, 0, ring_target(victim), &NoopRegistry);

    for (destination, expected) in [(6, 1), (17, 0)] {
        let mut branch = state.clone();
        // Model intervening movement while Enchantress still needs a declaration.
        let moved = branch.unit_index(victim).unwrap();
        let substitute = branch.unit_index(replacement).unwrap();
        branch.units[moved].sq = destination;
        branch.units[substitute].sq = 8;
        let mut hits = Vec::new();
        apply_action_with::<true, _>(&mut branch, 0, Action::AnimateAura { aura_id: None },
            &NoopRegistry, &mut hits).unwrap();
        assert_eq!(unit(&branch, replacement).damage, 0);
        assert_eq!(unit(&branch, victim).damage, expected);
        assert_eq!(hits.iter().any(|hit| hit.card == card("Ring of Morrigan")), expected == 1);
        assert!(branch.players[0].cemetery.contains(&card("Zap!")));
        assert!(!branch.has_pending_response());
    }
}
