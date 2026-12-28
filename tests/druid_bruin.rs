use sorcery_engine::engine::PreventionKind;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::HandChoice;
use sorcery_engine::engine::MinionCost;
use sorcery_engine::engine::MovementTarget;
use sorcery_engine::engine::ResponseTarget;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, Elements, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::{
    HookKind, ScriptRegistry, SiteMovementHook, TraceHit, deal_damage_to_unit_id, summon_token_at,
};
use sorcery_engine::engine::{
    Action, AttackTarget, CardinalDirection, CastSource, CastTarget, DamagePrevention, DamageRedirect,
    DeckChoice, DeckSpec, DisplaceTarget, SwapTarget,
    apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::{Loc, Region, bit};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    realm_with_opponent("Harbinger")
}

fn realm_with_opponent(opponent: &str) -> GameState {
    let deck = |avatar| DeckSpec {
        avatar: card(avatar),
        spellbook: vec![card("Firebolts"); 8],
        atlas: vec![card("Valley"); 8],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck("Druid"), deck(opponent)],
        1,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 1;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let druid = state.players[0].avatar_unit_id;
    let index = state.unit_index(druid).unwrap();
    state.units[index].sq = 6;
    state
}

fn bruin_ability(state: &GameState) -> Action {
    Action::activate(state.players[0].avatar_unit_id, Activation::SummonCompanion)
}

fn run(
    state: &mut GameState,
    registry: &impl ScriptRegistry,
    player: u8,
    action: Action,
) -> Vec<TraceHit> {
    let mut trace = Vec::new();
    apply_action_with::<true, _>(state, player, action, registry, &mut trace).unwrap();
    trace
}

#[test]
fn bruin_activates_once_and_flipped_druid_still_draws_without_tawny() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let action = bruin_ability(&state);
    let observed = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert!(observed.visible_choices.contains(&action));

    state.phase = Phase::Start;
    let atlas = state.players[0].atlas.len();
    assert!(
        apply_action_with::<true, _>(&mut state, 0, action, &registry, &mut vec![]).is_err()
    );
    assert_eq!(state.phase, Phase::Start);
    assert_eq!(state.players[0].atlas.len(), atlas);
    state.phase = Phase::Main;
    run(&mut state, &registry, 0, action);

    let druid = state.avatar_of(0).unwrap();
    assert!(druid.tapped && druid.flipped);
    let bear = state
        .units
        .iter()
        .find(|unit| unit.card == card("Bruin"))
        .unwrap();
    assert_eq!(
        (bear.sq, bear.region, bear.owner),
        (druid.sq, druid.region, 0)
    );
    assert!(bear.card.def().is_token);
    assert_eq!(bear.card.def().elements.0, Elements::EARTH);
    let observed = observe_for_policy(&state, 1u8.try_into().unwrap(), &registry);
    assert!(
        observed
            .units
            .iter()
            .any(|unit| unit.id == druid.id && unit.flipped)
    );

    let index = state.unit_index(druid.id).unwrap();
    state.units[index].tapped = false;
    assert!(!expand_actions_with(&state, 0, &registry).contains(&action));
    assert!(
        apply_action_with::<true, _>(&mut state, 0, action, &registry, &mut vec![]).is_err()
    );
    assert!(!state.units[index].tapped);
    assert!(expand_actions_with(&state, 0, &registry).contains(&Action::AvatarDrawSite));
    run(&mut state, &registry, 0, Action::AvatarDrawSite);
    assert_eq!(state.players[0].atlas.len(), atlas - 1);
    assert!(!state.units.iter().any(|unit| unit.card == card("Tawny")));
}

#[test]
fn bruin_arrival_settles_before_druid_flips() {
    struct EntryProbe;
    impl ScriptRegistry for EntryProbe {
        fn site_movement(&self, source: CardId) -> Option<SiteMovementHook> {
            (source == card("Valley")).then_some(|state, _, id, from, _, _| {
                if from.is_none()
                    && state.units[state.unit_index(id).unwrap()].card == card("Bruin")
                {
                    assert!(!state.avatar_of(0).unwrap().flipped);
                    deal_damage_to_unit_id(state, id, 4);
                }
            })
        }
    }
    let mut state = realm();
    let action = bruin_ability(&state);
    let trace = run(&mut state, &EntryProbe, 0, action);
    assert_eq!(trace[0].hook_kind, HookKind::Activate);
    assert!(trace.iter().any(|event| event.card == card("Valley") && event.hook_kind == HookKind::SiteEntry));
    assert!(state.avatar_of(0).unwrap().flipped);
    assert!(!state.units.iter().any(|unit| unit.card == card("Bruin")));
    assert!(state.players[0].cemetery.is_empty());
}

#[test]
fn druid_thorns_follow_site_control_and_survive_silence_but_cannot_modify_bedrock() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let action = bruin_ability(&state);
    run(&mut state, &registry, 0, action);
    state.active_player = 1;
    state.turn = 2;
    state.sites[2] = Some(Site::played(card("Smokestacks of Gnaak"), 1, 2));
    state.sites[7] = Some(Site::played(card("Briar Patch"), 0, 7));
    state.sites[5] = Some(Site::played(card("Bedrock"), 0, 5));
    state.sites[11] = Some(Site::played(card("Valley"), 1, 11));
    assert!(state.site_is_silenced(7));
    let entrant = summon_token_at(&mut state, "Bosk Troll", 1, 8, Region::Surface).unwrap();
    let index = state.unit_index(entrant).unwrap();
    state.units[index].entered_turn = 0;

    for (from, to, expect, source) in [
        (8, 7, 1, Some("Briar Patch")),
        (10, 5, 0, None),
        (10, 11, 0, None),
        (14, 13, 0, None),
    ] {
        let mut branch = state.clone();
        let index = branch.unit_index(entrant).unwrap();
        branch.units[index].sq = from;
        branch.units[index].damage = 0;
        branch.units[index].tapped = false;
        let trace = run(
            &mut branch,
            &registry,
            1,
            Action::MoveUnit {
                unit_id: entrant,
                dest: Loc {
                    sq: to,
                    region: Region::Surface,
                },
            },
        );
        assert_eq!(
            branch.units[branch.unit_index(entrant).unwrap()].damage,
            expect
        );
        let triggered: Vec<_> = trace
            .iter()
            .filter(|event| event.hook_kind == HookKind::SiteEntry)
            .map(|event| event.card)
            .collect();
        assert_eq!(triggered, source.map(card).into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn druid_thorns_hit_a_subsurface_entrant_once_and_ignore_same_site_region_changes() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let action = bruin_ability(&state);
    run(&mut state, &registry, 0, action);
    state.active_player = 1;
    state.turn = 2;
    let entrant =
        summon_token_at(&mut state, "Hounds of Ondaros", 1, 8, Region::Underground).unwrap();
    let index = state.unit_index(entrant).unwrap();
    state.units[index].entered_turn = 0;
    for region in [Region::Underground, Region::Surface] {
        let index = state.unit_index(entrant).unwrap();
        state.units[index].tapped = false;
        run(
            &mut state,
            &registry,
            1,
            Action::MoveUnit {
                unit_id: entrant,
                dest: Loc { sq: 7, region },
            },
        );
        assert_eq!(state.units[state.unit_index(entrant).unwrap()].damage, 1);
    }
}

#[test]
fn druid_flips_even_if_gnome_hollows_bars_bruin() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let sq = state.avatar_of(0).unwrap().sq;
    state.sites[sq as usize] = Some(Site::played(card("Gnome Hollows"), 0, sq));
    let action = bruin_ability(&state);
    assert!(expand_actions_with(&state, 0, &registry).contains(&action));
    run(&mut state, &registry, 0, action);
    assert!(
        state
            .avatar_of(0)
            .is_some_and(|unit| unit.flipped && unit.tapped)
    );
    assert!(!state.units.iter().any(|unit| unit.card == card("Bruin")));
    assert!(!state.players[0].banished.contains(&card("Bruin")));
}

#[test]
fn enemy_minion_cast_on_an_allied_site_takes_thorns_at_arrival() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let action = bruin_ability(&state);
    run(&mut state, &registry, 0, action);
    state.active_player = 1;
    state.turn = 2;
    state.sites[17] = Some(Site::played(card("Valley"), 1, 17));
    state.sites[18] = Some(Site::played(card("Valley"), 1, 18));
    state.sites[19] = Some(Site::played(card("Valley"), 1, 19));
    state.harbinger_squares[1] = 1 << 7;
    let card = card("Root Spider");
    state.players[1].hand = vec![card];
    let cast = Action::CastSpell { source: CastSource::Hand(0), caster_id: state.players[1].avatar_unit_id, target: CastTarget::Minion { dest: Loc { sq: 7, region: Region::Surface }, cost: MinionCost::MARKED } };
    assert!(expand_actions_with(&state, 1, &registry).contains(&cast));
    let trace = run(&mut state, &registry, 1, cast);
    let spider = state.units.iter().find(|unit| unit.card == card).unwrap();
    assert_eq!((spider.controller, spider.sq, spider.damage), (1, 7, 1));
    assert!(
        trace
            .iter()
            .any(|event| event.hook_kind == HookKind::SiteEntry && event.controller == 0)
    );
}


#[test]
fn druid_movement_damage_waits_before_the_printed_site_callback_and_attack() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.units.iter_mut().find(|unit| unit.card == card("Bruin")).unwrap().tapped = true;
    state.active_player = 1;
    state.turn = 2;
    state.sites[7] = Some(Site::played(card("Briar Patch"), 0, 7));
    let attacker_id = summon_token_at(&mut state, "Tufted Turtles", 1, 8, Region::Surface).unwrap();
    let attacker = state.unit_index(attacker_id).unwrap();
    state.units[attacker].entered_turn = 0;
    state.units[attacker].ward = true;
    let victim = summon_token_at(&mut state, "Skeleton", 0, 7, Region::Surface).unwrap();
    let dest = Loc { sq: 7, region: Region::Surface };
    let attack = Action::MoveAndAttack {
        attacker_id,
        dest,
        target: AttackTarget::Unit(victim),
    };
    let trace = run(&mut state, &registry, 1, attack);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteMovement));
    assert!(state.unit_index(victim).is_some());
    assert_eq!(state.units[attacker].sq, dest.sq);
    assert!(state.units[attacker].ward);
    assert_eq!(state.units[attacker].damage, 0);
    assert_eq!(state.pending_spell_damage_source(), Some(card("Briar Patch")));
    let ward = Action::ChooseDamagePrevention {
        unit_id: attacker_id,
        effect: DamagePrevention::Ward,
    };
    let shell = Action::ChooseDamagePrevention {
        unit_id: attacker_id,
        effect: DamagePrevention::Spend(PreventionKind::Printed),
    };
    let offers = expand_actions_with(&state, 1, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&ward) && offers.contains(&shell));
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    let before = format!("{state:?}");
    assert!(
        apply_action_with::<true, _>(&mut state, 0, ward, &registry, &mut Vec::new()).is_err()
    );
    assert_eq!(format!("{state:?}"), before);

    let trace = run(&mut state, &registry, 1, ward);
    let printed = trace.iter().position(|event| event.hook_kind == HookKind::SiteMovement).unwrap();
    let attack = trace.iter().position(|event| event.hook_kind == HookKind::MoveAttackResolved).unwrap();
    assert!(printed < attack);
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    let attacker = state.units[state.unit_index(attacker_id).unwrap()];
    assert!(!attacker.ward);
    assert_eq!(attacker.damage, 1);
    assert!(state.unit_index(victim).is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn druid_summon_damage_resolves_redirection_before_the_entrant_genesis() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.active_player = 1;
    state.turn = 2;
    for sq in [17, 18, 19] {
        state.sites[sq as usize] = Some(Site::played(card("Spire"), 1, sq));
    }
    let goat = summon_token_at(&mut state, "Goat for Azazel", 1, 8, Region::Surface).unwrap();
    let gawain = summon_token_at(&mut state, "Sir Gawain", 1, 6, Region::Surface).unwrap();
    state.harbinger_squares[1] = 1 << 7;
    state.players[1].hand = vec![card("Apprentice Wizard")];
    let spells = state.players[1].spellbook.len();
    let cast = Action::CastSpell { source: CastSource::Hand(0), caster_id: state.players[1].avatar_unit_id, target: CastTarget::Minion { dest: Loc { sq: 7, region: Region::Surface }, cost: MinionCost::MARKED } };
    assert!(expand_actions_with(&state, 1, &registry).contains(&cast));

    let trace = run(&mut state, &registry, 1, cast);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::Genesis));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Valley")));
    assert!(state.players[1].hand.is_empty());
    assert_eq!(state.players[1].spellbook.len(), spells);

    let redirect = Action::ChooseDamageRedirect {
        from: state.units.iter().find(|unit| unit.card == card("Apprentice Wizard")).unwrap().id,
        choice: Some(DamageRedirect::Printed { unit_id: goat }),
    };
    let offers = expand_actions_with(&state, 1, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&redirect));

    let trace = run(&mut state, &registry, 1, redirect);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::Genesis));
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(state.unit_index(goat).is_none());
    assert_eq!(state.units[state.unit_index(gawain).unwrap()].damage, 0);
    assert_eq!(state.players[1].hand.as_slice(), [card("Firebolts")]);
    assert_eq!(state.players[1].spellbook.len(), spells - 1);
    assert!(!state.has_pending_response());
}


#[test]
fn druid_damage_pauses_wave_of_eviction_before_its_printed_arrival_and_next_push() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 2;
    state.sites[6] = Some(Site::played(card("Pond"), 0, 6));
    state.sites[7] = Some(Site::played(card("Briar Patch"), 0, 7));
    for sq in [8, 9] {
        state.sites[sq as usize] = Some(Site::played(card("Valley"), 1, sq));
    }
    let turtle = summon_token_at(&mut state, "Tufted Turtles", 1, 6, Region::Surface).unwrap();
    let index = state.unit_index(turtle).unwrap();
    state.units[index].ward = true;
    let spell = card("Wave of Eviction");
    state.players[0].hand = vec![spell];
    let cast = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Line { origin: 6, direction: CardinalDirection::East }),
    };
    assert!(expand_actions_with(&state, 0, &registry).contains(&cast));

    let trace = run(&mut state, &registry, 0, cast);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteMovement));
    assert_eq!(state.units[index].sq, 7);
    assert_ne!(state.terrain_masks().water & bit(7), 0);
    assert_eq!(state.terrain_masks().water & bit(8), 0);
    assert_eq!(state.action_player(), 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    let ward = Action::ChooseDamagePrevention { unit_id: turtle, effect: DamagePrevention::Ward };
    assert!(expand_actions_with(&state, 1, &registry).contains(&ward));

    let trace = run(&mut state, &registry, 1, ward);
    let arrivals: Vec<_> = trace.iter().enumerate()
        .filter_map(|(index, event)| (event.hook_kind == HookKind::SiteMovement).then_some(index))
        .collect();
    let next_push = trace.iter().position(|event| matches!(event.hook_kind,
        HookKind::ForcedStep { mover, to } if mover == turtle && to.sq == 8
    )).unwrap();
    assert_eq!(arrivals.len(), 2);
    assert!(arrivals[0] < next_push && next_push < arrivals[1]);
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    let turtle = state.units[state.unit_index(turtle).unwrap()];
    assert_eq!((turtle.sq, turtle.damage, turtle.ward), (9, 1, false));
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_damage_pauses_blink_before_printed_arrival_and_keeps_the_spell_until_draw() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.active_player = 1;
    state.turn = 2;
    state.sites[7] = Some(Site::played(card("Briar Patch"), 0, 7));
    for sq in [17, 18, 19] {
        state.sites[sq as usize] = Some(Site::played(card("Spire"), 1, sq));
    }
    let spell = card("Blink");
    state.players[1].hand = vec![spell];
    let turtle = summon_token_at(&mut state, "Tufted Turtles", 1, 8, Region::Surface).unwrap();
    let index = state.unit_index(turtle).unwrap();
    state.units[index].ward = true;
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[1].avatar_unit_id,
        target_sq: None,
        target_unit: None,
    };
    assert!(expand_actions_with(&state, 1, &registry).contains(&cast));
    run(&mut state, &registry, 1, cast);
    let teleport = Action::Teleport { unit_id: turtle, dest: Loc { sq: 7, region: Region::Surface } };
    assert!(expand_actions_with(&state, 1, &registry).contains(&teleport));

    let trace = run(&mut state, &registry, 1, teleport);
    assert_eq!(state.units[index].sq, 7);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteMovement));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Briar Patch")));
    assert!(state.players[1].hand.is_empty());
    assert!(state.players[1].cemetery.is_empty());
    let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
    let ward = Action::ChooseDamagePrevention { unit_id: turtle, effect: DamagePrevention::Ward };
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(offers.contains(&ward) && !offers.contains(&draw));

    let trace = run(&mut state, &registry, 1, ward);
    assert_eq!(trace.iter().filter(|event| event.hook_kind == HookKind::SiteMovement).count(), 1);
    assert!(!trace.iter().any(|event| matches!(event.hook_kind, HookKind::Teleport { .. } | HookKind::SiteEntry)));
    assert_eq!((state.units[index].damage, state.units[index].ward), (0, false));
    assert!(state.players[1].cemetery.is_empty());
    assert!(expand_actions_with(&state, 1, &registry).contains(&draw));

    run(&mut state, &registry, 1, draw);
    assert_eq!(state.players[1].hand.as_slice(), &[card("Firebolts")]);
    assert_eq!(state.players[1].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_damage_during_dodge_roll_settles_before_vaults_and_spell_cleanup() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 2;
    state.sites[7] = Some(Site::played(card("Vaults of Zul"), 0, 7));
    for sq in [17, 18] {
        state.sites[sq as usize] = Some(Site::played(card("Stream"), 1, sq));
    }
    let avatar = state.players[1].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 8;
    state.units[index].ward = true;
    state.units[index].power_mod = 4;
    let plate = state.alloc_id();
    state.artifacts.push(Artifact {
        id: plate,
        card: card("Plate of the Whale"),
        owner: 1,
        controller: 1,
        sq: 8,
        region: Region::Surface,
        carried_by: Some(avatar),
        tapped: false,
        facing: 0,
    });
    let attacker = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let attacker_index = state.unit_index(attacker).unwrap();
    state.units[attacker_index].entered_turn = 0;
    let spell = card("Dodge Roll");
    state.players[1].hand = vec![spell];

    run(&mut state, &registry, 0, Action::AttackUnit { attacker_id: attacker, target_id: avatar });
    run(&mut state, &registry, 1, Action::CastResponse { source: CastSource::Hand(0), caster_id: avatar, target: ResponseTarget::AttackedAlly });
    let trace = run(&mut state, &registry, 1, Action::Evade {
        dest: Some(Loc { sq: 7, region: Region::Surface }),
    });
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Vaults of Zul")));
    assert_eq!(state.units[index].sq, 7);
    assert!(!state.sites[7].unwrap().vault_claimed);
    assert!(state.players[1].cemetery.is_empty());
    let ward = Action::ChooseDamagePrevention { unit_id: avatar, effect: DamagePrevention::Ward };
    let plate = Action::ChooseDamagePrevention { unit_id: avatar, effect: DamagePrevention::Spend(PreventionKind::Bearer) };
    let offers = expand_actions_with(&state, 1, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&ward) && offers.contains(&plate));

    run(&mut state, &registry, 1, ward);
    assert!(state.sites[7].unwrap().vault_claimed);
    assert_eq!(state.pending_declared_draw_source(), Some(card("Vaults of Zul")));
    assert!(state.players[1].cemetery.is_empty());
    run(&mut state, &registry, 1, Action::DeclareDrawSplit { sites: 0 });
    for draw in 0..3 {
        assert!(state.players[1].cemetery.is_empty());
        run(&mut state, &registry, 1, Action::DrawChoice { deck: DeckChoice::Spellbook });
        assert_eq!(state.players[1].hand.len(), draw + 1);
    }
    assert_eq!(state.players[1].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_damage_during_wisp_teleport_settles_before_combat_resumes() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 2;
    let attacker = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let attacker_index = state.unit_index(attacker).unwrap();
    state.units[attacker_index].entered_turn = 0;
    let wisp = summon_token_at(&mut state, "Wills-o'-the-Wisp", 1, 8, Region::Surface).unwrap();
    let goat = summon_token_at(&mut state, "Goat for Azazel", 1, 8, Region::Surface).unwrap();
    let gawain = summon_token_at(&mut state, "Sir Gawain", 1, 6, Region::Surface).unwrap();

    run(&mut state, &registry, 0, Action::AttackUnit { attacker_id: attacker, target_id: wisp });
    let trace = run(&mut state, &registry, 1, Action::Evade {
        dest: Some(Loc { sq: 7, region: Region::Surface }),
    });
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Valley")));
    assert_eq!(state.units[state.unit_index(wisp).unwrap()].sq, 7);
    assert!(state.unit_index(goat).is_some());
    let redirect = Action::ChooseDamageRedirect {
        from: wisp,
        choice: Some(DamageRedirect::Printed { unit_id: goat }),
    };
    let offers = expand_actions_with(&state, 1, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&redirect));

    let trace = run(&mut state, &registry, 1, redirect);
    assert!(!trace.iter().any(|event| matches!(event.hook_kind, HookKind::Teleport { .. } | HookKind::SiteEntry)));
    assert!(state.unit_index(goat).is_none());
    assert_eq!(state.units[state.unit_index(gawain).unwrap()].damage, 0);
    assert_eq!(state.units[state.unit_index(wisp).unwrap()].damage, 0);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_damage_during_call_of_the_sea_pauses_before_forced_submerge() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 2;
    for sq in [7, 17, 18] {
        state.sites[sq as usize] = Some(Site::played(card("Pond"), 0, sq));
    }
    let turtle = summon_token_at(&mut state, "Tufted Turtles", 1, 8, Region::Surface).unwrap();
    let turtle_index = state.unit_index(turtle).unwrap();
    state.units[turtle_index].ward = true;
    let kelpie = summon_token_at(&mut state, "Coral-Reef Kelpie", 0, 12, Region::Surface).unwrap();
    let spell = card("Call of the Sea");
    state.players[0].hand = vec![spell];
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(7),
        target_unit: None,
    };
    assert!(expand_actions_with(&state, 0, &registry).contains(&cast));

    let trace = run(&mut state, &registry, 0, cast);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Pond")));
    for id in [turtle, kelpie] {
        let unit = state.units[state.unit_index(id).unwrap()];
        assert_eq!((unit.sq, unit.region), (7, Region::Surface));
    }
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    let ward = Action::ChooseDamagePrevention { unit_id: turtle, effect: DamagePrevention::Ward };
    assert!(expand_actions_with(&state, 1, &registry).contains(&ward));

    let trace = run(&mut state, &registry, 1, ward);
    assert!(!trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    let kelpie = state.units[state.unit_index(kelpie).unwrap()];
    assert_eq!((kelpie.sq, kelpie.region), (7, Region::Underwater));
    assert!(state.unit_index(turtle).is_none());
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_damage_holds_swap_and_displace_until_the_teleport_callback_returns() {
    let registry = StaticScriptRegistry::build();
    for name in ["Swap", "Displace"] {
        let mut state = realm();
        let activate = bruin_ability(&state);
        run(&mut state, &registry, 0, activate);
        state.active_player = 1;
        state.turn = 2;
        for (sq, site) in [(15, "Stream"), (16, "Stream"), (17, "Spire"), (18, "Spire")] {
            state.sites[sq as usize] = Some(Site::played(card(site), 1, sq));
        }
        let creature = summon_token_at(&mut state, "Tufted Turtles", 1, 11, Region::Surface).unwrap();
        let index = state.unit_index(creature).unwrap();
        state.units[index].ward = true;
        let destination = Loc { sq: 7, region: Region::Surface };
        let origin = Loc { sq: 11, region: Region::Surface };
        let target = if name == "Swap" {
            let ally = summon_token_at(&mut state, "Bosk Troll", 1, 7, Region::Surface).unwrap();
            CastTarget::Swap {
                first: SwapTarget::Minion { unit_id: creature, at: origin, placement: None },
                second: SwapTarget::Minion { unit_id: ally, at: destination, placement: None },
            }
        } else {
            CastTarget::Displace(DisplaceTarget::Minion { unit_id: creature, at: origin })
        };
        let spell = card(name);
        state.players[1].hand = vec![spell];

        let cast = Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id: state.players[1].avatar_unit_id,
            target,
        };
        assert!(expand_actions_with(&state, 1, &registry).contains(&cast));
        let mut trace = run(&mut state, &registry, 1, cast);
        if name == "Displace" {
            trace.extend(run(&mut state, &registry, 1, Action::ChooseDestination { dest: destination }));
        }
        assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
        assert_eq!(state.units[index].sq, destination.sq);
        assert_eq!(state.pending_spell_damage_source(), Some(card("Valley")));
        assert!(state.players[1].cemetery.is_empty());
        assert!(state.players[1].hand.is_empty());

        let ward = Action::ChooseDamagePrevention { unit_id: creature, effect: DamagePrevention::Ward };
        assert!(expand_actions_with(&state, 1, &registry).contains(&ward));
        run(&mut state, &registry, 1, ward);
        assert_eq!(state.players[1].cemetery.as_slice(), &[spell]);
        assert_eq!((state.units[index].damage, state.units[index].ward), (0, false));
        assert!(!state.has_pending_response());
    }
}

fn warded_plate(state: &mut GameState, unit_id: u16) {
    let index = state.unit_index(unit_id).unwrap();
    state.units[index].ward = true;
    state.units[index].power_mod = 4;
    let unit = state.units[index];
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card("Plate of the Whale"),
        owner: unit.controller,
        controller: unit.controller,
        sq: unit.sq,
        region: unit.region,
        carried_by: Some(unit_id),
        tapped: false,
        facing: 0,
    });
}

#[test]
fn druid_damage_holds_avatar_of_water_between_flood_teleport_and_the_vaults_stop() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with_opponent("Avatar of Water");
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.active_player = 1;
    state.turn = 2;
    state.sites[7] = Some(Site::played(card("Vaults of Zul"), 0, 7));
    state.sites[8] = Some(Site::played(card("Pond"), 1, 8));
    let avatar = state.players[1].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 8;
    warded_plate(&mut state, avatar);

    let action = Action::FloodAndTeleport { sq: 7 };
    assert!(expand_actions_with(&state, 1, &registry).contains(&action));
    let trace = run(&mut state, &registry, 1, action);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Vaults of Zul")));
    assert_eq!(state.units[index].sq, 7);
    assert_ne!(state.terrain_masks().water & bit(7), 0);
    assert!(!state.sites[7].unwrap().vault_claimed);

    let ward = Action::ChooseDamagePrevention { unit_id: avatar, effect: DamagePrevention::Ward };
    assert!(expand_actions_with(&state, 1, &registry).contains(&ward));
    run(&mut state, &registry, 1, ward);
    assert!(state.sites[7].unwrap().vault_claimed);
    assert_eq!(state.pending_declared_draw_source(), Some(card("Vaults of Zul")));
}

#[test]
fn druid_damage_holds_a_random_teleport_before_the_normal_turn_draw() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 3;
    let haunt = summon_token_at(&mut state, "Headless Haunt", 1, 8, Region::Surface).unwrap();
    warded_plate(&mut state, haunt);
    summon_token_at(&mut state, "Black Cat", 0, 15, Region::Surface).unwrap();
    let seed = state.seed;

    run(&mut state, &registry, 0, Action::EndTurn);
    let teleport = Action::ChooseRandomOutcome { outcome: 7 };
    assert!(expand_actions_with(&state, 0, &registry).contains(&teleport));
    let trace = run(&mut state, &registry, 0, teleport);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Valley")));
    assert_eq!(state.units[state.unit_index(haunt).unwrap()].sq, 7);
    let draw = Action::DrawChoice { deck: DeckChoice::Spellbook };
    let ward = Action::ChooseDamagePrevention { unit_id: haunt, effect: DamagePrevention::Ward };
    let offers = expand_actions_with(&state, 1, &registry);
    assert!(offers.contains(&ward) && !offers.contains(&draw));

    let trace = run(&mut state, &registry, 1, ward);
    assert!(!trace.iter().any(|event| matches!(event.hook_kind, HookKind::Teleport { .. } | HookKind::SiteEntry)));
    assert!(expand_actions_with(&state, 1, &registry).contains(&draw));
    assert_eq!(state.seed, seed);
    let haunt = state.units[state.unit_index(haunt).unwrap()];
    assert_eq!((haunt.damage, haunt.ward), (0, false));
}

#[test]
fn druid_damage_during_rack_expansion_precedes_life_loss_and_paid_smite_cleanup() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let activate = bruin_ability(&state);
    run(&mut state, &registry, 0, activate);
    state.turn = 2;
    let avatar = state.players[1].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 8;
    warded_plate(&mut state, avatar);
    state.units[index].ward = false;
    summon_token_at(&mut state, "Shield Maidens", 1, 9, Region::Surface).unwrap();
    let caster = summon_token_at(&mut state, "Bosk Troll", 0, 8, Region::Surface).unwrap();
    let caster_index = state.unit_index(caster).unwrap();
    state.units[caster_index].power_mod = -3;
    let rack = state.alloc_id();
    state.artifacts.push(Artifact {
        id: rack,
        card: card("The Rack"),
        owner: 0,
        controller: 0,
        sq: 8,
        region: Region::Surface,
        carried_by: Some(caster),
        tapped: false,
        facing: 0,
    });
    let spell = card("Smite");
    state.players[0].hand = vec![spell];
    let life = state.units[index].life;

    let smite = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(avatar),
    };
    run(&mut state, &registry, 0, smite);
    assert_eq!(state.units[index].life, life);
    let at = Loc { sq: 7, region: Region::Surface };
    let stretch = Action::ChooseEntityAt { entity_id: avatar, at };
    assert!(expand_actions_with(&state, 0, &registry).contains(&stretch));
    let trace = run(&mut state, &registry, 0, stretch);
    assert!(trace.iter().any(|event| event.hook_kind == HookKind::SiteEntry));
    assert_eq!(state.pending_spell_damage_source(), Some(card("Valley")));
    assert_eq!(sorcery_engine::ecs::geometry::occupied_squares(&state.units[index]), bit(7) | bit(8));
    assert_eq!(state.units[index].life, life);
    assert!(state.players[0].cemetery.is_empty());

    let plate = Action::ChooseDamagePrevention { unit_id: avatar, effect: DamagePrevention::Spend(PreventionKind::Bearer) };
    let reduction = Action::ChooseDamagePrevention { unit_id: avatar, effect: DamagePrevention::Reduction };
    let offers = expand_actions_with(&state, 1, &registry);
    assert_eq!(offers.len(), 2);
    assert!(offers.contains(&plate) && offers.contains(&reduction));
    run(&mut state, &registry, 1, reduction);
    assert_eq!(state.units[index].life, life - 2);
    assert_eq!(state.players[0].cemetery.as_slice(), &[spell]);
    assert!(!state.has_pending_response());
}

#[test]
fn druid_thorns_strike_a_token_summoned_by_a_deathrite_at_a_troll_bridge() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let action = bruin_ability(&state);
    run(&mut state, &registry, 0, action);
    state.active_player = 1;
    state.turn = 2;
    state.sites[7] = Some(Site::played(card("Troll Bridge"), 0, 7));
    let entrant = summon_token_at(&mut state, "Noisome Twosome", 1, 8, Region::Surface).unwrap();
    let index = state.unit_index(entrant).unwrap();
    state.units[index].entered_turn = 0;
    let dest = Loc { sq: 7, region: Region::Surface };
    run(&mut state, &registry, 1, Action::MoveUnit { unit_id: entrant, dest });
    run(&mut state, &registry, 1, Action::ChooseHandCard { choice: HandChoice::DeclineDiscard });
    assert!(state.unit_index(entrant).is_none());
    assert!(state.units.iter().all(|unit| unit.card != card("Skeleton")));
}
