use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::ecs::observation::observe_for_policy;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{
    Action, CardinalDirection, DamageRedirect, DeckSpec, apply_action_with,
    create_game_in_format,
};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn realm() -> GameState {
    let deck = || DeckSpec {
        avatar: card("Avatar of Air"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        7,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = match sq {
            2 | 3 => "Active Volcano",
            _ => "Spire",
        };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    let enemy = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[enemy].sq = 7;
    state
}

fn summon(state: &mut GameState, name: &str, controller: u8, sq: u8) -> u16 {
    summon_token_at(state, name, controller, sq, Region::Surface).unwrap()
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

fn set_ward(state: &mut GameState, id: u16) {
    let slot = state.unit_index(id).unwrap();
    state.units[slot].ward = true;
}

fn cast(state: &mut GameState, name: &str, square: Option<u8>, target: Option<u16>) -> Action {
    state.players[0].hand.push(card(name));
    Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: square,
        target_unit: target,
    }
}

#[track_caller]
fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    assert!(
        expand_actions_with(state, player, registry).contains(&action),
        "{action:?}"
    );
    apply_action_with::<false, _>(state, player, action, registry, &mut vec![]).unwrap();
}

fn redirect(from: u16, unit_id: Option<u16>) -> Action {
    Action::ChooseDamageRedirect {
        from,
        choice: unit_id.map(|unit_id| DamageRedirect::Printed { unit_id }),
    }
}

#[test]
fn bruin_redirects_after_targeting_and_before_the_recipients_prevention() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    let slot = state.unit_index(avatar).unwrap();
    state.units[slot].card = card("Ironclad");
    let bruin = summon(&mut state, "Bruin", 1, 8);
    let spell = cast(&mut state, "Zap!", Some(7), Some(avatar));
    let mut opposed = state.clone();
    set_ward(&mut opposed, avatar);
    act(&mut opposed, &registry, 0, spell);
    assert!(!unit(&opposed, avatar).ward);
    assert_eq!(unit(&opposed, bruin).damage, 0);

    let mut guarded = state.clone();
    set_ward(&mut guarded, bruin);
    act(&mut guarded, &registry, 0, spell);
    assert!(!unit(&guarded, bruin).ward);
    assert_eq!(unit(&guarded, bruin).damage, 0);

    act(&mut state, &registry, 0, spell);
    assert_eq!(unit(&state, avatar).life, 20);
    assert_eq!(unit(&state, bruin).damage, 1);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Zap!")]);
}

#[test]
fn two_bruins_offer_a_projectile_redirect_before_either_ward_is_spent() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    set_ward(&mut state, avatar);
    let bruins = [6, 8].map(|sq| summon(&mut state, "Bruin", 1, sq));
    set_ward(&mut state, bruins[1]);
    let spell = cast(&mut state, "Ghostfire", None, None);
    act(&mut state, &registry, 0, spell);
    act(
        &mut state,
        &registry,
        0,
        Action::ChooseDirection {
            direction: CardinalDirection::North,
        },
    );

    let options = bruins.map(|id| redirect(avatar, Some(id)));
    assert_eq!(expand_actions_with(&state, 1, &registry), options);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    assert!(
        apply_action_with::<false, _>(&mut state, 0, options[1], &registry, &mut vec![])
            .is_err()
    );
    let view = observe_for_policy(&state, 1u8.try_into().unwrap(), &registry)
        .damage_redirect
        .unwrap();
    assert_eq!((view.recipient, view.amount), (avatar, 1));

    act(&mut state, &registry, 1, options[1]);
    assert!(unit(&state, avatar).ward);
    assert_eq!(unit(&state, avatar).life, 20);
    assert!(!unit(&state, bruins[1]).ward);
    assert_eq!(unit(&state, bruins[0]).damage, 0);
    assert_eq!(state.players[0].cemetery.as_slice(), &[card("Ghostfire")]);
    assert!(!state.has_pending_response());
}

#[test]
fn a_bruin_receives_direct_and_redirected_grid_damage_as_one_group() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let bruin = summon(&mut state, "Bruin", 1, 7);
    let spell = cast(&mut state, "Minor Explosion", Some(7), None);
    let mut warded = state.clone();
    set_ward(&mut warded, bruin);
    act(&mut warded, &registry, 0, spell);
    assert_eq!(unit(&warded, bruin).damage, 0);
    assert!(!unit(&warded, bruin).ward);

    act(&mut state, &registry, 0, spell);
    assert!(state.unit_index(bruin).is_none());
    assert_eq!(state.avatar_of(1).unwrap().life, 20);
}

#[test]
fn two_gawains_redirect_once_each_and_only_the_fatal_recipient_draws() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    let gawains = ["Sir Gawain", "Sir Gawain"].map(|name| summon(&mut state, name, 1, 6));
    let slot = state.unit_index(gawains[1]).unwrap();
    state.units[slot].damage = 4;
    state.players[1].spellbook.push(card("Zap!"));
    state.players[1].atlas.push(card("Pond"));
    let spell = cast(&mut state, "Zap!", Some(7), Some(avatar));
    act(&mut state, &registry, 0, spell);
    assert_eq!(
        expand_actions_with(&state, 1, &registry),
        gawains.map(|id| redirect(avatar, Some(id)))
    );
    act(&mut state, &registry, 1, redirect(avatar, Some(gawains[0])));
    assert_eq!(unit(&state, gawains[0]).damage, 0);
    assert!(state.players[1].hand.is_empty());
    act(&mut state, &registry, 1, Action::DeclareDrawSplit { sites: 1 });
    act(&mut state, &registry, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas });
    assert!(state.unit_index(gawains[1]).is_none());
    assert_eq!(state.players[1].hand.as_slice(), &[card("Pond")]);
    assert_eq!(state.avatar_of(1).unwrap().life, 20);
}

#[test]
fn active_bodyguard_can_take_the_hit_before_the_opponents_bruin() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let avatar = state.players[1].avatar_unit_id;
    let guard = summon(&mut state, "Royal Bodyguard", 0, 6);
    let bruin = summon(&mut state, "Bruin", 1, 8);
    let spell = cast(&mut state, "Zap!", Some(7), Some(avatar));
    act(&mut state, &registry, 0, spell);
    let options = [redirect(avatar, Some(guard)), redirect(avatar, None)];
    assert_eq!(expand_actions_with(&state, 0, &registry), options);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());

    let mut take = state.clone();
    act(&mut take, &registry, 0, options[0]);
    assert_eq!(unit(&take, guard).damage, 1);
    assert_eq!(unit(&take, bruin).damage, 0);
    act(&mut state, &registry, 0, options[1]);
    assert_eq!(unit(&state, guard).damage, 0);
    assert_eq!(unit(&state, bruin).damage, 1);
}

#[test]
fn combat_and_ranged_strikes_redirect_to_bruin_before_consuming_its_helmet() {
    let registry = StaticScriptRegistry::build();
    for ranged in [false, true] {
        let mut state = realm();
        let avatar = state.players[1].avatar_unit_id;
        let bruin = summon(&mut state, "Bruin", 1, 8);
        let id = state.alloc_id();
        state.artifacts.push(sorcery_engine::state::Artifact {
            id,
            card: card("Goswhit Helmet"),
            sq: 8,
            region: Region::Surface,
            owner: 1,
            controller: 1,
            carried_by: Some(bruin),
            tapped: false,
            facing: 0,
        });
        if !ranged {
            let bruin_slot = state.unit_index(bruin).unwrap();
            state.units[bruin_slot].tapped = true;
        }
        let strike = if ranged {
            let shooter = summon(&mut state, "Belmotte Longbowmen", 0, 2);
            Action::ShootRanged {
                unit_id: shooter,
                direction: CardinalDirection::North,
            }
        } else {
            let attacker = summon(&mut state, "Bosk Troll", 0, 7);
            Action::AttackUnit {
                attacker_id: attacker,
                target_id: avatar,
            }
        };
        state.turn += 1;
        act(&mut state, &registry, 0, strike);
        assert_eq!(unit(&state, avatar).life, 20);
        assert_eq!(unit(&state, bruin).damage, 0);
        assert_eq!(
            state.players[1].hand.as_slice(),
            &[card("Goswhit Helmet")],
            "Frames, ranged {ranged}, offers {:?}",
            expand_actions_with(&state, 1, &registry)
        );
        assert!(state.artifacts.is_empty());
    }
}

#[test]
fn a_distant_goat_protects_its_allies_until_its_ability_is_disabled() {
    let registry = StaticScriptRegistry::build();
    let mut state = realm();
    let target = summon(&mut state, "Bosk Troll", 1, 8);
    let goat = summon(&mut state, "Goat for Azazel", 1, 19);
    let spell = cast(&mut state, "Zap!", Some(8), Some(target));
    let mut silenced = state.clone();
    let index = silenced.unit_index(goat).unwrap();
    silenced.units[index].silenced = true;
    act(&mut silenced, &registry, 0, spell);
    assert_eq!(unit(&silenced, target).damage, 1);
    assert_eq!(unit(&silenced, goat).damage, 0);

    act(&mut state, &registry, 0, spell);
    assert_eq!(unit(&state, target).damage, 0);
    assert!(state.unit_index(goat).is_none());
    assert_eq!(
        state.players[1].cemetery.as_slice(),
        &[card("Goat for Azazel")]
    );
}

#[test]
fn bodyguard_offers_protection_for_a_nearby_queen() {
    let registry = StaticScriptRegistry::build();
    for name in ["Queen Guinevere", "The Faerie Queene"] {
        let mut state = realm();
        let queen = summon(&mut state, name, 1, 8);
        let guard = summon(&mut state, "Royal Bodyguard", 1, 7);
        let spell = cast(&mut state, "Zap!", Some(8), Some(queen));
        act(&mut state, &registry, 0, spell);
        let accept = redirect(queen, Some(guard));
        assert_eq!(
            expand_actions_with(&state, 1, &registry),
            [accept, redirect(queen, None)]
        );
        act(&mut state, &registry, 1, accept);
        assert_eq!(unit(&state, queen).damage, 0);
        assert_eq!(unit(&state, guard).damage, 1);
    }
}

#[cfg(feature = "ecs-replay")]
#[test]
fn redirect_prompt_and_return_replay_across_drivers_without_advancing_on_refusal() {
    use sorcery_engine::ecs::snapshot::capture_death_parity;

    let registry = StaticScriptRegistry::build();
    let [first, replay] = [(); 2].map(|()| {
        let mut state = realm();
        let avatar = state.players[1].avatar_unit_id;
        let bruins = [6, 8].map(|sq| summon(&mut state, "Bruin", 1, sq));
        let spell = cast(&mut state, "Zap!", Some(7), Some(avatar));
        act(&mut state, &registry, 0, spell);
        assert_eq!(
            expand_actions_with(&state, 1, &registry),
            bruins.map(|id| redirect(avatar, Some(id)))
        );
        assert!(state.players[0].cemetery.is_empty());
        let suspended = capture_death_parity(&state);
        for invalid in [redirect(avatar, None), redirect(bruins[0], Some(bruins[1]))] {
            assert!(
                apply_action_with::<false, _>(&mut state, 1, invalid, &registry, &mut vec![])
                    .is_err()
            );
            assert_eq!(capture_death_parity(&state), suspended);
        }

        let mut branch = state.clone();
        act(&mut branch, &registry, 1, redirect(avatar, Some(bruins[1])));
        assert_eq!(capture_death_parity(&state), suspended);
        assert_eq!(unit(&branch, bruins[1]).damage, 1);
        assert_eq!(branch.players[0].cemetery.as_slice(), &[card("Zap!")]);
        [suspended, capture_death_parity(&branch)]
    });
    assert_eq!(first, replay);
}

#[test]
fn chosen_damage_applies_the_non_strike_multiplier_once() {
    let registry = StaticScriptRegistry::build();
    for (sq, expected) in [(7, 2), (5, 1)] {
        let mut state = realm();
        summon(&mut state, "Doomsday Prophet", 0, sq);
        let target = summon(&mut state, "Bosk Troll", 1, 8);
        let spell = cast(&mut state, "Zap!", Some(8), Some(target));
        act(&mut state, &registry, 0, spell);
        assert_eq!(unit(&state, target).damage, expected);
    }
}

#[test]
fn redirected_program_damage_checks_proximity_at_the_final_recipient() {
    let registry = StaticScriptRegistry::build();
    for (sq, expected) in [(9, 2), (6, 1)] {
        let mut state = realm();
        let avatar = state.players[1].avatar_unit_id;
        let bruin = summon(&mut state, "Bruin", 1, 8);
        summon(&mut state, "Doomsday Prophet", 0, sq);
        let spell = cast(&mut state, "Zap!", Some(7), Some(avatar));
        act(&mut state, &registry, 0, spell);
        assert_eq!(unit(&state, avatar).life, 20);
        assert_eq!(unit(&state, bruin).damage, expected);
    }
}

#[test]
fn synchronous_damage_to_one_unit_obeys_the_same_non_strike_rule_as_a_group() {
    let mut state = realm();
    summon(&mut state, "Doomsday Prophet", 0, 7);
    let target = summon(&mut state, "Bosk Troll", 1, 8);
    let mut batch = state.clone();
    sorcery_engine::effects::deal_damage_to_unit_id(&mut state, target, 1);
    sorcery_engine::effects::deal_damage_simultaneously(&mut batch, &[target], 1);
    assert_eq!(unit(&state, target).damage, 2);
    assert_eq!(unit(&batch, target).damage, 2);
}

fn activate(state: &mut GameState, source_id: u16) {
    let registry = StaticScriptRegistry::build();
    act(state, &registry, 0, Action::ActivateAbility {
        source_id,
        ability: sorcery_engine::engine::Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    });
}

#[test]
fn bruin_goat_and_gawain_take_damage_dealt_by_an_ability() {
    // The tail deals 2 straight ahead, to square 7.
    for (protector, sq, victim) in [("Bruin", 8, None), ("Goat for Azazel", 19, Some("Bosk Troll")), ("Sir Gawain", 8, Some("Bosk Troll"))] {
        for disabled in [false, true] {
            let mut state = realm();
            let dyrodor = summon(&mut state, "Southpaw Dyrodor", 0, 2);
            let slot = state.unit_index(dyrodor).unwrap();
            state.units[slot].entered_turn = 1;
            let avatar = state.players[1].avatar_unit_id;
            let victim = match victim {
                Some(name) => {
                    let slot = state.unit_index(avatar).unwrap();
                    state.units[slot].sq = 18;
                    summon(&mut state, name, 1, 7)
                }
                None => avatar,
            };
            let before = (unit(&state, victim).damage, unit(&state, victim).life);
            let taker = summon(&mut state, protector, 1, sq);
            let slot = state.unit_index(taker).unwrap();
            state.units[slot].silenced = disabled;
            activate(&mut state, dyrodor);
            let hurt = (unit(&state, victim).damage, unit(&state, victim).life) != before;
            assert_eq!(hurt, disabled, "{protector}");
            let took = state.unit_index(taker).is_none_or(|slot| state.units[slot].damage != 0);
            assert!(took || disabled, "{protector}");
        }
    }
}

#[test]
fn gawain_draws_when_an_abilitys_redirected_damage_kills_him() {
    let mut state = realm();
    let dyrodor = summon(&mut state, "Southpaw Dyrodor", 0, 2);
    let slot = state.unit_index(dyrodor).unwrap();
    state.units[slot].entered_turn = 1;
    let avatar = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[avatar].sq = 18;
    let troll = summon(&mut state, "Bosk Troll", 1, 7);
    let gawain = summon(&mut state, "Sir Gawain", 1, 12);
    let slot = state.unit_index(gawain).unwrap();
    state.units[slot].damage = 3;
    state.players[1].spellbook.push(card("Zap!"));
    activate(&mut state, dyrodor);
    assert_eq!(unit(&state, troll).damage, 0);
    let registry = StaticScriptRegistry::build();
    act(&mut state, &registry, 1, Action::DeclareDrawSplit { sites: 0 });
    act(&mut state, &registry, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Spellbook });
    assert!(state.unit_index(gawain).is_none());
    assert_eq!(state.players[1].hand.as_slice(), &[card("Zap!")]);
}

#[test]
fn bruin_takes_searing_truth_and_a_strike_made_by_an_ability() {
    let registry = StaticScriptRegistry::build();
    for disabled in [false, true] {
        let mut state = realm();
        let avatar = state.players[1].avatar_unit_id;
        let bruin = summon(&mut state, "Bruin", 1, 8);
        let slot = state.unit_index(bruin).unwrap();
        state.units[slot].silenced = disabled;
        let hurt = |state: &GameState| (20 - unit(state, avatar).life, unit(state, bruin).damage);

        let mut truth = state.clone();
        truth.players[1].spellbook.extend([card("Zap!"), card("Bosk Troll")]);
        let spell = cast(&mut truth, "Searing Truth", None, Some(avatar));
        act(&mut truth, &registry, 0, spell);
        assert_eq!(hurt(&truth), if disabled { (2, 0) } else { (0, 2) }, "Searing Truth");

        let striker = summon(&mut state, "Bosk Troll", 0, 6);
        sorcery_engine::engine::strike_unit(&mut state, striker, avatar);
        assert_eq!(hurt(&state), if disabled { (3, 0) } else { (0, 3) }, "a strike outside a fight");
    }
}
