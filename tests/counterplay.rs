use sorcery_engine::engine::Placement;
use sorcery_engine::engine::SiteSelection;
use sorcery_engine::engine::Activation;
use sorcery_engine::engine::{CastSource, CastTarget, MovementTarget};
use sorcery_engine::actions::{expand_actions_without_hooks, expand_actions_with};
use sorcery_engine::cards::card_by_name;
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format, create_game_with_first, PullApartSource, SiteTarget};
use sorcery_engine::grid::{Loc, Region};
use sorcery_engine::state::{Artifact, GameFormat, GameState, Phase, Site};
use sorcery_engine::StaticScriptRegistry;

fn realm(spell: &str) -> GameState {
    realm_with_driver(spell)
}

fn realm_with_driver(spell: &str) -> GameState {
    let deck = || DeckSpec {
        collection: Vec::new(),
        avatar: card_by_name("Avatar of Fire").unwrap(),
        spellbook: vec![],
        atlas: vec![],
    };
    let mut state = create_game_in_format([deck(), deck()], 17, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    state.players[0].hand.push(card_by_name(spell).unwrap());
    for (sq, slot) in state.sites.iter_mut().enumerate() {
        let card = if sq == 2 { "Active Volcano" } else { "Valley" };
        *slot = Some(Site::played(card_by_name(card).unwrap(), 0, sq as u8));
    }
    assert!(state.pay_mana(0, 10));
    state
}

fn cast_actions(state: &GameState) -> Vec<Action> {
    expand_actions_without_hooks(state, 0)
        .into_iter()
        .filter(|action| matches!(action, Action::CastMagic { .. }))
        .collect()
}

fn apply(state: &mut GameState, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(
        state,
        0,
        action,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
}

fn minion(state: &mut GameState, name: &str, player: u8, sq: u8) -> u16 {
    summon_token_at(state, name, player, sq, Region::Surface).unwrap()
}

#[test]
fn abundance_grants_spendable_mana_to_each_affected_sites_controller() {
    let mut state = realm("Abundance");
    let stream = card_by_name("Stream").unwrap();
    for sq in [12, 17] {
        state.sites[sq as usize] = Some(Site::played(stream, 0, sq));
    }
    state.sites[13].as_mut().unwrap().controller = 1;
    let cost = u16::from(card_by_name("Abundance").unwrap().def().cost.unwrap());
    let mana = state.available_mana(0);

    apply(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 12 }).unwrap();

    assert_eq!(state.available_mana(0), mana - cost + 3);
    assert_eq!(state.available_mana(1), 0);
    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(state.available_mana(1), 2);
}

#[test]
fn orm_infestor_damages_the_site_controller_and_heals_its_own_controller() {
    let mut state = realm("Bone Spear");
    let sq = 12;
    state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 1, sq));
    let orm = minion(&mut state, "Orm Infestor", 0, sq);
    let orm_index = state.unit_index(orm).unwrap();
    state.units[orm_index].region = Region::Underground;
    let enemy_life = state.avatar_of(1).unwrap().life;
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].life = 10;

    apply(&mut state, Action::EndTurn).unwrap();

    assert_eq!(state.avatar_of(1).unwrap().life, enemy_life - 1);
    assert_eq!(state.avatar_of(0).unwrap().life, 11);
}

#[test]
fn orm_infestor_breaks_site_ward_without_healing_above_printed_life() {
    let mut state = realm("Bone Spear");
    let sq = 12;
    let mut site = Site::played(card_by_name("Valley").unwrap(), 1, sq);
    site.ward = true;
    state.sites[sq as usize] = Some(site);
    minion(&mut state, "Orm Infestor", 0, sq);
    let life = [0, 1].map(|player| state.avatar_of(player).unwrap().life);

    apply(&mut state, Action::EndTurn).unwrap();

    assert!(!state.sites[sq as usize].unwrap().ward);
    assert_eq!([0, 1].map(|player| state.avatar_of(player).unwrap().life), life);
}

#[test]
fn orm_infestor_resolves_damage_before_healing_at_deaths_door() {
    let mut state = realm("Bone Spear");
    minion(&mut state, "Orm Infestor", 0, 12);
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].life = 1;

    apply(&mut state, Action::EndTurn).unwrap();

    let avatar = state.avatar_of(0).unwrap();
    assert_eq!(avatar.life, 0);
    assert!(avatar.deaths_door);
    assert_ne!(state.phase, Phase::Over);
}

#[test]
fn targeted_area_checks_the_site_ward_before_collecting_occupants() {
    for hostile in [true, false] {
        let mut state = realm("Minor Explosion");
        let sq = 3;
        state.sites[3] = Some(Site::played(card_by_name("Active Volcano").unwrap(), hostile as u8, sq));
        state.sites[3].as_mut().unwrap().ward = true;
        state.sites[4] = Some(Site::played(card_by_name("Active Volcano").unwrap(), 0, 4));
        let ally = minion(&mut state, "Greater Blood Demon", 0, sq);
        let foe = minion(&mut state, "Field Laborers", 1, sq);
        let i = state.unit_index(foe).unwrap();
        state.units[i].ward = true;
        let cast = Action::CastMagic {
            hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(sq), target_unit: None,
        };
        assert!(cast_actions(&state).contains(&cast));
        apply(&mut state, cast).unwrap();
        assert_eq!(state.sites[3].unwrap().ward, !hostile);
        assert_eq!(state.units[state.unit_index(foe).unwrap()].ward, hostile);
        assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, if hostile { 0 } else { 3 });
        assert_eq!(state.players[0].cemetery.as_slice(), [card_by_name("Minor Explosion").unwrap()]);
    }
}

#[test]
fn poison_nova_is_lethal_to_other_nearby_minions_on_both_sides() {
    let mut state = realm("Poison Nova");
    let ally = minion(&mut state, "Greater Blood Demon", 0, 3);
    let enemy = minion(&mut state, "Greater Blood Demon", 1, 6);
    let far = minion(&mut state, "Greater Blood Demon", 1, 14);
    let warded = minion(&mut state, "Field Laborers", 1, 7);
    let phoenix = minion(&mut state, "Askelon Phoenix", 1, 7);
    let wi = state.unit_index(warded).unwrap();
    state.units[wi].ward = true;
    let life = state.avatar_of(0).unwrap().life;
    let action = cast_actions(&state)[0];
    apply(&mut state, action).unwrap();
    assert!(state.unit_index(ally).is_none());
    assert!(state.unit_index(enemy).is_none());
    assert!(state.unit_index(far).is_some());
    assert!(!state.units[state.unit_index(warded).unwrap()].ward);
    let phoenix = &state.units[state.unit_index(phoenix).expect("Phoenix replaces the lethal Fire damage")];
    assert_eq!(phoenix.damage, 0);
    assert_eq!(state.unit_attack(phoenix), 5);
    assert_eq!(state.avatar_of(0).unwrap().life, life);
}

#[test]
fn shield_maidens_can_reduce_poison_nova_to_zero_before_lethal() {
    let mut state = realm("Poison Nova");
    let maidens = minion(&mut state, "Shield Maidens", 1, 3);
    let protected = minion(&mut state, "Bosk Troll", 1, 7);
    let opposing = minion(&mut state, "Bosk Troll", 0, 7);
    let action = cast_actions(&state)[0];
    apply(&mut state, action).unwrap();
    for unit in [maidens, protected] {
        assert_eq!(state.units[state.unit_index(unit).unwrap()].damage, 0);
    }
    assert!(state.unit_index(opposing).is_none());
}

#[test]
fn holy_nova_can_break_an_allied_site_ward_and_hits_only_enemies() {
    holy_nova_warded_site();
}

fn holy_nova_warded_site() {
    let mut state = realm_with_driver("Holy Nova");
    state.sites[12].as_mut().unwrap().ward = true;
    let ally = minion(&mut state, "Greater Blood Demon", 0, 11);
    let enemies = [12, 11, 6].map(|sq| minion(&mut state, "Greater Blood Demon", 1, sq));
    let action = cast_actions(&state)
        .into_iter()
        .find(|action| {
            matches!(
                action,
                Action::CastMagic {
                    target_sq: Some(12),
                    target_unit: None,
                    ..
                }
            )
        })
        .expect("warded site can anchor Holy Nova");
    apply(&mut state, action).unwrap();
    assert!(!state.sites[12].unwrap().ward);
    assert_eq!(state.units[state.unit_index(ally).unwrap()].damage, 0);
    assert_eq!(
        enemies.map(|id| state.units[state.unit_index(id).unwrap()].damage),
        [3, 2, 1]
    );
}

#[test]
fn begone_banishes_only_evil_minions_regardless_of_distance_and_ward() {
    let mut state = realm("Begone!");
    let evil = minion(&mut state, "Greater Blood Demon", 1, 14);
    let wi = state.unit_index(evil).unwrap();
    state.units[wi].ward = true;
    let ordinary = minion(&mut state, "Field Laborers", 1, 7);
    let caster = state.avatar_of(0).unwrap().id;
    let action = |target_unit| Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(target_unit),
    };
    assert_eq!(cast_actions(&state), vec![action(evil)]);
    assert!(apply(&mut state, action(ordinary)).is_err());
    assert_eq!(state.available_mana(0), 10);
    apply(&mut state, action(evil)).unwrap();
    assert!(state.unit_index(evil).is_none());
    assert!(
        state.players[1]
            .banished
            .contains(&card_by_name("Greater Blood Demon").unwrap())
    );
}

#[test]
fn disintegrate_banishes_nearby_minion_and_its_carried_artifact() {
    let mut state = realm("Disintegrate");
    let target = minion(&mut state, "Field Laborers", 1, 7);
    minion(&mut state, "Field Laborers", 1, 14);
    let art_id = state.alloc_id();
    let art = card_by_name("Bull Whip").unwrap();
    state.artifacts.push(Artifact {
        facing: 0,
        id: art_id,
        card: art,
        owner: 0,
        controller: 1,
        sq: 7,
        region: Region::Surface,
        carried_by: Some(target),
        tapped: false,
    });
    let actions = cast_actions(&state);
    assert_eq!(actions.len(), 1);
    apply(&mut state, actions[0]).unwrap();
    assert!(state.unit_index(target).is_none());
    assert!(state.artifacts.is_empty());
    assert!(state.players[0].banished.contains(&art));
}

#[test]
fn persecutor_can_brand_a_warded_enemy_for_begone_once_per_turn() {
    let mut state = realm("Begone!");
    let caster = state.avatar_of(0).unwrap().id;
    let ci = state.unit_index(caster).unwrap();
    state.units[ci].card = card_by_name("Persecutor").unwrap();
    let enemy = minion(&mut state, "Field Laborers", 1, 7);
    let ei = state.unit_index(enemy).unwrap();
    state.units[ei].ward = true;
    let brand = Action::ActivateAbility {
        source_id: caster,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(enemy) },
    };
    assert!(cast_actions(&state).is_empty());
    assert!(expand_actions_without_hooks(&state, 0).contains(&brand));
    apply(&mut state, brand).unwrap();
    assert!(state.units[ei].ward);
    assert!(!expand_actions_without_hooks(&state, 0).contains(&brand));
    assert!(apply(&mut state, brand).is_err());
    let action = cast_actions(&state)[0];
    apply(&mut state, action).unwrap();
    assert!(state.unit_index(enemy).is_none());
}

#[test]
fn persecutor_steps_toward_the_closest_evil_by_a_legal_route() {
    let mut state = realm("Begone!");
    let caster = state.avatar_of(0).unwrap().id;
    let ci = state.unit_index(caster).unwrap();
    state.units[ci].card = card_by_name("Persecutor").unwrap();
    state.units[ci].tapped = true;
    state.sites[7] = None;
    state.sites[3] = None;
    minion(&mut state, "Greater Blood Demon", 1, 12);
    let step = |sq| Action::ActivateAbility {
        source_id: caster,
        ability: Activation::Printed { slot: 0, target_sq: Some(sq), target_unit: None },
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&step(1)));
    assert!(apply(&mut state, step(7)).is_err());
    apply(&mut state, step(1)).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().sq, 1);
    assert!(state.avatar_of(0).unwrap().tapped);
}

#[test]
fn smite_allows_a_non_spellcaster_ally_to_strike_an_adjacent_enemy() {
    let mut state = realm("Smite");
    let caster = minion(&mut state, "Brown Bears", 0, 12);
    let enemy = minion(&mut state, "Field Laborers", 1, 11);
    let power = state.unit_attack(&state.units[state.unit_index(caster).unwrap()]);
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(enemy),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    apply(&mut state, action).unwrap();
    let remaining = state.unit_index(enemy).map(|i| state.units[i].damage);
    assert!(remaining.is_none() || remaining == Some(power));
    assert!(!state.units[state.unit_index(caster).unwrap()].tapped);
}

#[test]
fn smite_uses_the_striking_units_element() {
    let mut state = realm("Smite");
    let caster = minion(&mut state, "Ignis Rex", 0, 12);
    let phoenix = minion(&mut state, "Askelon Phoenix", 1, 11);
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(phoenix),
    };
    assert!(cast_actions(&state).contains(&action));
    apply(&mut state, action).unwrap();
    let target = &state.units[state.unit_index(phoenix).expect("Phoenix replaces the Fire strike")];
    assert_eq!(target.damage, 0);
    assert_eq!(state.unit_attack(target), 5);
}

#[test]
fn amulet_blocks_disintegrate_and_smite() {
    let mut state = realm("Disintegrate");
    let caster = state.players[0].avatar_unit_id;
    let target = minion(&mut state, "Bosk Troll", 1, 3);
    let amulet = loose_artifact(&mut state, "Amulet of Niniane", 3);
    state.artifacts.iter_mut().find(|artifact| artifact.id == amulet).unwrap().carried_by = Some(target);
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: caster,
        target_sq: None,
        target_unit: Some(target),
    };
    assert!(!cast_actions(&state).contains(&cast));
    assert!(apply(&mut state, cast).is_err());
    // Smite says "target", so the spell does the targeting, not the ally that strikes.
    state.players[0].hand[0] = card_by_name("Smite").unwrap();
    assert!(!cast_actions(&state).contains(&cast));
    assert!(apply(&mut state, cast.clone()).is_err());
    state.artifacts.clear();
    assert!(cast_actions(&state).contains(&cast));
}

#[test]
fn amulet_blocks_arc_lightning_until_it_is_dropped() {
    amulet_blocks_arc_lightning();
}

fn amulet_blocks_arc_lightning() {
    let mut state = depth_cast_realm_with_driver("Arc Lightning");
    let caster_id = state.players[0].avatar_unit_id;
    let target = minion(&mut state, "Bosk Troll", 1, 3);
    let amulet = loose_artifact(&mut state, "Amulet of Niniane", 3);
    let artifact_index = state.artifacts.iter().position(|artifact| artifact.id == amulet).unwrap();
    state.artifacts[artifact_index].carried_by = Some(target);
    let spell = Action::CastMagic {
        hand_idx: 0,
        caster_id,
        target_sq: Some(3),
        target_unit: Some(target),
    };
    let before = state.available_mana(0);
    assert!(!cast_actions(&state).contains(&spell));
    assert!(apply(&mut state, spell).is_err());
    assert_eq!(state.available_mana(0), before);
    assert_eq!(state.players[0].hand.len(), 1);
    state.artifacts[artifact_index].carried_by = None;
    assert!(cast_actions(&state).contains(&spell));
    apply(&mut state, spell).unwrap();
    assert!(state.unit_index(target).is_none());
}

#[test]
fn arc_lightning_targets_nearby_units_in_its_region_and_breaks_ward_on_resolution() {
    arc_lightning_targets_nearby_units();
}

fn arc_lightning_targets_nearby_units() {
    let mut state = depth_cast_realm_with_driver("Arc Lightning");
    let caster_id = state.players[0].avatar_unit_id;
    let warded = minion(&mut state, "Bosk Troll", 1, 8);
    let ally = minion(&mut state, "Ignis Rex", 0, 2);
    let distant = minion(&mut state, "Bosk Troll", 1, 18);
    let hidden = minion(&mut state, "Bosk Troll", 1, 3);
    let underground = summon_token_at(&mut state, "Cave Trolls", 1, 8, Region::Underground).unwrap();
    let hidden_index = state.unit_index(hidden).unwrap();
    state.units[hidden_index].stealth = true;
    let warded_index = state.unit_index(warded).unwrap();
    state.units[warded_index].ward = true;
    let cast = |id, sq| Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: Some(id),
    };
    let offered = cast_actions(&state);
    assert!(offered.contains(&cast(warded, 8)));
    assert!(offered.contains(&cast(ally, 2)));
    let before = state.available_mana(0);
    for illegal in [cast(distant, 18), cast(underground, 8), cast(hidden, 3), cast(warded, 7)] {
        assert!(!offered.contains(&illegal));
        assert!(apply(&mut state, illegal).is_err());
    }
    assert_eq!(state.available_mana(0), before);
    assert!(state.units[warded_index].ward);
    let mut friendly = state.clone();
    apply(&mut friendly, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: None, target_unit: Some(ally),
    }).unwrap();
    assert_eq!(friendly.units[friendly.unit_index(ally).unwrap()].damage, 4);
    apply(&mut state, cast(warded, 8)).unwrap();
    assert_eq!(state.units[warded_index].damage, 0);
    assert!(!state.units[warded_index].ward);
}

#[test]
fn a_registered_cast_hook_still_takes_precedence_over_a_typed_program() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry};

    struct Override;
    impl ScriptRegistry for Override {
        fn on_cast(&self, card: CardId) -> Option<HookFn> {
            fn keep_target_alive(_state: &mut GameState, _ctx: &EffectCtx) {}
            (card.def().name == "Arc Lightning").then_some(keep_target_alive)
        }
    }

    let mut state = depth_cast_realm_with_driver("Arc Lightning");
    let target = minion(&mut state, "Field Laborers", 1, 8);
    let action = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(8),
        target_unit: Some(target),
    };
    apply_action_with::<false, _>(&mut state, 0, action, &Override, &mut Vec::new()).unwrap();
    assert_eq!(state.units[state.unit_index(target).unwrap()].damage, 0);
}

#[test]
#[cfg(feature = "ecs-replay")]
fn typed_spell_casts_record_their_routes_and_match_at_death_boundaries() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::ecs::snapshot::attempt;
    use sorcery_engine::effects::{EffectCtx, HookFn, NativeCast, ScriptRegistry};

    struct CastAndDeathrites(StaticScriptRegistry);

    impl ScriptRegistry for CastAndDeathrites {
        fn on_cast(&self, card: CardId) -> Option<HookFn> {
            self.0.on_cast(card)
        }

        fn native_cast(&self, card: CardId) -> Option<NativeCast> {
            self.0.native_cast(card)
        }

        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            fn fire(_state: &mut GameState, _ctx: &EffectCtx) {}
            (card.def().name == "Field Laborers").then_some(fire)
        }
    }

    let registry = CastAndDeathrites(StaticScriptRegistry::build());
    for (spell, route) in [
        ("Arc Lightning", "Program"), ("Holy Nova", "Native"), ("Zap!", "Program"),
    ] {
        let nova = spell == "Holy Nova";
        let [first, replay] = [(); 2].map(|()| {
            let mut state = depth_cast_realm_with_driver(spell);
            let zap = spell == "Zap!";
            let target = minion(&mut state, "Field Laborers", 1, if zap { 18 } else { 8 });
            if zap {
                let index = state.unit_index(target).unwrap();
                state.units[index].damage = 1;
            }
            let second = minion(&mut state, "Field Laborers", 1, 7);
            let protected = minion(&mut state, "Field Laborers", 1, 9);
            let anchor = if nova {
                let anchor = minion(&mut state, "Field Laborers", 0, 8);
                for id in [anchor, protected] {
                    let index = state.unit_index(id).unwrap();
                    state.units[index].ward = true;
                }
                anchor
            } else {
                target
            };
            let action = Action::CastMagic {
                hand_idx: 0,
                caster_id: state.players[0].avatar_unit_id,
                target_sq: None,
                target_unit: Some(anchor),
            };
            let mana = state.available_mana(0);
            let card = card_by_name(spell).unwrap();
            let mut replay = vec![attempt(&mut state, 0, 0, action, &registry)];
            assert_eq!(replay[0]["result"]["variant"], "Advanced", "{spell}: {}", replay[0]["result"]);
            let routes = replay[0]["clause_routes"].as_array().unwrap();
            assert_eq!(routes.len(), 1);
            assert_eq!(routes[0]["route"], route);
            assert_eq!(routes[0]["card_name"], spell);
            assert_eq!(routes[0]["hook"], "Cast");
            assert_eq!(routes[0]["ordinal"], 0);
            let mut boundaries = vec![access_boundary(&state)];
            if nova {
                // Both unprotected hits must settle together into one ordering
                // decision. The third hit consumes its own ward in the batch.
                let choose = Action::OrderDeathrite { unit_id: second };
                let offered = expand_actions_with(&state, 1, &registry);
                assert_eq!(offered, [Action::OrderDeathrite { unit_id: target }, choose]);
                assert!(!state.units[state.unit_index(anchor).unwrap()].ward);
                assert!(!state.units[state.unit_index(protected).unwrap()].ward);
                let continuation = &replay[0]["snapshot"]["death_flow"]["continuation"];
                assert_eq!(continuation["variant"], "Program");
                assert_eq!(continuation["fields"]["pc"], 1);
                let driver = &replay[0]["snapshot"]["death_flow"]["frames"]["driver"];
                let stack = driver["stack"].as_array().unwrap();
                assert_eq!(stack.len(), 3);
                assert_eq!(stack[0]["id"], continuation["fields"]["id"]);
                assert_eq!(stack[0]["payload"]["variant"], "Program");
                assert_eq!(stack[0]["slot"]["fields"], stack[1]["id"]);
                assert_eq!(stack[1]["payload"]["variant"], "Settlement");
                assert_eq!(driver["decision"]["owner"], stack[2]["id"]);
                replay.push(attempt(&mut state, 1, 0, choose, &registry));
                assert_eq!(replay[1]["result"]["variant"], "Refused");
                assert_eq!(access_boundary(&state), boundaries[0]);
                replay.push(attempt(&mut state, 2, 1, choose, &registry));
                assert_eq!(replay[2]["result"]["variant"], "Advanced");
                assert!(state.unit_index(second).is_none());
                assert_eq!(state.units[state.unit_index(protected).unwrap()].damage, 0);
                boundaries.push(access_boundary(&state));
            }
            assert_eq!(state.available_mana(0), mana - u16::from(card.def().cost.unwrap()));
            assert_eq!(state.players[0].cemetery.iter().filter(|&&id| id == card).count(), 1);
            assert!(state.unit_index(target).is_none());
            let parity: Vec<_> = replay.iter().map(|attempt| {
                ["result", "offers_before", "offers", "events", "random", "observations"]
                    .map(|key| attempt[key].to_string())
            }).collect();            (parity, boundaries)
        });
        assert_eq!(first, replay);
    }
}

#[test]
fn bury_and_drown_distinguish_the_amulet_from_its_bearer() {
    for name in ["Bury", "Drown"] {
        let mut state = depth_cast_realm(name);
        let caster_id = state.players[0].avatar_unit_id;
        let bearer = minion(&mut state, "Bosk Troll", 1, 3);
        let amulet = loose_artifact(&mut state, "Amulet of Niniane", 3);
        state.artifacts.iter_mut().find(|artifact| artifact.id == amulet).unwrap().carried_by = Some(bearer);
        let cast = |id| Action::CastMagic {
            hand_idx: 0, caster_id, target_sq: None, target_unit: Some(id),
        };
        let offered = cast_actions(&state);
        assert!(offered.contains(&cast(amulet)));
        assert!(!offered.contains(&cast(bearer)));
        assert!(apply(&mut state, cast(bearer)).is_err());
        assert_eq!(state.players[0].hand.len(), 1);
    }
}

#[test]
fn zap_can_target_a_distant_unit_in_its_region() {
    zap_targets_in_its_region();
}

fn zap_targets_in_its_region() {
    let mut state = depth_cast_realm_with_driver("Zap!");
    let caster_id = state.players[0].avatar_unit_id;
    let target = minion(&mut state, "Bosk Troll", 1, 18);
    let underground = summon_token_at(&mut state, "Cave Trolls", 1, 3, Region::Underground).unwrap();
    let cast = |id, sq| Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: Some(id),
    };
    let offered = cast_actions(&state);
    assert!(offered.contains(&cast(target, 18)));
    assert!(!offered.contains(&cast(underground, 3)));
    assert!(apply(&mut state, cast(underground, 3)).is_err());
    apply(&mut state, cast(target, 18)).unwrap();
    assert_eq!(state.units[state.unit_index(target).unwrap()].damage, 1);
}

#[test]
fn necromancer_summons_one_skeleton_per_turn_and_cannot_repeat_the_ability() {
    let mut state = realm("Begone!");
    let caster = state.avatar_of(0).unwrap().id;
    let ci = state.unit_index(caster).unwrap();
    state.units[ci].card = card_by_name("Necromancer").unwrap();
    let raise = Action::ActivateAbility {
        source_id: caster,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    };
    let registry = StaticScriptRegistry::build();
    assert!(expand_actions_with(&state, 0, &registry).contains(&raise));
    apply(&mut state, raise).unwrap();
    assert_eq!(state.available_mana(0), 9);
    assert!(apply(&mut state, raise).is_err());
    assert!(!expand_actions_with(&state, 0, &registry).contains(&raise));
    assert_eq!(state.available_mana(0), 9);
    assert_eq!(
        state
            .units
            .iter()
            .filter(|u| u.card.def().name == "Skeleton")
            .count(),
        1
    );
}

#[test]
fn savior_can_ward_a_newly_summoned_enemy_minion_and_rejects_other_targets() {
    let mut state = realm("Begone!");
    let caster = state.avatar_of(0).unwrap().id;
    let ci = state.unit_index(caster).unwrap();
    state.units[ci].card = card_by_name("Savior").unwrap();
    let innocent = minion(&mut state, "Field Laborers", 1, 7);
    let evil = minion(&mut state, "Greater Blood Demon", 1, 7);
    let ward = |target| Action::ActivateAbility {
        source_id: caster,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: Some(target) },
    };
    let actions = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(actions.contains(&ward(innocent)));
    assert!(!actions.contains(&ward(evil)));
    assert!(apply(&mut state, ward(evil)).is_err());
    assert_eq!(state.available_mana(0), 10);
    apply(&mut state, ward(innocent)).unwrap();
    assert!(state.units[state.unit_index(innocent).unwrap()].ward);
}

#[test]
fn sorcerer_rejects_unrequested_targets_without_spending_its_tap() {
    let mut state = realm("Begone!");
    let caster = state.avatar_of(0).unwrap().id;
    let ci = state.unit_index(caster).unwrap();
    state.units[ci].card = card_by_name("Sorcerer").unwrap();
    state.players[0]
        .spellbook
        .push(card_by_name("Smite").unwrap());
    let draw = |target_sq| Action::ActivateAbility {
        source_id: caster,
        ability: Activation::Printed { slot: 0, target_sq, target_unit: None },
    };
    assert!(apply(&mut state, draw(Some(7))).is_err());
    assert!(!state.avatar_of(0).unwrap().tapped);
    apply(&mut state, draw(None)).unwrap();
    assert!(state.avatar_of(0).unwrap().tapped);
    assert!(
        state.players[0]
            .hand
            .contains(&card_by_name("Smite").unwrap())
    );
}

fn put_site_in_play(state: &mut GameState, name: &str) {
    state.sites[1] = None;
    state.players[0].hand.clear();
    state.players[0].hand.push(card_by_name(name).unwrap());
    apply(state, Action::AvatarPlaySite { hand_idx: 0, sq: 1 }).unwrap();
}

#[test]
fn spike_trap_is_disguised_until_its_owner_pays_and_chooses_a_unit() {
    let mut state = realm("Begone!");
    put_site_in_play(&mut state, "Spike Trap");
    assert_eq!(state.sites[1].unwrap().card.def().name, "Valley");
    let chosen = minion(&mut state, "Greater Blood Demon", 1, 1);
    let other = minion(&mut state, "Greater Blood Demon", 0, 1);
    let registry = StaticScriptRegistry::build();
    let action = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .find(|&action| {
            let mut scratch = state.clone();
            apply_action_with::<false, _>(&mut scratch, 0, action, &registry, &mut Vec::new())
                .is_ok()
                && scratch.units[scratch.unit_index(chosen).unwrap()].damage == 3
        })
        .expect("owner can spring Spike Trap against the chosen unit");
    let before = state.available_mana(0);
    apply(&mut state, action).unwrap();
    assert_eq!(state.available_mana(0), before - 1);
    assert_eq!(state.sites[1].unwrap().card.def().name, "Spike Trap");
    assert_eq!(state.units[state.unit_index(other).unwrap()].damage, 0);
    assert!(apply(&mut state, action).is_err());
    assert_eq!(state.available_mana(0), before - 1);
}

#[test]
fn sulfur_vents_hits_adjacent_minions_on_both_sides_and_consumes_ward() {
    let mut state = realm("Begone!");
    put_site_in_play(&mut state, "Sulfur Vents");
    let same = minion(&mut state, "Greater Blood Demon", 1, 1);
    let adjacent = minion(&mut state, "Greater Blood Demon", 0, 6);
    let phoenix = minion(&mut state, "Askelon Phoenix", 1, 6);
    let warded = minion(&mut state, "Field Laborers", 1, 0);
    let wi = state.unit_index(warded).unwrap();
    state.units[wi].ward = true;
    let diagonal = minion(&mut state, "Greater Blood Demon", 1, 7);
    let registry = StaticScriptRegistry::build();
    let action = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .find(|&action| {
            let mut scratch = state.clone();
            apply_action_with::<false, _>(&mut scratch, 0, action, &registry, &mut Vec::new())
                .is_ok()
                && scratch.sites[1].unwrap().card.def().name == "Sulfur Vents"
                && scratch.units[scratch.unit_index(same).unwrap()].damage == 1
        })
        .expect("Sulfur Vents can be sprung");
    apply(&mut state, action).unwrap();
    assert_eq!(state.units[state.unit_index(adjacent).unwrap()].damage, 1);
    assert_eq!(state.units[state.unit_index(diagonal).unwrap()].damage, 0);
    let phoenix = &state.units[state.unit_index(phoenix).unwrap()];
    assert_eq!(phoenix.damage, 0);
    assert_eq!(state.unit_attack(phoenix), 5);
    let saved = state.units[state.unit_index(warded).unwrap()];
    assert_eq!(saved.damage, 0);
    assert!(!saved.ward);
}

#[test]
fn smite_can_strike_an_enemy_sharing_the_casters_location() {
    let mut state = realm("Smite");
    let source = state.avatar_of(0).unwrap().id;
    let enemy = minion(&mut state, "Field Laborers", 1, 2);
    assert!(cast_actions(&state).contains(&Action::CastMagic {
        hand_idx: 0,
        caster_id: source,
        target_sq: None,
        target_unit: Some(enemy),
    }));
}

#[test]
fn supervolcano_requires_triple_fire_and_spares_subsurface_minions() {
    let mut state = realm("Begone!");
    put_site_in_play(&mut state, "Supervolcano");
    let surface = minion(&mut state, "Greater Blood Demon", 1, 14);
    let burrowed = summon_token_at(&mut state, "Entombed", 1, 14, Region::Underground).unwrap();
    let registry = StaticScriptRegistry::build();
    let spring = expand_actions_with(&state, 0, &registry)
        .into_iter()
        .find(|&action| {
            let mut scratch = state.clone();
            apply(&mut scratch, action).is_ok() && scratch.unit_index(surface).is_none()
        })
        .expect("triple Fire unlocks Supervolcano");
    state.sites[2].as_mut().unwrap().card = card_by_name("Valley").unwrap();
    assert!(!expand_actions_with(&state, 0, &registry).contains(&spring));
    assert!(apply(&mut state, spring).is_err());
    assert_eq!(state.sites[1].unwrap().card.def().name, "Wasteland");
    state.sites[2].as_mut().unwrap().card = card_by_name("Active Volcano").unwrap();
    apply(&mut state, spring).unwrap();
    assert!(state.unit_index(surface).is_none());
    assert!(state.unit_index(burrowed).is_some());
}

#[test]
fn sentinel_trap_fires_on_both_turns_and_rotates_clockwise() {
    let mut state = realm("Sentinel Trap");
    let avatar = state.avatar_of(0).unwrap().id;
    let ai = state.unit_index(avatar).unwrap();
    state.units[ai].sq = 7;
    apply(
        &mut state,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 7,
            region: Region::Surface,
        },
    )
    .unwrap();
    let north = minion(&mut state, "Field Laborers", 0, 12);
    let east = minion(&mut state, "Field Laborers", 1, 8);
    let below = summon_token_at(&mut state, "Entombed", 1, 12, Region::Underground).unwrap();
    apply(&mut state, Action::EndTurn).unwrap();
    assert!(state.unit_index(north).is_none());
    assert!(state.unit_index(east).is_some());
    assert!(state.unit_index(below).is_some());
    state.phase = Phase::Main;
    apply_action_with::<false, _>(
        &mut state,
        1,
        Action::EndTurn,
        &StaticScriptRegistry::build(),
        &mut Vec::new(),
    )
    .unwrap();
    assert!(state.unit_index(east).is_none());
}

#[test]
fn moving_to_attack_across_bottomless_pit_kills_the_mover_before_combat() {
    use sorcery_engine::engine::AttackTarget;
    let mut state = realm("Begone!");
    state.sites[3].as_mut().unwrap().card = card_by_name("Bottomless Pit").unwrap();
    state.sites[3].as_mut().unwrap().controller = 1;
    state.sites[4].as_mut().unwrap().controller = 1;
    let attacker = summon_token_at(&mut state, "Namira Cheetah", 0, 2, Region::Surface).unwrap();
    state.turn += 1;
    let action = Action::MoveAndAttack {
        attacker_id: attacker,
        dest: Loc {
            sq: 4,
            region: Region::Surface,
        },
        target: AttackTarget::Site,
    };
    let original_life = state.avatar_of(1).unwrap().life;
    apply(&mut state, action).unwrap();
    assert!(state.unit_index(attacker).is_none());
    assert_eq!(state.avatar_of(1).unwrap().life, original_life);
    assert!(!state.is_combat_pending());
}

#[test]
fn briar_patch_damages_a_mover_when_it_both_enters_and_leaves() {
    let mut state = realm("Begone!");
    state.sites[3].as_mut().unwrap().card = card_by_name("Briar Patch").unwrap();
    state.sites[3].as_mut().unwrap().controller = 1;
    let mover = minion(&mut state, "Namira Cheetah", 0, 2);
    state.turn += 1;
    apply(
        &mut state,
        Action::MoveUnit {
            unit_id: mover,
            dest: Loc {
                sq: 4,
                region: Region::Surface,
            },
        },
    )
    .unwrap();
    assert!(state.unit_index(mover).is_none());
}

#[test]
fn ghost_towns_temporary_mana_survives_loss_of_the_site_that_granted_it() {
    let mut state = realm("Ghost Town");
    state.gain_mana(0, 10);
    for (sq, site) in state.sites.iter_mut().enumerate() {
        if sq != 2 {
            *site = None;
        }
    }
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    state.sites[3].as_mut().unwrap().is_rubble = true;
    state.players[0].hand.push(card_by_name("Toolbox").unwrap());
    state.players[0]
        .hand
        .push(card_by_name("Amethyst Core").unwrap());
    let toolbox = Action::CastArtifact {
        hand_idx: 0,
        sq: 2,
        region: Region::Surface,
    };
    apply(&mut state, toolbox).unwrap();
    let core = Action::CastArtifact {
        hand_idx: 0,
        sq: 2,
        region: Region::Surface,
    };
    assert_eq!(apply(&mut state, core), Err("not enough mana"));
}

#[test]
fn eriks_curiosa_can_be_ripped_after_it_is_picked_up_even_with_an_empty_collection() {
    let mut state = realm("Erik's Curiosa");
    let avatar = state.avatar_of(0).unwrap().id;
    apply(
        &mut state,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    )
    .unwrap();
    let artifact_id = state.artifacts[0].id;
    let rip = Action::ActivateAbility {
        source_id: artifact_id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    };
    let registry = StaticScriptRegistry::build();
    assert!(!expand_actions_with(&state, 0, &registry).contains(&rip));
    apply(
        &mut state,
        Action::PickUp {
            unit_id: avatar,
            artifact_id,
        },
    )
    .unwrap();
    assert!(expand_actions_with(&state, 0, &registry).contains(&rip));
    apply(&mut state, rip).unwrap();
    assert!(state.artifacts.is_empty());
    assert_eq!(
        state.players[0].banished.as_slice(),
        &[card_by_name("Erik's Curiosa").unwrap()]
    );
    assert!(!state.decked_out);
}

fn carried_curiosa(state: &mut GameState, owner: u8) -> Action {
    let avatar = state.avatar_of(0).unwrap().id;
    apply(
        &mut *state,
        Action::CastArtifact {
            hand_idx: 0,
            sq: 2,
            region: Region::Surface,
        },
    )
    .unwrap();
    let artifact_id = state.artifacts[0].id;
    state.artifacts[0].owner = owner;
    apply(
        state,
        Action::PickUp {
            unit_id: avatar,
            artifact_id,
        },
    )
    .unwrap();
    Action::ActivateAbility {
        source_id: artifact_id,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    }
}

fn access_boundary(state: &GameState) -> String {
    let offers = [0, 1].map(|player| expand_actions_without_hooks(state, player));
    let boundary = format!("{} {offers:?}", state.action_player());
    #[cfg(feature = "ecs-replay")]
    let boundary = format!("{boundary} {}", sorcery_engine::ecs::snapshot::capture_death_parity(state));
    boundary
}

#[test]
fn eriks_curiosa_respects_the_bureaus_access_timing() {
    let [first, replay] = [trace_curiosa_access(), trace_curiosa_access()];
    assert_eq!(first, replay);
}

fn trace_curiosa_access() -> Vec<String> {
    let mut state = realm_with_driver("Erik's Curiosa");
    let mut boundaries = Vec::new();
    state.sites[3] = Some(Site::played(
        card_by_name("Bureau of Occult Control").unwrap(),
        1,
        3,
    ));
    state.players[0]
        .collection
        .push(card_by_name("Toolbox").unwrap());
    let rip = carried_curiosa(&mut state, 0);
    apply(&mut state, rip).unwrap();
    boundaries.push(access_boundary(&state));
    assert_eq!(
        state.artifacts.len(),
        1,
        "choose whether to pay access before ripping"
    );
    let toolbox = state.players[0].collection[0];
    let mana = state.available_mana(0);
    let mut decline = state.clone();
    apply(&mut decline, Action::ChoosePayment { pay: false }).unwrap();
    boundaries.push(access_boundary(&decline));
    assert_eq!(decline.available_mana(0), mana);
    assert!(decline.artifacts.is_empty());
    assert_eq!(decline.players[0].collection, [toolbox]);
    assert!(!decline.has_pending_response());

    let before = format!("{state:?}");
    assert!(apply(&mut state, Action::DrawFromCollection { card: toolbox }).is_err());
    assert_eq!(format!("{state:?}"), before);
    apply(&mut state, Action::ChoosePayment { pay: true }).unwrap();
    boundaries.push(access_boundary(&state));
    assert_eq!(state.available_mana(0), mana - 2);
    assert!(state.artifacts.is_empty());
    apply(&mut state, Action::DrawFromCollection { card: toolbox }).unwrap();
    boundaries.push(access_boundary(&state));
    assert_eq!(state.available_mana(0), mana - 2);
    assert_eq!(state.players[0].hand.as_slice(), &[toolbox]);
    boundaries
}

#[test]
fn eriks_curiosa_lets_its_owner_concede_before_the_controller_draws() {
    eriks_curiosa_lets_its_owner_concede_before_the_controller_draws_with_driver();
}

fn eriks_curiosa_lets_its_owner_concede_before_the_controller_draws_with_driver() {
    let mut state = realm_with_driver("Erik's Curiosa");
    let toolbox = card_by_name("Toolbox").unwrap();
    let pond = card_by_name("Pond").unwrap();
    let owners_card = card_by_name("Fertile Earth").unwrap();
    state.players[0].collection.extend([toolbox, pond, pond]);
    state.players[1].collection.push(owners_card);
    let rip = carried_curiosa(&mut state, 1);
    apply(&mut state, rip).unwrap();

    let registry = StaticScriptRegistry::build();
    assert_eq!(state.action_player(), 1);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    assert_eq!(state.artifacts.len(), 1);
    let response = Action::RespondToRip { concede: false };
    assert!(apply(&mut state, response).is_err());

    let mut conceded = state.clone();
    apply_action_with::<false, _>(
        &mut conceded,
        1,
        Action::RespondToRip { concede: true },
        &registry,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(conceded.winner, Some(0));
    assert_eq!(conceded.artifacts.len(), 1);
    assert_eq!(conceded.players[0].collection, [toolbox, pond, pond]);

    apply_action_with::<false, _>(&mut state, 1, response, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.action_player(), 0);
    assert_eq!(
        state.players[1].banished.as_slice(),
        &[card_by_name("Erik's Curiosa").unwrap()]
    );
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    assert_eq!(
        expand_actions_with(&state, 0, &registry),
        [
            Action::DrawFromCollection { card: toolbox },
            Action::DrawFromCollection { card: pond },
        ]
    );
    assert!(apply(&mut state, Action::DrawFromCollection { card: owners_card }).is_err());
    assert_eq!(state.players[1].collection, [owners_card]);
    apply(&mut state, Action::DrawFromCollection { card: pond }).unwrap();
    assert_eq!(state.players[0].hand.as_slice(), &[pond]);
    assert_eq!(state.players[0].collection, [toolbox, pond]);
    assert!(!state.has_pending_response());
}

#[test]
fn acid_rain_silences_carried_curiosa() {
    let mut state = realm("Erik's Curiosa");
    for sq in [3, 7] {
        state.sites[sq as usize] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq));
    }
    let rip = carried_curiosa(&mut state, 0);
    state.players[0]
        .hand
        .push(card_by_name("Acid Rain").unwrap());
    apply(
        &mut state,
        Action::CastAura {
            hand_idx: 0,
            anchor_sq: 2,
        },
    )
    .unwrap();
    assert!(!expand_actions_with(&state, 0, &StaticScriptRegistry::build()).contains(&rip));
    assert!(apply(&mut state, rip).is_err());
    assert_eq!(state.artifacts.len(), 1);
}

fn hounds_realm() -> GameState {
    let mut state = realm("Release the Hounds");
    state.sites[1] = Some(Site::played(card_by_name("Arid Desert").unwrap(), 0, 1));
    state
}

#[test]
fn release_the_hounds_consumes_up_to_two_copies_and_charges_only_new_hounds() {
    use sorcery_engine::cards::Keywords;

    let hellhounds = card_by_name("Hellhounds").unwrap();
    for copies in 0..=3 {
        let mut state = hounds_realm();
        let other = card_by_name("Toolbox").unwrap();
        state.players[0].collection = vec![hellhounds; copies];
        state.players[0].collection.push(other);
        state.players[1].collection.push(hellhounds);

        let existing = minion(&mut state, "Hellhounds", 0, 1);
        let avatar_slot = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[avatar_slot].sq = 3;
        let caster = minion(&mut state, "Apprentice Wizard", 0, 2);
        let caster_slot = state.unit_index(caster).unwrap();
        state.units[caster_slot].extra_keywords.0 |= Keywords::SPELLCASTER;
        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: None,
            target_unit: None,
        };
        let registry = StaticScriptRegistry::build();
        assert!(expand_actions_with(&state, 0, &registry).contains(&cast));
        let mana = state.available_mana(0);
        apply(&mut state, cast).unwrap();

        let spawned: Vec<_> = state
            .units
            .iter()
            .filter(|unit| unit.card == hellhounds && unit.id != existing)
            .copied()
            .collect();
        assert_eq!(spawned.len(), copies.min(2));
        assert_eq!(state.available_mana(0), mana - 7);
        assert_eq!(state.players[1].collection, [hellhounds]);
        assert_eq!(
            state.players[0].collection.len(),
            1 + copies.saturating_sub(2)
        );
        assert!(state.players[0].collection.contains(&other));
        assert!(
            !state
                .unit_keywords(&state.units[state.unit_index(existing).unwrap()])
                .has(Keywords::CHARGE)
        );
        for unit in spawned {
            assert_eq!((unit.sq, unit.region), (3, Region::Surface));
            assert_eq!((unit.owner, unit.controller), (0, 0));
            assert!(
                expand_actions_with(&state, 0, &registry).contains(&Action::MoveUnit {
                    unit_id: unit.id,
                    dest: Loc {
                        sq: 4,
                        region: Region::Surface
                    },
                })
            );
        }
        apply(&mut state, Action::EndTurn).unwrap();
        assert!(
            state
                .units
                .iter()
                .filter(|unit| unit.card == hellhounds)
                .all(|unit| !state.unit_keywords(unit).has(Keywords::CHARGE))
        );
    }
}

#[test]
fn release_the_hounds_can_pay_one_bureau_toll_for_both_summons() {
    let mut state = hounds_realm();
    let hellhounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection.extend([hellhounds; 2]);
    state.sites[5] = Some(Site::played(
        card_by_name("Bureau of Occult Control").unwrap(),
        0,
        5,
    ));
    let cast = cast_actions(&state)[0];
    let mana = state.available_mana(0);
    apply(&mut state, cast).unwrap();
    assert!(expand_actions_without_hooks(&state, 0).contains(&Action::ChoosePayment { pay: true }));
    assert!(state.units.iter().all(|unit| unit.card != hellhounds));
    let mut decline = state.clone();
    apply(&mut decline, Action::ChoosePayment { pay: false }).unwrap();
    assert_eq!(decline.players[0].collection, [hellhounds; 2]);
    assert_eq!(decline.available_mana(0), mana - 7);
    apply(&mut state, Action::ChoosePayment { pay: true }).unwrap();
    assert_eq!(state.available_mana(0), mana - 7 - 2);
    assert_eq!(
        state
            .units
            .iter()
            .filter(|unit| unit.card == hellhounds)
            .count(),
        2
    );
}

#[test]
fn release_the_hounds_fires_bottomless_pit_on_summon() {
    let mut state = hounds_realm();
    let hellhounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection.extend([hellhounds; 2]);
    state.sites[3] = Some(Site::played(card_by_name("Bottomless Pit").unwrap(), 0, 3));
    let avatar_slot = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar_slot].sq = 3;
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert!(state.players[0].collection.is_empty());
    let offered = expand_actions_without_hooks(&state, 0);
    assert_eq!(offered.len(), 2);
    assert!(offered.iter().all(|choice| matches!(choice,
        Action::OrderSummonSite { sq: 3, granted: false, .. }
    )));
    apply(&mut state, offered[0]).unwrap();
    assert_eq!(
        state.players[0]
            .cemetery
            .iter()
            .filter(|&&card| card == hellhounds)
            .count(),
        2
    );
    assert!(state.units.iter().all(|unit| unit.card != hellhounds));
}

#[test]
fn limited_release_the_hounds_gets_substitutes_outside_the_card_pool() {
    let mut state = hounds_realm();
    state.format = sorcery_engine::state::GameFormat::Limited;
    let hellhounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection.push(hellhounds);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert_eq!(state.players[0].collection, [hellhounds]);
    assert_eq!(
        state
            .units
            .iter()
            .filter(|unit| unit.card == hellhounds)
            .count(),
        2
    );
}

#[test]
fn release_the_hounds_cannot_summon_three_power_minions_into_gnome_hollows() {
    let mut state = hounds_realm();
    let hellhounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection.push(hellhounds);
    state.sites[3] = Some(Site::played(card_by_name("Gnome Hollows").unwrap(), 0, 3));
    let avatar_slot = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar_slot].sq = 3;
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert_eq!(state.players[0].collection, [hellhounds]);
    assert!(state.units.iter().all(|unit| unit.card != hellhounds));
}

#[test]
fn gnome_hollows_blocks_an_ordinary_cast_from_summoning_a_three_power_minion() {
    let mut state = realm("Hellhounds");
    state.sites[3] = Some(Site::played(card_by_name("Gnome Hollows").unwrap(), 0, 3));
    let cast = Action::CastMinion {
        hand_idx: 0,
        sq: 3,
        region: Region::Surface,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast));
    assert!(apply(&mut state, cast).is_err());
    assert_eq!(state.players[0].hand.len(), 1);
}

fn collection_site_realm(site: &str, minion: &str) -> GameState {
    let mut state = realm(site);
    state.sites[3] = None;
    state.players[0]
        .collection
        .push(card_by_name(minion).unwrap());
    state
}

#[test]
fn molten_maar_offers_an_optional_paid_cast_after_its_genesis() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(
        state.has_pending_response(),
        "the player can cast a Hellhounds now"
    );
    let hounds = card_by_name("Hellhounds").unwrap();
    let caster_id = state.avatar_of(0).unwrap().id;
    let cast = Action::CastSpell { source: CastSource::Collection(hounds), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) };
    let mana = state.available_mana(0);
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    assert!(apply(&mut state, Action::EndTurn).is_err());
    let mut declined = state.clone();
    apply(&mut declined, Action::DeclineCollectionCast).unwrap();
    assert_eq!(declined.available_mana(0), mana);
    assert_eq!(declined.players[0].collection, [hounds]);

    apply(&mut state, cast).unwrap();
    assert_eq!(state.available_mana(0), mana - 3);
    assert!(state.players[0].collection.is_empty());
    assert!(!state.has_pending_response());
    let unit = state.units.iter().find(|unit| unit.card == hounds).unwrap();
    assert_eq!(
        (unit.owner, unit.controller, unit.sq, unit.region),
        (0, 0, 3, Region::Surface)
    );
    assert_eq!(unit.entered_turn, state.turn);
    assert!(
        !state
            .unit_keywords(unit)
            .has(sorcery_engine::cards::Keywords::CHARGE)
    );
}

#[test]
fn maddening_bells_filter_collection_casts_by_the_chosen_spellcaster() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    let avatar = state.players[0].avatar_unit_id;
    let hounds = card_by_name("Hellhounds").unwrap();
    let bells = state.alloc_id();
    state.artifacts.push(Artifact {
        id: bells, card: card_by_name("Maddening Bells").unwrap(), owner: 1, controller: 1,
        sq: 2, region: Region::Surface, carried_by: None, tapped: false, facing: 0,
    });
    let spend = state.available_mana(0) - 2;
    assert!(state.pay_mana(0, u8::try_from(spend).unwrap()));
    let play = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    let cast = |caster_id| Action::CastSpell { source: CastSource::Collection(hounds), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) };

    let mut no_caster = state.clone();
    apply(&mut no_caster, play).unwrap();
    assert!(!no_caster.has_pending_response());
    assert_eq!(no_caster.players[0].collection, [hounds]);

    let wizard = minion(&mut state, "Apprentice Wizard", 0, 17);
    apply(&mut state, play).unwrap();
    assert_eq!(state.available_mana(0), 3);
    let choices = expand_actions_without_hooks(&state, 0);
    assert!(choices.contains(&cast(wizard)));
    assert!(!choices.contains(&cast(avatar)));
    assert!(apply(&mut state, cast(avatar)).is_err());
    assert_eq!(state.players[0].collection, [hounds]);
    apply(&mut state, cast(wizard)).unwrap();
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn a_carried_ruby_core_provides_the_affinity_for_molten_maar() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    state.sites[2] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 2));
    let artifact_id = state.alloc_id();
    state.artifacts.push(Artifact {
        id: artifact_id,
        card: card_by_name("Ruby Core").unwrap(),
        owner: 0,
        controller: 0,
        sq: 2,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    assert_eq!(state.thresholds_of(0).fire, 0);
    let unit_id = state.avatar_of(0).unwrap().id;
    apply(
        &mut state,
        Action::PickUp {
            unit_id,
            artifact_id,
        },
    )
    .unwrap();
    assert_eq!(state.thresholds_of(0).fire, 1);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(state.has_pending_response());
}

#[test]
fn troubled_town_offers_collection_casts_when_a_townsfolk_is_affordable() {
    let mut state = collection_site_realm("Troubled Town", "Eltham Townsfolk");
    state.sites[2] = Some(Site::played(card_by_name("Steppe").unwrap(), 0, 2));
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(
        state.has_pending_response(),
        "the player can cast a Townsfolk now"
    );
    let eltham = card_by_name("Eltham Townsfolk").unwrap();
    let serava = card_by_name("Serava Townsfolk").unwrap();
    let hounds = card_by_name("Hellhounds").unwrap();
    state.players[0].collection.extend([serava, hounds]);
    let caster_id = state.avatar_of(0).unwrap().id;
    assert_eq!(
        expand_actions_without_hooks(&state, 0),
        [
            Action::CastSpell { source: CastSource::Collection(eltham), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) },
            Action::DeclineCollectionCast
        ]
    );
    assert!(
        apply(
            &mut state,
            Action::CastSpell { source: CastSource::Collection(hounds), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) }
        )
        .is_err()
    );
    assert!(
        apply(
            &mut state,
            Action::CastSpell { source: CastSource::Collection(serava), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) }
        )
        .is_err()
    );
    apply(
        &mut state,
        Action::CastSpell { source: CastSource::Collection(eltham), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) },
    )
    .unwrap();
    assert_eq!(state.players[0].collection, [serava, hounds]);
}

#[test]
fn molten_maar_includes_the_bureau_toll_when_checking_affordability() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    state.sites[4] = Some(Site::played(
        card_by_name("Bureau of Occult Control").unwrap(),
        0,
        4,
    ));
    let play_site = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    let mut short = state.clone();
    assert!(short.pay_mana(0, 6));
    apply(&mut short, play_site).unwrap();
    assert_eq!(short.available_mana(0), 4);
    assert!(!short.has_pending_response());
    assert_eq!(short.players[0].collection.len(), 1);

    apply(&mut state, play_site).unwrap();
    let mana = state.available_mana(0);
    let card = card_by_name("Hellhounds").unwrap();
    let caster_id = state.avatar_of(0).unwrap().id;
    apply(&mut state, Action::CastSpell { source: CastSource::Collection(card), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) }).unwrap();
    assert_eq!(state.available_mana(0), mana - 5);
}

#[test]
fn elemental_collection_sites_use_their_own_affinity_and_minion() {
    for (site, affinity_site, name) in [
        ("Molten Maar", "Arid Desert", "Hellhounds"),
        ("Forlorn Keep", "Steppe", "Penitent Knight"),
        ("Forsaken Crypt", "Gothic Tower", "Ghoul"),
        ("Peculiar Port", "Pond", "Horrible Hybrids"),
    ] {
        let mut state = collection_site_realm(site, name);
        for site in state.sites.iter_mut().flatten() {
            site.card = card_by_name("Ghost Town").unwrap();
        }
        let play_site = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
        let mut short = state.clone();
        apply(&mut short, play_site).unwrap();
        assert!(
            !short.has_pending_response(),
            "missing the second affinity for {site}"
        );
        state.sites[2] = Some(Site::played(card_by_name(affinity_site).unwrap(), 0, 2));
        apply(&mut state, play_site).unwrap();
        let card = card_by_name(name).unwrap();
        let caster_id = state.avatar_of(0).unwrap().id;
        apply(&mut state, Action::CastSpell { source: CastSource::Collection(card), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) }).unwrap();
        assert!(
            state
                .units
                .iter()
                .any(|unit| unit.sq == 3 && unit.card == card)
        );
    }
}

#[test]
fn limited_molten_maar_can_cast_a_named_substitute_from_outside_the_pool() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    state.players[0].collection.clear();
    let play_site = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    let mut constructed = state.clone();
    apply(&mut constructed, play_site).unwrap();
    assert!(!constructed.has_pending_response());

    state.format = sorcery_engine::state::GameFormat::Limited;
    apply(&mut state, play_site).unwrap();
    let card = card_by_name("Hellhounds").unwrap();
    let caster_id = state.avatar_of(0).unwrap().id;
    apply(&mut state, Action::CastSpell { source: CastSource::Collection(card), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) }).unwrap();
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.sq == 3 && unit.card == card)
    );
    assert!(state.players[0].collection.is_empty());
}

#[test]
fn molten_maar_counts_a_silenced_sites_printed_fire_affinity() {
    let mut state = collection_site_realm("Molten Maar", "Hellhounds");
    state.sites[2].as_mut().unwrap().silenced = true;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(state.has_pending_response());
}

fn elder_ruins_realm() -> GameState {
    let mut state = realm("Begone!");
    state.sites[3] = Some(Site::played(card_by_name("Elder Ruins").unwrap(), 0, 3));
    state.sites[4] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 4));
    state.players[0]
        .collection
        .push(card_by_name("Shoggoth").unwrap());
    state
}

#[test]
fn elder_ruins_offers_the_sacrifice_as_a_site_ability() {
    let mut state = elder_ruins_realm();
    minion(&mut state, "Hellhounds", 0, 3);
    let with_ruins = expand_actions_without_hooks(&state, 0).len();
    state.sites[3] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 3));
    assert!(with_ruins > expand_actions_without_hooks(&state, 0).len());
}

#[test]
fn elder_ruins_accepts_an_oversized_minion_that_is_partly_there() {
    let mut state = elder_ruins_realm();
    let giant = minion(&mut state, "Mountain Giant", 0, 2);
    let activate = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(giant) };
    assert!(expand_actions_without_hooks(&state, 0).contains(&activate));
}

#[test]
fn elder_ruins_sacrifices_through_ward_and_delays_the_offerings_cemetery_move() {
    let mut state = elder_ruins_realm();
    let pigs = card_by_name("Muddy Pigs").unwrap();
    let shoggoth = card_by_name("Shoggoth").unwrap();
    let offering_id = minion(&mut state, "Muddy Pigs", 0, 3);
    let offering = state.unit_index(offering_id).unwrap();
    state.units[offering].ward = true;
    state.units[offering].owner = 1;
    let avatar_id = state.avatar_of(0).unwrap().id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].life = 10;

    let activate = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) };
    let cast = Action::CastSpell { source: CastSource::Collection(shoggoth), caster_id: avatar_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Underwater }) };
    let mana = state.available_mana(0);
    assert!(expand_actions_without_hooks(&state, 0).contains(&activate));
    apply(&mut state, activate).unwrap();

    assert!(state.unit_index(offering_id).is_none());
    assert_eq!(state.avatar_of(0).unwrap().life, 13);
    assert!(!state.players[1].cemetery.contains(&pigs));
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(expand_actions_without_hooks(&state, 0), [cast]);
    assert!(apply(&mut state, Action::DeclineCollectionCast).is_err());

    apply(&mut state, cast).unwrap();
    assert_eq!(state.available_mana(0), mana - 6);
    assert_eq!(state.players[1].cemetery.as_slice(), &[pigs]);
    assert!(state.players[0].collection.is_empty());
    let unit = state
        .units
        .iter()
        .find(|unit| unit.card == shoggoth)
        .unwrap();
    assert_eq!(
        (unit.sq, unit.region, unit.owner),
        (3, Region::Underwater, 0)
    );
}

#[test]
fn elder_ruins_orders_passive_death_triggers_while_the_offering_is_in_escrow() {
    use sorcery_engine::effects::HookKind;

    let card = |name| card_by_name(name).unwrap();
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with_driver("Begone!");
    state.sites[3] = Some(Site::played(card("Elder Ruins"), 0, 3));
    state.sites[4] = Some(Site::played(card("Pond"), 0, 4));
    state.sites[8] = Some(Site::played(card("Purgatory"), 0, 8));
    let shoggoth = card("Shoggoth");
    state.players[0].collection.push(shoggoth);
    let avatar = state.players[0].avatar_unit_id;
    for player in 0..2 {
        let slot = state.unit_index(state.players[player].avatar_unit_id).unwrap();
        state.units[slot].life = 15;
    }
    let offering_id = minion(&mut state, "Bladderblimp", 0, 3);
    let offering = state.unit_index(offering_id).unwrap();
    state.units[offering].owner = 1;
    state.units[offering].ward = true;
    let bearer = minion(&mut state, "Bosk Troll", 0, 4);
    let enemy_bearer = minion(&mut state, "Bosk Troll", 1, 8);
    let box_id = loose_artifact(&mut state, "Alabaster Box", 3);
    let skull_id = loose_artifact(&mut state, "Bleeding Skull", 4);
    let enemy_skull = loose_artifact(&mut state, "Bleeding Skull", 8);
    state.artifacts.iter_mut().find(|a| a.id == box_id).unwrap().carried_by = Some(offering_id);
    state.artifacts.iter_mut().find(|a| a.id == skull_id).unwrap().carried_by = Some(bearer);
    state.artifacts.iter_mut().find(|a| a.id == enemy_skull).unwrap().carried_by = Some(enemy_bearer);

    let mut trace = Vec::new();
    let mut respond = |state: &mut GameState, action| {
        apply_action_with::<true, _>(state, 0, action, &registry, &mut trace)
    };
    let cast = Action::CastSpell { source: CastSource::Collection(shoggoth), caster_id: avatar, target: CastTarget::minion(Loc { sq: 3, region: Region::Underwater }) };
    let order = |artifact_id| Action::OrderArtifactDeathTrigger { artifact_id, victim_id: offering_id };
    let site = Action::OrderSiteDeathTrigger { sq: 8, victim_id: offering_id };
    let deathrite = Action::OrderDeathrite { unit_id: offering_id };
    let mana = state.available_mana(0);
    respond(&mut state, Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) }).unwrap();
    assert!(state.unit_index(offering_id).is_none());
    assert_eq!(state.artifacts.iter().find(|a| a.id == box_id).unwrap().carried_by, None);
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.pending_collection_cast_site(), None);
    assert!(respond(&mut state, cast).is_err());
    assert_eq!(expand_actions_with(&state, 0, &registry), [deathrite, order(box_id), order(skull_id), site]);

    for action in [order(skull_id), site, deathrite] {
        respond(&mut state, action).unwrap();
    }
    assert_eq!(state.avatar_of(0).unwrap().life, 8);
    assert_eq!(state.avatar_of(1).unwrap().life, 14);
    assert!(state.players[1].cemetery.is_empty());
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(expand_actions_with(&state, 0, &registry), [cast]);
    respond(&mut state, cast).unwrap();
    assert_eq!(state.available_mana(0), mana - 6);
    assert_eq!(state.players[1].cemetery.as_slice(), &[card("Bladderblimp")]);
    assert!(state.players[0].collection.is_empty());
    let deaths: Vec<_> = trace.iter().filter_map(|hit| {
        matches!(hit.hook_kind, HookKind::Deathrite | HookKind::ArtifactDeathTrigger { .. } | HookKind::SiteDeathTrigger { .. })
            .then_some((hit.card, hit.controller))
    }).collect();
    assert_eq!(deaths, [
        (card("Bleeding Skull"), 1),
        (card("Bleeding Skull"), 0),
        (card("Purgatory"), 0),
        (card("Bladderblimp"), 0),
        (card("Alabaster Box"), 0),
    ]);
}

#[test]
fn kettletop_deathrite_draws_its_controllers_atlas_through_chains() {
    use sorcery_engine::effects::HookKind;

    let card = |name| card_by_name(name).unwrap();
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with_driver("Begone!");
    state.sites[3] = Some(Site::played(card("Elder Ruins"), 0, 3));
    state.sites[4] = Some(Site::played(card("Pond"), 0, 4));
    state.players[0].collection.push(card("Shoggoth"));
    state.players[0].atlas.push(card("Pond"));
    state.players[0].spellbook.push(card("Zap!"));
    loose_artifact(&mut state, "Chains of Prometheus", 3);
    let offering_id = minion(&mut state, "Kettletop Leprechaun", 0, 3);
    let offering = state.unit_index(offering_id).unwrap();
    state.units[offering].owner = 1;
    let strongest = [6, 7].map(|sq| minion(&mut state, "Hellhounds", 0, sq));
    let activation = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) };
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, activation, &registry, &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card == card("Kettletop Leprechaun")
        && hit.hook_kind == HookKind::Deathrite && hit.controller == 0));
    let choices = strongest.map(|unit_id| Action::ChooseUnit { unit_id });
    let offers = expand_actions_with(&state, 0, &registry);
    assert_eq!(offers.len(), choices.len());
    assert!(choices.iter().all(|choice| offers.contains(choice)));
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    assert_eq!(state.pending_collection_cast_site(), None);
    assert!(state.players[0].atlas.is_empty());
    assert!(state.players[0].hand.contains(&card("Pond")));
    assert_eq!(state.players[0].spellbook.as_slice(), &[card("Zap!")]);
    assert!(state.players[1].cemetery.is_empty());
    apply_action_with::<true, _>(&mut state, 0, choices[0], &registry, &mut trace).unwrap();
    assert_eq!(state.pending_collection_cast_site(), Some(3));
    assert!(state.units[state.unit_index(strongest[0]).unwrap()].tapped);
    assert!(!state.units[state.unit_index(strongest[1]).unwrap()].tapped);
    assert!(state.players[1].cemetery.is_empty());
}

#[test]
fn land_surveyor_genesis_draws_a_site_or_loses_on_an_empty_atlas() {
    use sorcery_engine::effects::HookKind;

    let card = |name| card_by_name(name).unwrap();
    let registry = StaticScriptRegistry::build();
    let mut state = realm_with_driver("Land Surveyor");
    let surveyor = card("Land Surveyor");
    let pond = card("Pond");
    let spell = card("Zap!");
    let cast = Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface };
    assert!(expand_actions_with(&state, 0, &registry).contains(&cast));
    state.players[0].spellbook.push(spell);
    let mut empty_atlas = state.clone();
    state.players[0].atlas.push(pond);
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &registry, &mut trace).unwrap();
    assert_eq!(state.phase, Phase::Main);
    assert!(state.players[0].atlas.is_empty());
    assert_eq!(state.players[0].hand.as_slice(), &[pond]);
    assert_eq!(state.players[0].spellbook.as_slice(), &[spell]);
    assert!(state.units.iter().any(|unit| unit.card == surveyor));
    assert_eq!(trace.iter().filter(|hit| hit.card == surveyor && hit.hook_kind == HookKind::Genesis).count(), 1);

    apply_action_with::<true, _>(&mut empty_atlas, 0, cast, &registry, &mut trace).unwrap();
    assert_eq!(empty_atlas.phase, Phase::Over);
    assert_eq!(empty_atlas.winner, Some(1));
    assert_eq!(empty_atlas.players[0].spellbook.as_slice(), &[spell]);
}

#[test]
fn elder_ruins_rejects_enemy_minions_avatars_and_minions_at_other_sites() {
    let mut state = elder_ruins_realm();
    let enemy = minion(&mut state, "Muddy Pigs", 1, 3);
    let elsewhere = minion(&mut state, "Muddy Pigs", 0, 4);
    let avatar = state.avatar_of(0).unwrap().id;
    let avatar_slot = state.unit_index(avatar).unwrap();
    state.units[avatar_slot].sq = 3;
    for offering_id in [enemy, elsewhere, avatar] {
        let action = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) };
        assert!(!expand_actions_without_hooks(&state, 0).contains(&action));
        assert!(apply(&mut state, action).is_err());
        assert!(state.unit_index(offering_id).is_some());
    }
    assert_eq!(state.players[0].collection.len(), 1);
}

#[test]
fn elder_ruins_settles_its_sacrifice_when_the_collection_cast_is_unavailable() {
    let mut state = elder_ruins_realm();
    let pigs = card_by_name("Muddy Pigs").unwrap();
    state.players[0].collection.clear();
    let offering_id = minion(&mut state, "Muddy Pigs", 0, 3);
    let slot = state.unit_index(offering_id).unwrap();
    state.units[slot].disabled = true;
    let mana = state.available_mana(0);
    apply(
        &mut state,
        Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) },
    )
    .unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(state.players[0].cemetery.as_slice(), &[pigs]);
    assert_eq!(state.avatar_of(0).unwrap().life, 20);
}

#[test]
fn elder_ruins_can_decline_bureau_access_after_sacrificing() {
    let mut state = elder_ruins_realm();
    state.sites[5] = Some(Site::played(
        card_by_name("Bureau of Occult Control").unwrap(),
        0,
        5,
    ));
    let offering_id = minion(&mut state, "Hellhounds", 0, 3);
    let activate = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) };
    let mana = state.available_mana(0);
    apply(&mut state, activate).unwrap();

    let mut decline = state.clone();
    apply(&mut decline, Action::DeclineCollectionCast).unwrap();
    assert_eq!(decline.available_mana(0), mana);
    assert_eq!(
        decline.players[0].cemetery.as_slice(),
        &[card_by_name("Hellhounds").unwrap()]
    );
    assert_eq!(decline.players[0].collection.len(), 1);

    let card = card_by_name("Shoggoth").unwrap();
    let caster_id = state.avatar_of(0).unwrap().id;
    apply(&mut state, Action::CastSpell { source: CastSource::Collection(card), caster_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Underwater }) }).unwrap();
    assert_eq!(state.available_mana(0), mana - 8);
}

#[test]
fn elder_ruins_rechecks_affinity_after_the_offering_leaves() {
    let mut state = elder_ruins_realm();
    state.sites[4] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 4));
    let offering_id = minion(&mut state, "Fisherman's Family", 0, 3);
    let mana = state.available_mana(0);
    assert_eq!(state.thresholds_of(0).water, 2);
    apply(
        &mut state,
        Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) },
    )
    .unwrap();
    assert_eq!(state.thresholds_of(0).water, 1);
    assert_eq!(state.available_mana(0), mana);
    assert_eq!(
        state.players[0].collection,
        [card_by_name("Shoggoth").unwrap()]
    );
    assert!(!state.has_pending_response());
}

#[test]
fn elder_ruins_waits_for_the_offerings_deathrite_and_settles_on_deck_out() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{EffectCtx, EffectOp, HookFn, HookKind, ScriptRegistry, Who};

    struct DrawDeathrite;

    impl ScriptRegistry for DrawDeathrite {
        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Muddy Pigs").then_some(|state: &mut GameState, ctx: &EffectCtx| {
                sorcery_engine::ecs::execute_hook::<false>(
                    state,
                    ctx,
                    &[EffectOp::DrawSpellbook { count: 2, who: Who::Controller }],
                    HookKind::Deathrite,
                    &mut Vec::new(),
                );
            })
        }
    }

    let card = |name| card_by_name(name).unwrap();
    let registry = DrawDeathrite;
    for draws in [1, 2] {
        let [first, replay] = [(); 2].map(|()| {
            let mut state = realm_with_driver("Begone!");
            state.sites[3] = Some(Site::played(card("Elder Ruins"), 0, 3));
            state.sites[4] = Some(Site::played(card("Pond"), 0, 4));
            state.players[0].collection.push(card("Shoggoth"));
            state.players[0].spellbook.extend(std::iter::repeat_n(card("Zap!"), draws));
            loose_artifact(&mut state, "Chains of Prometheus", 3);
            let offering_id = minion(&mut state, "Muddy Pigs", 0, 3);
            let strongest = [6, 7, 8].map(|sq| minion(&mut state, "Hellhounds", 0, sq));
            let activation = Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) };
            let cast = Action::CastSpell { source: CastSource::Collection(card("Shoggoth")), caster_id: state.players[0].avatar_unit_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Underwater }) };
            let respond = |state: &mut GameState, action| {
                apply_action_with::<false, _>(state, 0, action, &registry, &mut Vec::new())
            };
            #[cfg(feature = "ecs-replay")]
            let draw_decision = |state: &GameState| {
                let snapshot = sorcery_engine::ecs::snapshot::capture(state);
                let driver = &snapshot["death_flow"]["frames"]["driver"];
                let stack = driver["stack"].as_array().unwrap();
                let [caller, settlement, wave, draw] = stack.as_slice() else {
                    panic!("expected the Elder Ruins caller, settlement, wave and draw");
                };
                assert_eq!(caller["payload"]["variant"], "Collection");
                assert!(snapshot["draw_flow"].is_null());
                assert_eq!(settlement["payload"]["variant"], "Settlement");
                assert_eq!(draw["payload"]["variant"], "Draw");
                assert_eq!(wave["payload"]["variant"], "Wave");
                assert_eq!(wave["parent"], settlement["id"]);
                assert_eq!(draw["parent"], wave["id"]);
                assert_eq!(driver["decision"]["owner"], draw["id"]);
                (draw["id"].clone(), driver["decision"]["id"].clone())
            };
            respond(&mut state, activation).unwrap();
            #[cfg(feature = "ecs-replay")]
            let (draw, decision) = draw_decision(&state);
            let mut boundaries = vec![access_boundary(&state)];
            assert_eq!(state.pending_collection_cast_site(), None);
            assert!(state.players[0].cemetery.is_empty());
            assert!(respond(&mut state, cast).is_err());
            assert_eq!(access_boundary(&state), boundaries[0]);
            for unit_id in strongest.into_iter().take(draws) {
                assert!(expand_actions_with(&state, 0, &registry).contains(&Action::ChooseUnit { unit_id }));
                respond(&mut state, Action::ChooseUnit { unit_id }).unwrap();
                #[cfg(feature = "ecs-replay")]
                if unit_id == strongest[0] && draws == 2 {
                    let (next_draw, next_decision) = draw_decision(&state);
                    assert_eq!(next_draw, draw);
                    assert_ne!(next_decision, decision);
                }
                boundaries.push(access_boundary(&state));
            }
            if draws == 1 {
                assert_eq!(state.phase, Phase::Over);
                assert_eq!(state.winner, Some(1));
                assert_eq!(state.pending_collection_cast_site(), None);
                assert_eq!(state.players[0].collection, [card("Shoggoth")]);
            } else {
                assert_eq!(expand_actions_with(&state, 0, &registry), [cast]);
                assert!(state.players[0].cemetery.is_empty());
                respond(&mut state, cast).unwrap();
                assert!(state.players[0].collection.is_empty());
                boundaries.push(access_boundary(&state));
            }
            assert_eq!(state.players[0].cemetery.as_slice(), &[card("Muddy Pigs")]);
            boundaries
        });
        assert_eq!(first, replay);
    }
}

#[test]
fn elder_ruins_requotes_the_cast_after_nested_deathrite_ordering() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{
        EffectCtx, HookFn, ScriptRegistry, deal_damage_simultaneously,
    };

    struct OrderedOfferingDeathrites;

    impl ScriptRegistry for OrderedOfferingDeathrites {
        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            match card.def().name {
                "Muddy Pigs" => Some(|state, _| {
                    let victims: Vec<_> = state
                        .units
                        .iter()
                        .filter(|unit| matches!(unit.card.def().name, "Field Laborers" | "Bosk Troll"))
                        .map(|unit| unit.id)
                        .collect();
                    deal_damage_simultaneously(state, &victims, 30);
                }),
                "Field Laborers" => Some(|state, _: &EffectCtx| {
                    state.sites[4].as_mut().unwrap().controller = 0;
                }),
                "Bosk Troll" => Some(|state, _: &EffectCtx| {
                    state.sites[4].as_mut().unwrap().controller = 1;
                }),
                _ => None,
            }
        }
    }

    let card = |name| card_by_name(name).unwrap();
    let registry = OrderedOfferingDeathrites;
    let [first, replay] = [(); 2].map(|()| {
        let mut state = realm_with_driver("Begone!");
        state.sites[3] = Some(Site::played(card("Elder Ruins"), 0, 3));
        state.sites[4] = Some(Site::played(card("Pond"), 0, 4));
        let shoggoth = card("Shoggoth");
        state.players[0].collection.push(shoggoth);
        let offering_id = minion(&mut state, "Muddy Pigs", 0, 3);
        let offering_slot = state.unit_index(offering_id).unwrap();
        state.units[offering_slot].owner = 1;
        let take_pond = minion(&mut state, "Bosk Troll", 0, 7);
        let return_pond = minion(&mut state, "Field Laborers", 0, 8);
        let order = |unit_id| Action::OrderDeathrite { unit_id };
        let cast = Action::CastSpell { source: CastSource::Collection(shoggoth), caster_id: state.players[0].avatar_unit_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Underwater }) };
        let respond = |state: &mut GameState, action| {
            apply_action_with::<true, _>(state, 0, action, &registry, &mut Vec::new())
        };
        respond(&mut state, Action::ActivateSite { sq: 3, target: SiteTarget::Offering(offering_id) }).unwrap();
        let opening = access_boundary(&state);
        assert_eq!(
            expand_actions_with(&state, 0, &registry),
            [order(return_pond), order(take_pond)]
        );
        assert_eq!(state.pending_collection_cast_site(), None);
        assert!(state.players[1].cemetery.is_empty());

        #[cfg(feature = "ecs-replay")]
        {
            let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
            let stack = snapshot["death_flow"]["frames"]["driver"]["stack"].as_array().unwrap();
            let payloads: Vec<_> = stack.iter().map(|frame| frame["payload"]["variant"].as_str()).collect();
            assert_eq!(payloads, [Some("Collection"), Some("Settlement"), Some("Wave"), Some("Wave")]);
        }

        let mut unavailable = state.clone();
        respond(&mut unavailable, order(return_pond)).unwrap();
        assert_eq!(unavailable.thresholds_of(0).water, 1);
        assert!(!unavailable.has_pending_response());
        assert_eq!(unavailable.players[0].collection, [shoggoth]);
        assert_eq!(unavailable.players[1].cemetery.as_slice(), &[card("Muddy Pigs")]);
        assert_eq!(access_boundary(&state), opening);

        respond(&mut state, order(take_pond)).unwrap();
        assert_eq!(state.thresholds_of(0).water, 2);
        assert_eq!(expand_actions_with(&state, 0, &registry), [cast]);
        assert!(state.players[1].cemetery.is_empty());
        let waiting = access_boundary(&state);
        respond(&mut state, cast).unwrap();
        assert!(state.players[0].collection.is_empty());
        assert_eq!(state.players[1].cemetery.as_slice(), &[card("Muddy Pigs")]);
        [opening, access_boundary(&unavailable), waiting, access_boundary(&state)]
    });
    assert_eq!(first, replay);

}

#[test]
fn pathfinder_draws_no_atlas_cards_during_setup() {
    let deck = DeckSpec {
        avatar: card_by_name("Pathfinder").unwrap(),
        atlas: ["Molten Maar", "Pond", "Valley"]
            .map(|name| card_by_name(name).unwrap())
            .to_vec(),
        spellbook: ["Fireball", "Zap!", "Freeze"]
            .map(|name| card_by_name(name).unwrap())
            .to_vec(),
        collection: Vec::new(),
    };
    let state = create_game_with_first([deck.clone(), deck], 17, 0);
    assert_eq!(state.players[0].atlas.len(), 3);
    assert_eq!(state.players[0].hand.len(), 3);
    assert!(
        state.players[0]
            .hand
            .iter()
            .all(|card| card.def().card_type != sorcery_engine::cards::CardType::Site)
    );
}

#[test]
fn pathfinder_resolves_molten_maars_genesis_before_moving() {
    let mut state = collection_site_realm("Begone!", "Hellhounds");
    let avatar_id = state.avatar_of(0).unwrap().id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    state.players[0]
        .atlas
        .push(card_by_name("Molten Maar").unwrap());
    let play = Action::ActivateAbility {
        source_id: avatar_id,
        ability: Activation::Printed { slot: 0, target_sq: Some(3), target_unit: None },
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&Action::AvatarPlayAtlasSite { sq: 3 }));
    apply(&mut state, play).unwrap();
    assert!(state.has_pending_response());
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);
    assert!(apply(&mut state, Action::EndTurn).is_err());
    let card = card_by_name("Hellhounds").unwrap();
    apply(
        &mut state,
        Action::CastSpell { source: CastSource::Collection(card), caster_id: avatar_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) },
    )
    .unwrap();
    assert_eq!(state.avatar_of(0).unwrap().sq, 3);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == card && unit.sq == 3)
    );
    assert!(!state.has_pending_response());
}

#[test]
fn geomancer_reclaim_triggers_site_genesis() {
    let mut state = collection_site_realm("Begone!", "Hellhounds");
    let avatar_id = state.avatar_of(0).unwrap().id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].card = card_by_name("Geomancer").unwrap();
    let mut rubble = Site::played(card_by_name("Rubble").unwrap(), 0, 3);
    rubble.is_rubble = true;
    state.sites[3] = Some(rubble);
    state.players[0]
        .atlas
        .push(card_by_name("Molten Maar").unwrap());
    let play = Action::ActivateAbility {
        source_id: avatar_id,
        ability: Activation::Printed { slot: 0, target_sq: Some(3), target_unit: None },
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&Action::AvatarPlayAtlasSite { sq: 3 }));
    apply(&mut state, play).unwrap();
    assert!(state.has_pending_response());
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);
    apply(&mut state, Action::DeclineCollectionCast).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(
        state.sites[3].unwrap().card,
        card_by_name("Molten Maar").unwrap()
    );
}

#[test]
fn geomancer_chooses_an_adjacent_void_after_an_earth_sites_genesis() {
    let mut state = collection_site_realm("Forlorn Keep", "Penitent Knight");
    let avatar_id = state.avatar_of(0).unwrap().id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].card = card_by_name("Geomancer").unwrap();
    for sq in [1, 7, 9] {
        state.sites[sq] = None;
    }
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(state.sites[7].is_none());
    let card = card_by_name("Penitent Knight").unwrap();
    apply(
        &mut state,
        Action::CastSpell { source: CastSource::Collection(card), caster_id: avatar_id, target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }) },
    )
    .unwrap();
    assert_eq!(
        expand_actions_without_hooks(&state, 0),
        [
            Action::ChooseSquare { sq: Some(1) },
            Action::ChooseSquare { sq: Some(7) },
        ]
    );
    assert!(apply(&mut state, Action::ChooseSquare { sq: Some(9) }).is_err());
    let mana = state.available_mana(0);
    apply(&mut state, Action::ChooseSquare { sq: Some(7) }).unwrap();
    assert_eq!(state.available_mana(0), mana);
    assert!(state.sites[7].unwrap().is_rubble);
    assert!(state.sites[1].is_none());
    assert!(!state.has_pending_response());
}

#[test]
fn pathfinder_opens_under_the_avatar_and_replaces_adjacent_rubble_even_when_immobile() {
    use sorcery_engine::cards::Keywords;

    let mut state = realm("Begone!");
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    state.sites.fill(None);
    let valley = card_by_name("Valley").unwrap();
    let pond = card_by_name("Pond").unwrap();
    state.players[0].atlas.extend_from_slice(&[pond, valley]);
    state.turn = 1;
    state.phase = Phase::Start;
    let first = Action::AvatarPlayAtlasSite { sq: 2 };
    assert_eq!(expand_actions_without_hooks(&state, 0), [first]);
    apply(&mut state, first).unwrap();
    assert_eq!(state.sites[2].unwrap().card, valley);
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);

    let mut rubble = Site::played(card_by_name("Rubble").unwrap(), 1, 3);
    rubble.is_rubble = true;
    state.sites[3] = Some(rubble);
    state.turn = 3;
    state.units[avatar].tapped = false;
    state.units[avatar].temp_keywords.0 |= Keywords::IMMOBILE;
    apply(&mut state, Action::AvatarPlayAtlasSite { sq: 3 }).unwrap();
    assert!(!state.sites[3].unwrap().is_rubble);
    assert_eq!(state.sites[3].unwrap().card, pond);
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);
}

#[test]
fn twilight_bloom_becomes_an_earth_site_for_geomancer_until_end_of_turn() {
    let mut state = realm("Twilight Bloom");
    let geomancer = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[geomancer].card = card_by_name("Geomancer").unwrap();
    state.sites[3] = None;
    state.sites[7] = None;
    let before = state.thresholds_of(0);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(state.sites[7].is_some_and(|site| site.is_rubble));
    let affinity = state.thresholds_of(0);
    assert_eq!(affinity.air, before.air + 1);
    assert_eq!(affinity.earth, before.earth + 1);
    assert_eq!(affinity.fire, before.fire + 1);
    assert_eq!(affinity.water, before.water + 1);
    apply(&mut state, Action::EndTurn).unwrap();
    let affinity = state.thresholds_of(0);
    assert_eq!(affinity.air, before.air + 1);
    assert_eq!(affinity.earth, before.earth);
    assert_eq!(affinity.fire, before.fire);
    assert_eq!(affinity.water, before.water);
}

#[test]
fn surrounded_pathfinder_reveals_the_top_site_without_removing_it() {
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::ecs::observation::observe;

    let mut state = realm("Begone!");
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    let top = card_by_name("Molten Maar").unwrap();
    state.players[0].atlas.extend([top, top]);
    let action = Action::activate(state.units[avatar].id, Activation::RevealAtlas);
    let wrong = Action::activate(state.avatar_of(1).unwrap().id, Activation::RevealAtlas);
    assert!(apply(&mut state, wrong).is_err());
    assert_eq!(state.players[0].atlas.as_slice(), &[top, top]);
    assert!(!state.units[avatar].tapped);
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(
        &mut state,
        0,
        action,
        &StaticScriptRegistry::build(),
        &mut trace,
    )
    .unwrap();
    assert!(
        trace
            .iter()
            .any(|hit| hit.card == top && hit.hook_kind == HookKind::AtlasReveal)
    );
    assert_eq!(state.players[0].atlas.as_slice(), &[top, top]);
    assert!(state.avatar_of(0).unwrap().tapped);
    let registry = StaticScriptRegistry::build();
    let viewer = 1.try_into().unwrap();
    assert_eq!(observe(&state, viewer, &registry).players[0].revealed_atlas_top, Some(top));
    sorcery_engine::engine::draw_atlas(&mut state, 0, 1);
    let observation = observe(&state, viewer, &registry);
    assert_eq!(state.players[0].atlas.as_slice(), &[top]);
    assert_eq!(observation.players[0].revealed_atlas_top, None);
    assert_eq!(observation.players[0].revealed_hand, [top]);
}

#[test]
fn mirage_replaces_a_site_owned_and_controlled_by_the_player() {
    let mut state = realm("Mirage");
    let play = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&play));
    apply(&mut state, play).unwrap();
    assert_eq!(
        state.sites[3].unwrap().card,
        card_by_name("Mirage").unwrap()
    );
    assert_eq!(state.players[0].hand, [card_by_name("Valley").unwrap()]);
}

#[test]
fn pathfinder_can_play_mirage_to_an_adjacent_site_it_owns_and_controls() {
    let mut state = realm("Begone!");
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    state.players[0].atlas.push(card_by_name("Mirage").unwrap());
    let play = Action::AvatarPlayAtlasSite { sq: 3 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&play));
    apply(&mut state, play).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().sq, 3);
    assert_eq!(
        state.players[0].hand.last(),
        card_by_name("Valley").as_ref()
    );
}

#[test]
fn rift_valley_adds_placement_choices_for_an_occupied_line() {
    let mut state = realm("Rift Valley");
    state.sites.fill(None);
    for sq in [2, 6, 7] {
        state.sites[sq as usize] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq));
    }
    let rift_actions = expand_actions_without_hooks(&state, 0).len();
    state.players[0].hand[0] = card_by_name("Valley").unwrap();
    assert!(rift_actions > expand_actions_without_hooks(&state, 0).len());
}

#[test]
fn mirage_requires_both_ownership_and_control() {
    let mut state = realm("Mirage");
    state.sites[3].as_mut().unwrap().owner = 1;
    state.sites[4].as_mut().unwrap().controller = 1;
    for sq in [3, 4] {
        let play = Action::AvatarPlaySite { hand_idx: 0, sq };
        assert!(!expand_actions_without_hooks(&state, 0).contains(&play));
        assert!(apply(&mut state, play).is_err());
    }
    assert_eq!(state.players[0].hand, [card_by_name("Mirage").unwrap()]);
}

#[test]
fn rift_valley_shifts_the_entire_run_with_its_occupants_and_cargo() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Rift Valley");
    state.sites.fill(None);
    for (sq, name, owner) in [
        (2, "Valley", 0),
        (5, "Valley", 0),
        (6, "Arid Desert", 1),
        (7, "Pond", 1),
    ] {
        state.sites[sq as usize] = Some(Site::played(card_by_name(name).unwrap(), owner, sq));
    }
    state.sites[7].as_mut().unwrap().ward = true;
    let beast = minion(&mut state, "Beast of Burden", 0, 6);
    let passenger = minion(&mut state, "Hellhounds", 0, 6);
    let passenger_slot = state.unit_index(passenger).unwrap();
    state.units[passenger_slot].carried_by = Some(beast);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card_by_name("Bull Whip").unwrap(),
        owner: 0,
        controller: 0,
        sq: 6,
        region: Region::Surface,
        carried_by: Some(passenger),
        tapped: false,
        facing: 0,
    });
    let submerged = summon_token_at(&mut state, "Shoggoth", 1, 7, Region::Underwater).unwrap();

    let play = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq: 6,
        direction: RiftDirection::East,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&play));
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, play, &registry, &mut trace).unwrap();
    assert_eq!(
        state.sites[5].unwrap().card,
        card_by_name("Valley").unwrap()
    );
    assert_eq!(
        state.sites[6].unwrap().card,
        card_by_name("Rift Valley").unwrap()
    );
    let desert = state.sites[7].unwrap();
    assert_eq!(
        (desert.card, desert.sq, desert.controller),
        (card_by_name("Arid Desert").unwrap(), 7, 1)
    );
    let pond = state.sites[8].unwrap();
    assert_eq!(
        (pond.card, pond.sq, pond.ward),
        (card_by_name("Pond").unwrap(), 8, true)
    );
    let rider = state.units[state.unit_index(passenger).unwrap()];
    assert_eq!((rider.sq, rider.carried_by), (7, Some(beast)));
    assert_eq!(
        (state.artifacts[0].sq, state.artifacts[0].carried_by),
        (7, Some(passenger))
    );
    let hound = state.units[state.unit_index(submerged).unwrap()];
    assert_eq!((hound.sq, hound.region), (8, Region::Underwater));
    assert!(trace.iter().all(|hit| {
        !matches!(
            hit.hook_kind,
            sorcery_engine::effects::HookKind::MovementStep { .. }
        )
    }));
}

#[test]
fn pathfinder_can_open_a_rift_when_every_adjacent_square_is_occupied() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Begone!");
    state.sites[4] = None;
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    state.players[0]
        .atlas
        .push(card_by_name("Rift Valley").unwrap());
    let play = Action::PullApart {
        source: PullApartSource::Site { hand_idx: None, copy_from: None },
        sq: 3,
        direction: RiftDirection::East,
    };
    let actions = expand_actions_without_hooks(&state, 0);
    assert!(actions.contains(&play));
    assert!(!actions.contains(&Action::activate(state.avatar_of(0).unwrap().id, Activation::RevealAtlas)));
    apply(&mut state, play).unwrap();
    assert!(state.players[0].atlas.is_empty());
    assert_eq!(state.avatar_of(0).unwrap().sq, 3);
    assert_eq!(
        state.sites[3].unwrap().card,
        card_by_name("Rift Valley").unwrap()
    );
    assert_eq!(
        state.sites[4].unwrap().card,
        card_by_name("Valley").unwrap()
    );
}

#[test]
fn rift_valley_rejects_a_shift_that_moves_bedrock_or_strands_edge_of_the_world() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Rift Valley");
    state.sites.fill(None);
    for (sq, name) in [
        (0, "Edge of the World"),
        (2, "Valley"),
        (3, "Valley"),
        (5, "Valley"),
    ] {
        state.sites[sq as usize] = Some(Site::played(card_by_name(name).unwrap(), 0, sq));
    }
    let stranding = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq: 2,
        direction: RiftDirection::West,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&stranding));
    assert!(apply(&mut state, stranding).is_err());
    assert!(state.sites[1].is_none());

    state.sites[3] = Some(Site::played(card_by_name("Bedrock").unwrap(), 0, 3));
    let bedrock = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None },
        sq: 3,
        direction: RiftDirection::East,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&bedrock));
    assert!(apply(&mut state, bedrock).is_err());
    assert_eq!(
        state.players[0].hand,
        [card_by_name("Rift Valley").unwrap()]
    );
    assert!(!state.avatar_of(0).unwrap().tapped);
}

#[test]
fn mirror_realm_requires_a_copy_choice_when_a_nearby_site_is_available() {
    let mut state = realm("Mirror Realm");
    state.sites[3] = None;
    let blank = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&blank));
    assert!(apply(&mut state, blank).is_err());
    assert!(state.sites[3].is_none());
    assert!(!state.avatar_of(0).unwrap().tapped);
}

#[test]
fn mirror_realm_copies_before_genesis_and_returns_as_mirror_realm() {
    use sorcery_engine::effects::HookKind;

    let mut state = realm("Mirror Realm");
    let mirror = card_by_name("Mirror Realm").unwrap();
    let bloom = card_by_name("Twilight Bloom").unwrap();
    let geomancer = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[geomancer].card = card_by_name("Geomancer").unwrap();
    state.sites[3] = None;
    state.sites[7] = None;
    let mut source = Site::played(bloom, 1, 4);
    source.tapped = true;
    source.silenced = true;
    source.temporary_affinity.earth = 5;
    state.sites[4] = Some(source);
    let before = state.thresholds_of(0);

    let action = Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 3, source_sq: 4,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, action, &StaticScriptRegistry::build(), &mut trace).unwrap();
    let entered = state.sites[3].unwrap();
    assert_eq!((entered.card, entered.physical_card(), entered.controller), (bloom, mirror, 0));
    assert!(!entered.tapped && !entered.silenced);
    assert_eq!(state.thresholds_of(0).earth, before.earth + 1);
    assert!(trace.iter().any(|hit| hit.card == bloom && hit.hook_kind == HookKind::Genesis));
    assert!(state.sites[7].is_some_and(|site| site.is_rubble));

    state.units[geomancer].tapped = false;
    state.players[0].hand.push(card_by_name("Mirage").unwrap());
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.players[0].hand.as_slice(), &[mirror]);
}

#[test]
fn mirror_realms_copy_the_effective_identity_of_other_mirror_realms() {
    let mut state = realm("Mirror Realm");
    let mirror = card_by_name("Mirror Realm").unwrap();
    let pond = card_by_name("Pond").unwrap();
    state.sites[4] = Some(Site::played(pond, 1, 4));
    state.sites[3] = None;
    state.sites[8] = None;
    apply(&mut state, Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 3, source_sq: 4,
    }).unwrap();
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].tapped = false;
    state.players[0].hand.push(mirror);
    apply(&mut state, Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 8, source_sq: 3,
    }).unwrap();
    assert_eq!(state.sites[8].unwrap().card, pond);
    assert_eq!(state.sites[8].unwrap().physical_card(), mirror);
    assert_ne!(state.terrain_masks().water & (1 << 8), 0);
}

#[test]
fn mirror_realm_can_copy_rubble_without_mana_and_is_banished_when_replaced() {
    let mut state = realm("Mirror Realm");
    let mirror = card_by_name("Mirror Realm").unwrap();
    let rubble = card_by_name("Rubble").unwrap();
    state.sites[4] = Some(Site { is_rubble: true, ..Site::played(rubble, 1, 4) });
    state.sites[3] = None;
    state.sites[8] = None;
    let before = state.source_mana(0);
    let copy = Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 3, source_sq: 4,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&copy));
    apply(&mut state, copy).unwrap();
    assert_eq!(state.source_mana(0), before);
    assert_eq!(state.sites[3].unwrap().card, rubble);
    assert_ne!(state.site_owner_mask(0) & (1 << 3), 0);

    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].tapped = false;
    state.players[0].hand.push(card_by_name("Valley").unwrap());
    let replace = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&replace));
    apply(&mut state, replace).unwrap();
    assert_eq!(state.players[0].banished.as_slice(), &[mirror]);
}

#[test]
fn pathfinder_can_copy_rift_valley_via_a_shift_and_follows_after_the_copy_enters() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Begone!");
    let mirror = card_by_name("Mirror Realm").unwrap();
    let rift = card_by_name("Rift Valley").unwrap();
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    state.players[0].atlas.push(mirror);
    state.sites[3] = Some(Site::played(rift, 1, 3));
    state.sites[4] = None;

    let copy = Action::PullApart {
        source: PullApartSource::Site { hand_idx: None, copy_from: Some(3) },
        sq: 3, direction: RiftDirection::East,
    };
    let actions = expand_actions_without_hooks(&state, 0);
    assert!(actions.contains(&copy));
    assert!(!actions.contains(&Action::activate(state.avatar_of(0).unwrap().id, Activation::RevealAtlas)));
    apply(&mut state, copy).unwrap();
    assert_eq!(state.sites[3].unwrap().card, rift);
    assert_eq!(state.sites[3].unwrap().physical_card(), mirror);
    assert_eq!(state.sites[4].unwrap().physical_card(), rift);
    assert_eq!(state.avatar_of(0).unwrap().sq, 3);
}

// Owner ruling, December 29, 2026: the gap must be adjacent to Pathfinder after his own site slides.
#[test]
fn pathfinder_cannot_open_a_rift_that_slides_him_2_squares_away() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Begone!");
    let rift = card_by_name("Rift Valley").unwrap();
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].card = card_by_name("Pathfinder").unwrap();
    let home = state.units[avatar].sq;
    for sq in 0..5 {
        state.sites[sq] = Some(Site::played(card_by_name("Valley").unwrap(), 0, sq as u8));
    }
    state.sites[4] = None;
    state.players[0].atlas.push(rift);
    let play = |sq| Action::PullApart {
        source: PullApartSource::Site { hand_idx: None, copy_from: None },
        sq, direction: RiftDirection::East,
    };
    assert_eq!(home, 2);
    let offered = expand_actions_without_hooks(&state, 0);
    assert!(offered.contains(&play(2)) && offered.contains(&play(3)));
    assert!(!offered.contains(&play(1)));
    assert!(apply(&mut state, play(1)).is_err());
    apply(&mut state, play(2)).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);
}

#[test]
fn rift_copy_checks_nearby_after_the_sites_shift_and_can_fizzle_on_an_empty_opening() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Mirror Realm");
    let mirror = card_by_name("Mirror Realm").unwrap();
    let rift = card_by_name("Rift Valley").unwrap();
    state.sites[2] = Some(Site::played(rift, 1, 2));
    state.sites[3] = None;
    let too_far = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: Some(2) },
        sq: 1, direction: RiftDirection::East,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&too_far));
    assert!(apply(&mut state, too_far).is_err());
    assert_eq!(state.players[0].hand.as_slice(), &[mirror]);
    assert_eq!(state.sites[2].unwrap().card, rift);

    state.turn = 1;
    state.phase = Phase::Start;
    state.sites.fill(None);
    let blank = Action::AvatarPlaySite { hand_idx: 0, sq: 2 };
    assert_eq!(expand_actions_without_hooks(&state, 0), [blank]);
    apply(&mut state, blank).unwrap();
    assert_eq!(state.sites[2].unwrap().card, mirror);
}

#[test]
fn mirror_realm_can_use_a_copied_cornerstones_extra_placement() {
    let mut state = realm("Mirror Realm");
    let cornerstone = card_by_name("Cornerstone").unwrap();
    state.sites.fill(None);
    state.sites[2] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 2));
    state.sites[6] = Some(Site::played(cornerstone, 1, 6));
    assert_eq!(state.legal_site_mask(0) & 1, 0);
    let copy = Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 0, source_sq: 6,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&copy));
    apply(&mut state, copy).unwrap();
    assert_eq!(state.sites[0].unwrap().card, cornerstone);
}

#[test]
fn mirror_realm_keeps_the_copied_site_but_suppression_stops_its_genesis() {
    let mut state = realm("Mirror Realm");
    let smoke = card_by_name("Smokestacks of Gnaak").unwrap();
    let bloom = card_by_name("Twilight Bloom").unwrap();
    state.sites[2] = Some(Site::played(smoke, 1, 2));
    state.sites[3] = None;
    state.sites[4] = Some(Site::played(bloom, 1, 4));
    let before = state.thresholds_of(0);
    apply(&mut state, Action::PlaySiteCopy {
        hand_idx: Some(0), sq: 3, source_sq: 4,
    }).unwrap();
    assert_eq!(state.sites[3].unwrap().card, bloom);
    assert_eq!(state.thresholds_of(0).air, before.air + 1);
    assert_eq!(state.thresholds_of(0).earth, before.earth);
}

#[test]
fn entering_silencer_checks_site_play_triggers_after_ongoing_effects() {
    let mut state = realm("Fields of Phyxis");
    state.sites[3] = None;
    state.sites[8] = Some(Site::played(card_by_name("Cursed Land").unwrap(), 1, 8));
    state.sites[2] = Some(Site::played(card_by_name("Boulevard of Bones").unwrap(), 1, 2));
    state.sites[7] = Some(Site::played(card_by_name("Cursed Land").unwrap(), 1, 7));
    let life = state.avatar_of(0).unwrap().life;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, life - 2);
    assert!(state.units.iter().any(|unit|
        unit.card.def().name == "Skeleton" && unit.sq == 3 && unit.controller == 1
    ));
}

#[test]
fn silencing_vindictive_nation_is_itself_a_modification_that_triggers() {
    let mut state = realm("Smokestacks of Gnaak");
    state.sites[3] = None;
    state.sites[8] = Some(Site::played(card_by_name("Vindictive Nation").unwrap(), 1, 8));
    let life = state.avatar_of(0).unwrap().life;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, life - 1);
}

#[test]
fn older_smokestacks_wins_and_removing_it_reinstates_the_other_smokestacks() {
    let mut state = realm("Smokestacks of Gnaak");
    let smoke = card_by_name("Smokestacks of Gnaak").unwrap();
    state.sites[2] = None;
    state.sites[3] = None;
    let first = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    apply(&mut state, first).unwrap();
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].tapped = false;
    state.players[0].hand.push(smoke);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 2 }).unwrap();

    assert!(!state.site_is_silenced(3));
    assert!(state.site_is_silenced(2));
    assert!(state.site_is_silenced(9));
    assert!(!state.site_is_silenced(1));

    state.units[avatar].tapped = false;
    state.players[0].hand.push(card_by_name("Mirage").unwrap());
    apply(&mut state, first).unwrap();
    assert!(!state.site_is_silenced(2));
    assert!(!state.site_is_silenced(9));
    assert!(state.site_is_silenced(1));
}

#[test]
fn smokestacks_prevent_adjacent_boulevard_from_summoning_and_leave_bedrock_untouched() {
    let mut state = realm("Smokestacks of Gnaak");
    state.sites[3] = None;
    state.sites[2] = Some(Site::played(card_by_name("Boulevard of Bones").unwrap(), 1, 2));
    state.sites[4] = Some(Site::played(card_by_name("Bedrock").unwrap(), 1, 4));
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert!(state.site_is_silenced(2));
    assert!(!state.site_is_silenced(4));
    assert!(state.units.iter().all(|unit| unit.card.def().name != "Skeleton"));
}

#[test]
fn rift_valley_charges_life_for_sites_near_vindictive_nation_before_the_shift() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = realm("Rift Valley");
    state.sites[0] = Some(Site::played(card_by_name("Vindictive Nation").unwrap(), 1, 0));
    state.sites[1] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 1));
    state.sites[2] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 2));
    state.sites[3] = None;
    let shift = Action::PullApart { source: PullApartSource::Site { hand_idx: Some(0), copy_from: None }, sq: 1, direction: RiftDirection::East };
    assert!(expand_actions_without_hooks(&state, 0).contains(&shift));
    let life = state.avatar_of(0).unwrap().life;
    apply(&mut state, shift).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, life - 3);
    assert_eq!(state.sites[2].unwrap().controller, 1);
}

#[test]
fn vindictive_life_loss_cannot_deal_a_death_blow() {
    let mut state = realm("Smokestacks of Gnaak");
    state.sites[3] = None;
    state.sites[8] = Some(Site::played(card_by_name("Vindictive Nation").unwrap(), 1, 8));
    let avatar = state.unit_index(state.avatar_of(0).unwrap().id).unwrap();
    state.units[avatar].life = 0;
    state.units[avatar].deaths_door = true;
    state.units[avatar].door_turn = state.turn - 1;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.phase, Phase::Main);
    assert_eq!(state.avatar_of(0).unwrap().life, 0);
}

#[test]
fn suppression_removes_printed_flooded_but_preserves_granted_flooded() {
    let mut state = realm("Smokestacks of Gnaak");
    state.sites[3] = None;
    state.sites[8] = Some(Site::played(card_by_name("Mismanaged Mortuary").unwrap(), 1, 8));
    state.flood_site(9, 0);
    assert_eq!(state.terrain_masks().water & ((1 << 8) | (1 << 9)), (1 << 8) | (1 << 9));
    let before = state.thresholds_of(1);
    assert_eq!(before.water, 1);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.terrain_masks().water & ((1 << 8) | (1 << 9)), 1 << 9);
    assert_eq!(state.thresholds_of(1).water, 0);
}

fn fate_realm() -> GameState {
    let mut state = realm("Atlantean Fate");
    for sq in [0, 1, 3] {
        state.sites[sq] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq as u8));
    }
    state
}

#[test]
fn atlantean_fate_modifies_each_eligible_site_once_and_submerges_on_ordinary_water() {
    let mut state = fate_realm();
    for (sq, name) in [(2, "Vindictive Nation"), (7, "Bedrock"), (8, "Gnome Hollows")] {
        state.sites[sq as usize] = Some(Site::played(card_by_name(name).unwrap(), 1, sq));
    }
    let kelpie = minion(&mut state, "Coral-Reef Kelpie", 1, 3);
    let doomed = minion(&mut state, "Beast of Burden", 1, 8);
    let on_bedrock = minion(&mut state, "Field Laborers", 1, 7);
    let artifact_id = state.alloc_id();
    state.realm.artifacts.push(Artifact {
        id: artifact_id,
        card: card_by_name("Bull Whip").unwrap(),
        owner: 0,
        controller: 0,
        sq: 2,
        region: Region::Surface,
        carried_by: Some(state.players[0].avatar_unit_id),
        tapped: false,
        facing: 0,
    });
    let life = state.avatar_of(0).unwrap().life;
    let before = state.thresholds_of(1);

    let cast = Action::CastAura { hand_idx: 0, anchor_sq: 2 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    apply(&mut state, cast).unwrap();

    assert_eq!(state.avatar_of(0).unwrap().life, life - 2);
    let after = state.thresholds_of(1);
    assert_eq!((after.fire, after.earth, after.water), (before.fire - 1, before.earth - 1, 2));
    assert!(state.site_is_silenced(2));
    assert!(!state.site_is_silenced(7));
    assert_eq!(state.units[state.unit_index(kelpie).unwrap()].region, Region::Underwater);
    assert_eq!(state.units[state.unit_index(on_bedrock).unwrap()].region, Region::Surface);
    assert!(state.unit_index(doomed).is_none());
    assert_eq!(state.avatar_of(0).unwrap().region, Region::Surface);
    assert_eq!(state.artifacts[0].region, Region::Underwater);
    assert_eq!(state.artifacts[0].carried_by, None);
}

#[test]
fn atlantean_fate_covers_later_sites_and_removal_restores_the_printed_land() {
    let mut state = fate_realm();
    state.sites[3] = None;
    state.sites[7] = Some(Site::played(card_by_name("Valley").unwrap(), 0, 7));
    apply(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 }).unwrap();
    assert_eq!(state.terrain_masks().water & (1 << 7), 0);
    state.players[0].hand.push(card_by_name("Gnome Hollows").unwrap());
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 3), 0);
    assert!(state.site_is_silenced(3));
    state.players[0].hand.push(card_by_name("Dispel").unwrap());
    let dispel = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(2), target_unit: None,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&dispel));
    apply(&mut state, dispel).unwrap();
    assert!(state.auras.is_empty());
    assert!(state.players[0].cemetery.contains(&card_by_name("Atlantean Fate").unwrap()));
    assert!(!state.site_is_silenced(3));
    assert_ne!(state.terrain_masks().land & (1 << 3), 0);
}

#[test]
fn newer_floodplain_overrides_drought_once_this_turn_then_the_site_drains() {
    let mut state = realm("Drought");
    let pond = card_by_name("Pond").unwrap();
    state.sites[1] = Some(Site::played(card_by_name("Arid Desert").unwrap(), 0, 1));
    state.sites[2] = Some(Site::played(card_by_name("Floodplain").unwrap(), 0, 2));
    state.sites[3] = Some(Site::played(pond, 0, 3));
    state.sites[7] = Some(Site::played(pond, 0, 7));
    state.sites[8] = Some(Site::played(card_by_name("Arid Desert").unwrap(), 0, 8));
    let drought = Action::CastAura { hand_idx: 0, anchor_sq: 2 };
    apply(&mut state, drought).unwrap();
    assert_eq!(state.terrain_masks().water & (1 << 3), 0);
    assert_eq!(state.thresholds_of(0).water, 0);
    let flood = Action::ActivateSite { sq: 2, target: SiteTarget::Site(3) };
    assert!(expand_actions_without_hooks(&state, 0).contains(&flood));
    apply(&mut state, flood).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 3), 0);
    assert_eq!(state.thresholds_of(0).water, 1);
    assert!(apply(&mut state, Action::ActivateSite { sq: 2, target: SiteTarget::Site(7) }).is_err());
    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(state.terrain_masks().water & (1 << 3), 0);
}

#[test]
fn wrath_of_the_sea_floods_one_ring_and_submerges_on_old_and_new_water() {
    let mut state = realm("Wrath of the Sea");
    let pond = card_by_name("Pond").unwrap();
    state.sites[6] = Some(Site::played(pond, 0, 6));
    state.sites[11] = Some(Site::played(pond, 0, 11));
    let old_water = minion(&mut state, "Coral-Reef Kelpie", 1, 6);
    let new_water = minion(&mut state, "Coral-Reef Kelpie", 1, 7);
    let remains_dry = minion(&mut state, "Field Laborers", 1, 8);
    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: None, target_unit: None,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    apply(&mut state, cast).unwrap();
    for id in [old_water, new_water] {
        assert_eq!(state.units[state.unit_index(id).unwrap()].region, Region::Underwater);
    }
    assert_eq!(state.units[state.unit_index(remains_dry).unwrap()].region, Region::Surface);
    assert_eq!(state.terrain_masks().water & (1 << 8), 0);
    apply(&mut state, Action::EndTurn).unwrap();
    assert!(state.unit_index(old_water).is_some());
    assert!(state.unit_index(new_water).is_none());
}

#[test]
fn rift_valley_can_shift_sites_into_an_atlantean_fate_footprint() {
    use sorcery_engine::engine::RiftDirection;

    let mut state = fate_realm();
    let hollows = card_by_name("Gnome Hollows").unwrap();
    let rift = card_by_name("Rift Valley").unwrap();
    state.sites[4] = None;
    state.sites[3] = Some(Site::played(hollows, 0, 3));
    apply(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 }).unwrap();
    assert!(state.site_is_silenced(3));
    state.players[0].hand.push(rift);
    let shift = Action::PullApart {
        source: PullApartSource::Site { hand_idx: Some(0), copy_from: None }, sq: 3, direction: RiftDirection::East,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&shift));
    apply(&mut state, shift).unwrap();
    assert_eq!(state.sites[3].unwrap().card, rift);
    assert!(state.site_is_silenced(3));
    assert_eq!(state.sites[4].unwrap().card, hollows);
    assert!(!state.site_is_silenced(4));
}

#[test]
fn flood_and_drought_use_cast_order_and_dispelling_flood_reveals_drought() {
    let mut state = fate_realm();
    for (sq, name) in [(5, "Pond"), (6, "Pond"), (7, "Arid Desert"), (8, "Arid Desert")] {
        state.sites[sq as usize] = Some(Site::played(card_by_name(name).unwrap(), 0, sq));
    }
    state.players[0].hand.clear();
    state.players[0].hand.extend(["Drought", "Flood", "Dispel"].map(|card| card_by_name(card).unwrap()));
    let drought = Action::CastAura { hand_idx: 0, anchor_sq: 1 };
    apply(&mut state, drought).unwrap();
    assert_eq!(state.terrain_masks().water & (1 << 2), 0);
    let flood = Action::CastAura { hand_idx: 0, anchor_sq: 2 };
    apply(&mut state, flood).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 2), 0);

    // The chosen square is in Flood's footprint alone.
    let dispel = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(3), target_unit: None,
    };
    apply(&mut state, dispel).unwrap();
    assert_eq!(state.auras.len(), 1);
    assert_eq!(state.auras[0].card.def().name, "Drought");
    assert_eq!(state.terrain_masks().water & (1 << 2), 0);
}

#[test]
fn dispel_targets_locations_in_range_and_leaves_artifacts_in_other_regions() {
    let mut state = realm("Dispel");
    state.sites[3] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 3));
    let whip = card_by_name("Bull Whip").unwrap();
    for region in [Region::Surface, Region::Underwater] {
        let id = state.alloc_id();
        state.artifacts.push(Artifact {
            id, card: whip, owner: 1, controller: 1, sq: 3, region,
            carried_by: None, tapped: false, facing: 0,
        });
    }
    let caster_id = state.players[0].avatar_unit_id;
    let cast_at = |sq| Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: None,
    };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast_at(14)));
    assert!(apply(&mut state, cast_at(14)).is_err());
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast_at(3)));
    apply(&mut state, cast_at(3)).unwrap();
    assert_eq!(state.artifacts.len(), 1);
    assert_eq!(state.artifacts[0].region, Region::Underwater);
    assert_eq!(state.players[1].cemetery.as_slice(), &[whip]);
}

#[test]
fn dispel_reserves_every_cemetery_slot_before_removing_the_batch() {
    for spell in ["Dispel", "Disenchant"] {
        let [first, replay] = [(); 2].map(|()| dispel_batch_roundtrip(spell));
        assert_eq!(first, replay);
    }
}

fn dispel_batch_roundtrip(spell: &str) -> String {
    use sorcery_engine::state::Aura;

    let card = |name| card_by_name(name).unwrap();
    let mut state = realm_with_driver(spell);
    state.sites[1] = Some(Site::played(card("Spire"), 0, 1));
    let whip = loose_artifact(&mut state, "Bull Whip", 3);
    let kept = loose_artifact(&mut state, "Ruby Core", 4);
    state
        .artifacts
        .iter_mut()
        .find(|row| row.id == whip)
        .unwrap()
        .owner = 1;
    let aura_id = state.alloc_id();
    state.auras.push(Aura {
        mesmerism: None,
        animation: None,
        copied_from: None,
        id: aura_id,
        card: card("Flood"),
        owner: 1,
        controller: 1,
        sq_mask: 1 << 3,
        entered_turn: 3,
        entered_at: 1,
        border: None,
    });
    let cast = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(3),
        target_unit: None,
    };
    for seat in &mut state.players {
        seat.cemetery.extend(std::iter::repeat_n(card("Zap!"), 64));
    }

    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    #[cfg(feature = "ecs-replay")]
    {
        let attempt = sorcery_engine::ecs::snapshot::attempt(
            &mut state,
            0,
            0,
            cast,
            &StaticScriptRegistry::build(),
        );
        assert_eq!(attempt["result"]["variant"], "Advanced");
        let routes = attempt["clause_routes"].as_array().unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0]["route"], "Program");
        assert_eq!(routes[0]["handler"], "DispelAtChosenLocation");
    }
    #[cfg(not(feature = "ecs-replay"))]
    apply(&mut state, cast).unwrap();
    assert_eq!(&state.players[0].cemetery[64..], &[card(spell)]);
    assert_eq!(
        &state.players[1].cemetery[64..],
        &[card("Bull Whip"), card("Flood")]
    );
    assert_eq!(state.artifacts[0].id, kept);
    assert!(state.auras.is_empty());
    access_boundary(&state)
}

#[test]
fn live_death_cleanup_grows_both_cemeteries_and_preserves_clone_order() {
    use sorcery_engine::effects::deal_damage_to_unit_id;
    use sorcery_engine::engine::check_state_based;

    let [first, replay] = [(); 2].map(|()| {
            let mut state = realm_with_driver("Dispel");
            let card = |name| card_by_name(name).unwrap();
            for seat in &mut state.players {
                seat.cemetery.extend(std::iter::repeat_n(card("Zap!"), 64));
            }
            let left = minion(&mut state, "Field Laborers", 0, 3);
            let right = minion(&mut state, "Bosk Troll", 1, 3);
            for unit in [left, right] {
                deal_damage_to_unit_id(&mut state, unit, 20);
            }
            let mut reuse = state.clone();
            check_state_based(&mut state);
            for (seat, dead) in state.players.iter().zip(["Field Laborers", "Bosk Troll"]) {
                assert_eq!(&seat.cemetery[..64], &[card("Zap!"); 64]);
                assert_eq!(&seat.cemetery[64..], &[card(dead)]);
            }
            assert!([left, right].iter().all(|&id| state.unit_index(id).is_none()));
            let boundary = access_boundary(&state);
            assert_eq!(access_boundary(&state.clone()), boundary);
            reuse.clone_from(&state);
            assert_eq!(access_boundary(&reuse), boundary);
            assert_eq!(reuse.players[0].cemetery, state.players[0].cemetery);
            assert_eq!(reuse.players[1].cemetery, state.players[1].cemetery);
            boundary
        });
    assert_eq!(first, replay);

}

#[test]
#[cfg(feature = "ecs-replay")]
fn dispel_settles_both_bearers_after_the_group_and_resumes_once() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::ecs::snapshot::attempt;
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry, deal_damage_to_unit_id};

    struct LaborerDeathrites;
    impl ScriptRegistry for LaborerDeathrites {
        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            fn laborer(_state: &mut GameState, _ctx: &EffectCtx) {}
            (card.def().name == "Field Laborers").then_some(laborer)
        }
    }

    let [first, replay] = [(); 2].map(|()| {
        let mut state = realm_with_driver("Dispel");
        let bearers = [0, 1].map(|_| minion(&mut state, "Field Laborers", 0, 3));
        for bearer in bearers {
            loose_artifact(&mut state, "Sword and Shield", 3);
            state.artifacts.last_mut().unwrap().carried_by = Some(bearer);
            deal_damage_to_unit_id(&mut state, bearer, 2);
        }
        let cast = Action::CastMagic {
            hand_idx: 0,
            caster_id: state.players[0].avatar_unit_id,
            target_sq: Some(3),
            target_unit: None,
        };
        let result = attempt(&mut state, 0, 0, cast, &LaborerDeathrites);
        assert_eq!(result["result"]["variant"], "Advanced");
        assert!(state.artifacts.is_empty());
        let choices = bearers.map(|unit_id| Action::OrderDeathrite { unit_id });
        assert_eq!(expand_actions_with(&state, 0, &LaborerDeathrites), choices);
        let continuation = &result["snapshot"]["death_flow"]["continuation"];
        assert_eq!(continuation["variant"], "Program");
        assert_eq!(continuation["fields"]["pc"], 1);
        let suspended = access_boundary(&state);
        for choice in choices {
            let mut branch = state.clone();
            let result = attempt(&mut branch, 1, 0, choice, &LaborerDeathrites);
            assert_eq!(result["result"]["variant"], "Advanced");
            assert!(!branch.has_pending_response());
            assert!(bearers.iter().all(|&id| branch.unit_index(id).is_none()));
            assert_eq!(branch.players[0].cemetery.len(), 5);
        }
        suspended
    });
    assert_eq!(first, replay);

}

#[test]
fn the_flood_starts_a_spell_controller_choice_and_floods_later_sites() {
    let mut state = realm_ready_for_the_flood();
    state.sites[7] = None;
    minion(&mut state, "Draconian Bonekite", 0, 2);
    minion(&mut state, "Wyvern", 1, 2);
    cast_the_flood(&mut state);
    assert!(state.has_pending_response());
    assert_eq!(state.action_player(), 0);
    assert!(expand_actions_without_hooks(&state, 1).is_empty());
    assert_eq!(state.terrain_masks().water & 1 << 2, 1 << 2);
    assert_eq!(state.terrain_masks().void & 1 << 7, 1 << 7);
}

fn realm_ready_for_the_flood() -> GameState {
    let mut state = realm("The Flood");
    for sq in [0, 1, 3, 4] {
        state.sites[sq] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq as u8));
    }
    state
}

fn cast_the_flood(state: &mut GameState) {
    let caster_id = state.players[0].avatar_unit_id;
    apply(state, Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: None }).unwrap();
}

#[test]
fn the_flood_rejects_overlapping_types_and_submerges_untyped_minions_and_artifacts() {
    let mut state = realm_ready_for_the_flood();
    let bonekite = minion(&mut state, "Draconian Bonekite", 1, 2);
    let wyvern = minion(&mut state, "Wyvern", 0, 2);
    let woodland_beast = minion(&mut state, "Beast of Burden", 0, 2);
    let untyped = minion(&mut state, "Maiden, Mother, Crone", 0, 2);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card_by_name("Bull Whip").unwrap(), owner: 1, controller: 1, sq: 2,
        region: Region::Surface, carried_by: Some(bonekite), tapped: false, facing: 0,
    });

    cast_the_flood(&mut state);
    let spare_bonekite = Action::ChooseUnit { unit_id: bonekite };
    let spare_wyvern = Action::ChooseUnit { unit_id: wyvern };
    assert!(expand_actions_without_hooks(&state, 0).contains(&spare_bonekite));
    let registry = StaticScriptRegistry::build();
    let viewer = 0u8.try_into().unwrap();
    let policy = sorcery_engine::ecs::observation::observe_for_policy(&state, viewer, &registry);
    assert_eq!(policy.choice_purpose, Some(sorcery_engine::engine::ChoicePurpose::SpareFromSubmersion));
    assert_eq!(policy.visible_choices, expand_actions_without_hooks(&state, 0));
    let recorded = sorcery_engine::ecs::observation::observe(&state, viewer, &registry);
    assert!(recorded.visible_choices.is_empty());
    assert_eq!(recorded.choice_purpose, None);
    assert!(!expand_actions_without_hooks(&state, 0).contains(&Action::ChooseUnit { unit_id: untyped }));
    assert!(apply_action_with::<false, _>(&mut state, 1, spare_bonekite, &StaticScriptRegistry::build(), &mut Vec::new()).is_err());
    assert!(apply(&mut state, Action::EndTurn).is_err());
    apply(&mut state, spare_bonekite).unwrap();
    assert!(apply(&mut state, spare_wyvern).is_err());
    assert!(state.unit_index(wyvern).is_some());
    apply(&mut state, Action::ChooseUnit { unit_id: woodland_beast }).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(state.units[state.unit_index(bonekite).unwrap()].region, Region::Surface);
    assert_eq!(state.units[state.unit_index(woodland_beast).unwrap()].region, Region::Surface);
    assert!(state.unit_index(wyvern).is_none());
    assert!(state.unit_index(untyped).is_none());
    assert_eq!(state.artifacts[0].region, Region::Underwater);
    assert_eq!(state.artifacts[0].carried_by, None);
}

#[test]
fn sparing_azuridge_caravan_claims_every_minion_type() {
    let mut state = realm_ready_for_the_flood();
    let caravan = minion(&mut state, "Azuridge Caravan", 0, 2);
    let bonekite = minion(&mut state, "Draconian Bonekite", 1, 2);
    let laborers = minion(&mut state, "Field Laborers", 0, 2);
    cast_the_flood(&mut state);
    apply(&mut state, Action::ChooseUnit { unit_id: caravan }).unwrap();
    assert!(!state.has_pending_response());
    assert!(state.unit_index(caravan).is_some());
    assert!(state.unit_index(bonekite).is_none());
    assert!(state.unit_index(laborers).is_none());
}

#[test]
fn great_old_ones_flood_persists_after_removal_and_covers_future_sites_and_rubble() {
    let mut state = realm("Great Old One");
    let pond = card_by_name("Pond").unwrap();
    for sq in [1, 3, 4] {
        state.sites[sq] = Some(Site::played(pond, 0, sq as u8));
    }
    state.sites[7] = Some(Site::played(card_by_name("Bedrock").unwrap(), 0, 7));
    state.sites[8] = None;
    state.sites[9] = Some(Site { is_rubble: true, ..Site::played(card_by_name("Rubble").unwrap(), 1, 9) });
    apply(&mut state, Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface }).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 9), 0);
    assert_ne!(state.terrain_masks().land & (1 << 7), 0);
    assert_ne!(state.terrain_masks().void & (1 << 8), 0);
    let index = state.units.iter().position(|unit| unit.card.def().name == "Great Old One").unwrap();
    state.remove_unit(index);
    state.players[0].hand.push(card_by_name("Valley").unwrap());
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 8 }).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 8), 0);
}

#[test]
fn a_newer_realm_flood_overrides_drought_and_a_newer_drought_drains_it() {
    let mut initial = realm_ready_for_the_flood();
    initial.sites[5] = Some(Site::played(card_by_name("Active Volcano").unwrap(), 0, 5));
    initial.sites[6] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 6));
    initial.players[0].hand.push(card_by_name("Drought").unwrap());
    let mut drought_first = initial.clone();
    apply(&mut drought_first, Action::CastAura { hand_idx: 1, anchor_sq: 2 }).unwrap();
    cast_the_flood(&mut drought_first);
    assert_ne!(drought_first.terrain_masks().water & (1 << 2), 0);

    cast_the_flood(&mut initial);
    apply(&mut initial, Action::CastAura { hand_idx: 0, anchor_sq: 2 }).unwrap();
    assert_ne!(initial.terrain_masks().land & (1 << 2), 0);
    assert_ne!(initial.terrain_masks().water & (1 << 4), 0);
}

#[test]
fn the_flood_resolves_drowning_deathrites_without_turning_life_loss_into_damage() {
    let mut state = realm_ready_for_the_flood();
    let untyped = minion(&mut state, "Maiden, Mother, Crone", 1, 2);
    let mut at_death = state.clone();
    let avatar = at_death.unit_index(at_death.players[0].avatar_unit_id).unwrap();
    at_death.units[avatar].life = 0;
    at_death.units[avatar].deaths_door = true;
    at_death.units[avatar].door_turn = at_death.turn - 1;

    let life = state.avatar_of(0).unwrap().life;
    cast_the_flood(&mut state);
    assert!(!state.has_pending_response());
    assert!(state.unit_index(untyped).is_none());
    assert_eq!(state.avatar_of(0).unwrap().life, life - 3);

    cast_the_flood(&mut at_death);
    assert_eq!(at_death.phase, Phase::Main);
    assert_eq!(at_death.winner, None);
}

#[test]
fn waveshaper_offers_sites_near_the_connected_body_of_water() {
    let mut state = realm("Begone!");
    let avatar_id = state.players[0].avatar_unit_id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].card = card_by_name("Waveshaper").unwrap();
    state.sites[2] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 2));
    state.sites[3] = Some(Site::played(card_by_name("Pond").unwrap(), 1, 3));
    state.sites[15] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 15));

    let choices = expand_actions_with(&state, 0, &StaticScriptRegistry::build());
    assert!(choices.iter().any(|choice| matches!(choice,
        Action::ActivateAbility { source_id, ability: Activation::Printed { target_sq: Some(9), .. } } if *source_id == avatar_id
    )));
    let remote = Action::ActivateAbility {
        source_id: avatar_id,
        ability: Activation::Printed { slot: 0, target_sq: Some(15), target_unit: None },
    };
    assert!(apply(&mut state, remote).is_err());
    assert!(!state.units[avatar].tapped);
}

fn water_avatar_realm(name: &str) -> (GameState, u16) {
    let mut state = realm("Begone!");
    let avatar_id = state.players[0].avatar_unit_id;
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].card = card_by_name(name).unwrap();
    state.sites[2] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 2));
    (state, avatar_id)
}

fn avatar_wave(source_id: u16, sq: u8) -> Action {
    Action::ActivateAbility {
        source_id,
        ability: Activation::Printed { slot: 0, target_sq: Some(sq), target_unit: None },
    }
}

#[test]
fn waveshaper_moves_its_standing_wave_without_removing_other_floods() {
    let (mut state, avatar_id) = water_avatar_realm("Waveshaper");
    let first = avatar_wave(avatar_id, 3);
    let second = avatar_wave(avatar_id, 9);
    assert!(apply(&mut state, second).is_err(), "target is out of range from the sole Pond");
    apply(&mut state, first).unwrap();
    assert_ne!(state.terrain_masks().water & (1 << 3), 0);

    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].tapped = false;
    let mut has_another_flood = state.clone();
    has_another_flood.flood_site(3, 0);
    assert!(expand_actions_without_hooks(&state, 0).contains(&second));
    apply(&mut state, second).unwrap();
    assert_eq!(state.terrain_masks().water & ((1 << 3) | (1 << 9)), 1 << 9);
    apply(&mut has_another_flood, second).unwrap();
    assert_eq!(has_another_flood.terrain_masks().water & ((1 << 3) | (1 << 9)), (1 << 3) | (1 << 9));
}

#[test]
fn a_repeat_wave_does_not_strand_submerged_minions_between_floods() {
    let (mut state, avatar_id) = water_avatar_realm("Waveshaper");
    let wave = avatar_wave(avatar_id, 3);
    apply(&mut state, wave).unwrap();
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 3, Region::Underwater).unwrap();
    let avatar = state.unit_index(avatar_id).unwrap();
    state.units[avatar].tapped = false;
    apply(&mut state, wave).unwrap();
    let swimmer = state.units[state.unit_index(swimmer).unwrap()];
    assert_eq!(swimmer.region, Region::Underwater);
    assert!(!swimmer.tapped);
}

#[test]
fn waveshaper_taps_minions_at_bedrock_and_skips_only_their_next_untap() {
    let (mut state, avatar_id) = water_avatar_realm("Waveshaper");
    state.sites[3] = Some(Site::played(card_by_name("Bedrock").unwrap(), 1, 3));
    let walks = minion(&mut state, "Field Laborers", 1, 3);
    let swims = minion(&mut state, "Coral-Reef Kelpie", 1, 3);
    let walks_index = state.unit_index(walks).unwrap();
    let swims_index = state.unit_index(swims).unwrap();
    state.units[walks_index].tapped = true;

    apply(&mut state, avatar_wave(avatar_id, 3)).unwrap();
    assert_ne!(state.terrain_masks().land & (1 << 3), 0);
    assert!(state.units[walks_index].skip_untap);
    assert!(!state.units[swims_index].tapped);
    apply(&mut state, Action::EndTurn).unwrap();
    assert!(state.units[walks_index].tapped);
    assert!(!state.units[walks_index].skip_untap);

    for _ in 0..2 {
        state.phase = Phase::Main;
        let player = state.active_player;
        apply_action_with::<false, _>(
            &mut state, player, Action::EndTurn, &StaticScriptRegistry::build(), &mut Vec::new()
        ).unwrap();
    }
    assert!(!state.units[walks_index].tapped);
}

#[test]
fn avatar_of_water_can_flood_existing_water_and_teleport_to_a_distant_shore() {
    use sorcery_engine::effects::HookKind;

    let (mut state, avatar_id) = water_avatar_realm("Avatar of Water");
    state.sites[3] = Some(Site::played(card_by_name("Pond").unwrap(), 1, 3));
    state.sites[4] = Some(Site::played(card_by_name("Briar Patch").unwrap(), 1, 4));
    assert!(expand_actions_without_hooks(&state, 0).contains(&avatar_wave(avatar_id, 3)));
    assert!(!expand_actions_without_hooks(&state, 0).contains(&avatar_wave(avatar_id, 9)));

    let life = state.avatar_of(0).unwrap().life;
    let action = Action::FloodAndTeleport { sq: 4 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, action, &StaticScriptRegistry::build(), &mut trace).unwrap();

    assert_eq!(state.avatar_of(0).unwrap().sq, 4);
    assert_eq!(state.avatar_of(0).unwrap().life, life - 1);
    assert!(trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::Teleport { mover, .. } if mover == avatar_id)));
    assert!(!trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::MovementStep { .. })));
}

#[test]
fn rhitta_prevents_untaps_before_a_waveshaper_skip_can_be_spent() {
    use sorcery_engine::effects::{EffectCtx, EffectOp, HookKind, OpTarget};

    let (mut state, avatar_id) = water_avatar_realm("Waveshaper");
    let blocked = minion(&mut state, "Field Laborers", 1, 3);
    let rhitta = minion(&mut state, "Rhitta Gawr of Snowdonia", 0, 6);
    apply(&mut state, avatar_wave(avatar_id, 3)).unwrap();
    let untap = |state: &mut GameState| {
        let effect = EffectCtx {
            source_card: card_by_name("Belfry").unwrap(), source_unit: None,
            controller: 1, sq: 3, region: Region::Surface, target_unit: Some(blocked), target_sq: None,
        };
        sorcery_engine::ecs::execute_hook::<false>(
            state, &effect, &[EffectOp::UntapUnit { target: OpTarget::ChosenUnit }],
            HookKind::Activate, &mut Vec::new(),
        );
    };
    untap(&mut state);
    let unit = state.units[state.unit_index(blocked).unwrap()];
    assert!(unit.tapped && unit.skip_untap);

    state.remove_unit(state.unit_index(rhitta).unwrap());
    untap(&mut state);
    let unit = state.units[state.unit_index(blocked).unwrap()];
    assert!(unit.tapped && !unit.skip_untap);
    untap(&mut state);
    assert!(!state.units[state.unit_index(blocked).unwrap()].tapped);
}

fn eviction_realm() -> GameState {
    eviction_realm_with_driver()
}

fn eviction_realm_with_driver() -> GameState {
    let mut state = realm_with_driver("Wave of Eviction");
    state.sites[0] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 0));
    state
}

#[test]
fn wave_of_eviction_requires_an_explicit_direction() {
    let mut state = eviction_realm();
    let ambiguous = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(0), target_unit: None,
    };
    assert!(apply(&mut state, ambiguous).is_err());
    assert_eq!(state.players[0].hand.len(), 1);
}

fn evict(
    state: &GameState, origin: u8, direction: sorcery_engine::engine::CardinalDirection,
) -> Action {
    Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Line { origin, direction }),
    }
}

#[test]
fn wave_of_eviction_carries_a_submerged_enemy_into_sites_as_they_flood() {
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::engine::CardinalDirection;

    let mut state = eviction_realm();
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 0, Region::Underwater).unwrap();
    let other_enemy = minion(&mut state, "Field Laborers", 1, 1);
    let ally = minion(&mut state, "Field Laborers", 0, 1);
    let action = evict(&state, 0, CardinalDirection::East);
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, action, &StaticScriptRegistry::build(), &mut trace).unwrap();

    let path: Vec<_> = trace.iter().filter_map(|hit| match hit.hook_kind {
        HookKind::ForcedStep { mover, to } if mover == swimmer => Some((to.sq, to.region)),
        _ => None,
    }).collect();
    assert_eq!(path, (1..=4).map(|sq| (sq, Region::Underwater)).collect::<Vec<_>>());
    let survivor = state.units[state.unit_index(swimmer).unwrap()];
    assert_eq!((survivor.sq, survivor.region), (4, Region::Underwater));
    assert!(!survivor.tapped);
    assert_eq!(state.units[state.unit_index(other_enemy).unwrap()].sq, 4);
    assert_eq!(state.units[state.unit_index(ally).unwrap()].sq, 1);
    assert_eq!(state.terrain_masks().water & 0b11111, 0b11111);
    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(state.terrain_masks().water & 0b11111, 0b00001);
    assert!(state.unit_index(swimmer).is_none());
}

#[test]
fn wave_of_eviction_crosses_void_but_the_units_do_not_and_the_wave_stops_at_the_edge() {
    use sorcery_engine::engine::CardinalDirection;

    let mut state = eviction_realm();
    state.magellan_wrap = true;
    state.sites[2] = None;
    let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
    state.units[avatar].sq = 5;
    let enemy_before_gap = minion(&mut state, "Field Laborers", 1, 0);
    let enemy_beyond_gap = minion(&mut state, "Field Laborers", 1, 3);
    let action = evict(&state, 0, CardinalDirection::East);
    apply(&mut state, action).unwrap();
    assert_eq!(state.units[state.unit_index(enemy_before_gap).unwrap()].sq, 1);
    assert_eq!(state.units[state.unit_index(enemy_beyond_gap).unwrap()].sq, 4);
    assert_eq!(state.terrain_masks().water & 0b11111, 0b11011);
    assert!(state.sites[2].is_none());
}

#[test]
fn wave_of_eviction_resolves_site_entry_before_the_next_push() {
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::engine::CardinalDirection;

    let mut state = eviction_realm();
    state.sites[1] = Some(Site::played(card_by_name("Bottomless Pit").unwrap(), 0, 1));
    let enemy = minion(&mut state, "Field Laborers", 1, 0);
    let action = evict(&state, 0, CardinalDirection::East);
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, action, &StaticScriptRegistry::build(), &mut trace).unwrap();

    let moves: Vec<_> = trace.iter().filter_map(|hit| match hit.hook_kind {
        HookKind::ForcedStep { mover, to } if mover == enemy => Some(to.sq),
        _ => None,
    }).collect();
    assert_eq!(moves, [1]);
    assert!(state.unit_index(enemy).is_none());
    assert_ne!(state.terrain_masks().water & (1 << 4), 0);
}

#[test]
fn wave_of_eviction_respects_old_salt_anchorman_and_bedrock() {
    use sorcery_engine::engine::CardinalDirection;

    let mut state = eviction_realm();
    state.sites[1] = Some(Site::played(card_by_name("Bedrock").unwrap(), 1, 1));
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 0, Region::Underwater).unwrap();
    let anchor = minion(&mut state, "Old Salt Anchorman", 1, 0);
    let protected = minion(&mut state, "Beast of Burden", 1, 1);
    let unprotected = minion(&mut state, "Field Laborers", 1, 2);
    let action = evict(&state, 0, CardinalDirection::East);
    apply(&mut state, action).unwrap();
    for (unit, sq) in [(swimmer, 0), (anchor, 0), (protected, 1), (unprotected, 4)] {
        assert_eq!(state.units[state.unit_index(unit).unwrap()].sq, sq);
    }
    assert_eq!(state.terrain_masks().water & (1 << 1), 0);
}

#[test]
fn old_salt_anchorman_also_protects_allies_against_forced_submerging() {
    let mut state = realm("Stormy Seas");
    let pond = card_by_name("Pond").unwrap();
    state.sites[0] = Some(Site::played(pond, 0, 0));
    state.sites[1] = Some(Site::played(pond, 0, 1));
    let enemy = minion(&mut state, "Field Laborers", 1, 0);
    let allied_to_caster = minion(&mut state, "Field Laborers", 0, 0);
    minion(&mut state, "Old Salt Anchorman", 1, 1);
    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(0), target_unit: None,
    };
    apply(&mut state, cast).unwrap();
    assert_eq!(state.units[state.unit_index(enemy).unwrap()].region, Region::Surface);
    assert!(state.unit_index(allied_to_caster).is_none());
}

#[test]
fn wave_of_eviction_pushes_enemy_avatars_and_keeps_cargo_attached() {
    let [first, replay] = [evict_with_cargo(), evict_with_cargo()];
    assert_eq!(first, replay);
}

fn evict_with_cargo() -> String {
    use sorcery_engine::engine::CardinalDirection;

    let mut state = eviction_realm_with_driver();
    let avatar = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[avatar].sq = 0;
    let carrier = minion(&mut state, "Beast of Burden", 1, 0);
    let passenger = minion(&mut state, "Field Laborers", 1, 0);
    let passenger_index = state.unit_index(passenger).unwrap();
    state.units[passenger_index].carried_by = Some(carrier);
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card_by_name("Bull Whip").unwrap(), owner: 1, controller: 1,
        sq: 0, region: Region::Surface, carried_by: Some(passenger), tapped: false, facing: 0,
    });

    let action = evict(&state, 0, CardinalDirection::East);
    apply(&mut state, action).unwrap();
    assert_eq!(state.avatar_of(1).unwrap().sq, 4);
    assert_eq!(state.units[state.unit_index(carrier).unwrap()].sq, 4);
    assert_eq!(state.units[passenger_index].sq, 4);
    assert_eq!(state.units[passenger_index].carried_by, Some(carrier));
    assert_eq!(state.artifacts[0].sq, 4);
    assert_eq!(state.artifacts[0].carried_by, Some(passenger));
    access_boundary(&state)
}

#[test]
fn windblast_and_whirlwind_require_their_movement_choices_before_payment() {
    for spell in ["Windblast", "Whirlwind"] {
        let mut state = realm(spell);
        state.sites[1] = Some(Site::played(card_by_name("Spire").unwrap(), 0, 1));
        state.sites[2] = Some(Site::played(card_by_name("Spire").unwrap(), 0, 2));
        let action = Action::CastMagic {
            hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: None, target_unit: None,
        };
        let mana = state.available_mana(0);
        assert!(apply(&mut state, action).is_err(), "{spell} requires an explicit movement choice");
        assert_eq!(state.available_mana(0), mana);
        assert_eq!(state.players[0].hand, [card_by_name(spell).unwrap()]);
    }
}

fn wind_realm(spell: &str) -> GameState {
    wind_realm_with_driver(spell)
}

fn wind_realm_with_driver(spell: &str) -> GameState {
    let mut state = realm_with_driver(spell);
    state.sites[15] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 15));
    for sq in [10, 11, 12] {
        state.sites[sq] = Some(Site::played(card_by_name("Spire").unwrap(), 0, sq as u8));
    }
    state
}

fn loose_artifact(state: &mut GameState, name: &str, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id, card: card_by_name(name).unwrap(), owner: 0, controller: 0, sq,
        region: Region::Surface, carried_by: None, tapped: false, facing: 0,
    });
    id
}

#[test]
fn windblast_pushes_each_piece_once_even_when_pieces_start_in_single_file() {
    let [first, replay] = [windblast_with_cargo(), windblast_with_cargo()];
    assert_eq!(first, replay);
}

fn windblast_with_cargo() -> String {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{ScriptRegistry, SiteMovementHook};
    use sorcery_engine::engine::CardinalDirection;

    // The first site hook observes the complete group, including pieces
    // later in unit-row order and loose artifacts.
    struct ObserveBatch;
    impl ScriptRegistry for ObserveBatch {
        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            fn observe(state: &mut GameState, _: Site, _: u16, from: Option<Loc>, _: Loc, _: bool) {
                if !from.is_some_and(|location| location.sq == 1) {
                    return;
                }
                let carrier = state.units.iter().find(|unit| unit.card.def().name == "Beast of Burden").unwrap();
                let rider = state.units.iter().find(|unit| unit.carried_by == Some(carrier.id)).unwrap();
                assert_eq!((carrier.sq, rider.sq), (2, 2));
                assert_eq!(state.artifacts.iter().map(|artifact| artifact.sq).collect::<Vec<_>>(), [1, 2, 3]);
                assert_eq!(state.units.iter().filter(|unit| unit.card.def().name == "Field Laborers" && unit.sq == 3).count(), 2);
            }
            (card.def().name == "Spire").then_some(observe)
        }
    }

    let mut state = wind_realm_with_driver("Windblast");
    state.sites[1] = Some(Site::played(card_by_name("Spire").unwrap(), 0, 1));
    state.sites[4] = None;
    let carrier = minion(&mut state, "Beast of Burden", 1, 1);
    let rider = minion(&mut state, "Field Laborers", 1, 1);
    let rider_idx = state.unit_index(rider).unwrap();
    state.units[rider_idx].carried_by = Some(carrier);
    let loose = loose_artifact(&mut state, "Bull Whip", 0);
    let held = loose_artifact(&mut state, "Treasure", 1);
    state.artifacts[1].carried_by = Some(rider);
    let monument = loose_artifact(&mut state, "The Immortal Throne", 2);
    let front = minion(&mut state, "Field Laborers", 0, 3);
    let middle = minion(&mut state, "Field Laborers", 0, 2);

    let cast = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &ObserveBatch, &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.hook_kind == sorcery_engine::effects::HookKind::SiteMovement));
    for (unit, sq) in [(carrier, 2), (rider, 2), (middle, 3), (front, 3)] {
        let unit = state.units[state.unit_index(unit).unwrap()];
        assert_eq!(unit.sq, sq);
        assert!(!unit.tapped);
    }
    assert_eq!(state.units[rider_idx].carried_by, Some(carrier));
    for (id, sq) in [(loose, 1), (held, 2), (monument, 3)] {
        assert_eq!(state.artifacts.iter().find(|artifact| artifact.id == id).unwrap().sq, sq);
    }
    assert_eq!(state.artifacts[1].carried_by, Some(rider));
    format!("{trace:?} {}", access_boundary(&state))
}

#[test]
fn windblast_can_move_an_aura_into_the_void_without_clipping_its_footprint() {
    use sorcery_engine::effects::HookKind;
    use sorcery_engine::engine::CardinalDirection;

    let mut state = wind_realm("Windblast");
    let acid = card_by_name("Acid Rain").unwrap();
    for sq in [3, 8] {
        state.sites[sq] = None;
    }
    state.players[0].hand.extend([acid, acid]);
    apply(&mut state, Action::CastAura { hand_idx: 1, anchor_sq: 1 }).unwrap();
    apply(&mut state, Action::CastAura { hand_idx: 1, anchor_sq: 3 }).unwrap();
    let at_edge = state.auras[1].sq_mask;
    let cast = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
    };
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &StaticScriptRegistry::build(), &mut trace).unwrap();
    let expected = [2, 3, 7, 8].into_iter().fold(0, |mask, sq| mask | 1 << sq);
    assert_eq!(state.auras[0].sq_mask, expected);
    assert_eq!(state.auras[1].sq_mask, at_edge);
    assert!(trace.iter().any(|hit| matches!(hit.hook_kind, HookKind::AuraShift { to, .. } if to == expected)));
    assert!(state.sites[3].is_none());
    assert_eq!(state.avatar_of(0).unwrap().sq, 2);
}

#[test]
fn whirlwind_rotates_units_and_artifacts_in_both_directions_without_moving_the_aura() {
    let [first, replay] = [whirlwind_rotation(), whirlwind_rotation()];
    assert_eq!(first, replay);
}

fn whirlwind_rotation() -> Vec<String> {
    let mut state = wind_realm_with_driver("Whirlwind");
    let mut outcomes = Vec::new();
    let occupants = [1, 2, 6, 7].map(|sq| minion(&mut state, "Field Laborers", 0, sq));
    loose_artifact(&mut state, "Bull Whip", 2);
    state.players[0].hand.push(card_by_name("Acid Rain").unwrap());
    apply(&mut state, Action::CastAura { hand_idx: 1, anchor_sq: 1 }).unwrap();
    let aura = state.auras[0].sq_mask;
    for (clockwise, squares, artifact_sq) in [(true, [6, 1, 7, 2], 1), (false, [2, 7, 1, 6], 7)] {
        let mut game = state.clone();
        let cast = Action::CastSpell {
            source: CastSource::Hand(0),
            caster_id: game.players[0].avatar_unit_id,
            target: CastTarget::Movement(MovementTarget::Rotation { anchor: 1, clockwise }),
        };
        assert!(expand_actions_without_hooks(&game, 0).contains(&cast));
        apply(&mut game, cast).unwrap();
        assert_eq!(occupants.map(|id| game.units[game.unit_index(id).unwrap()].sq), squares);
        assert_eq!(game.artifacts[0].sq, artifact_sq);
        assert_eq!(game.auras[0].sq_mask, aura);
        outcomes.push(access_boundary(&game));
    }
    outcomes
}

#[test]
fn magellan_globe_connects_the_edges_until_it_is_dispelled() {
    use sorcery_engine::engine::CardinalDirection;
    let mut state = wind_realm("Magellan Globe");
    state.players[0].hand.extend(["Windblast", "Whirlwind", "Dispel"].map(|name| card_by_name(name).unwrap()));
    let unit = minion(&mut state, "Field Laborers", 0, 4);
    let caster_id = state.players[0].avatar_unit_id;
    assert!(!state.edges_connected());
    apply(&mut state, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface }).unwrap();
    assert!(state.edges_connected());

    let wind = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
    };
    apply(&mut state, wind).unwrap();
    assert_eq!(state.units[state.unit_index(unit).unwrap()].sq, 0);
    assert_eq!(state.artifacts[0].sq, 3);

    let spin = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id,
        target: CastTarget::Movement(MovementTarget::Rotation { anchor: 4, clockwise: false }),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&spin));
    let mut wrapped = state.clone();
    apply(&mut wrapped, spin).unwrap();
    assert_eq!(wrapped.units[wrapped.unit_index(unit).unwrap()].sq, 5);

    let dispel = Action::CastMagic { hand_idx: 1, caster_id, target_sq: Some(3), target_unit: None };
    apply(&mut state, dispel).unwrap();
    assert!(!state.edges_connected());
    assert!(!expand_actions_without_hooks(&state, 0).contains(&spin));
    assert!(apply(&mut state, spin).is_err());
}

#[test]
fn magellan_globe_is_overridden_by_flat_realm_society_and_suppressed_by_acid_rain() {
    let mut state = wind_realm("Magellan Globe");
    apply(&mut state, Action::CastArtifact { hand_idx: 0, sq: 2, region: Region::Surface }).unwrap();
    assert!(state.edges_connected());
    let society = minion(&mut state, "Flat Realm Society", 1, 3);
    assert!(!state.edges_connected());

    let society = state.unit_index(society).unwrap();
    state.units[society].silenced = true;
    assert!(state.edges_connected());
    state.players[0].hand.push(card_by_name("Acid Rain").unwrap());
    apply(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 }).unwrap();
    assert!(!state.edges_connected());
}

#[test]
fn windblast_moves_ongoing_aura_effects_before_checking_the_resulting_terrain() {
    use sorcery_engine::engine::CardinalDirection;

    let mut state = wind_realm("Windblast");
    state.sites[14] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 14));
    let hollows = card_by_name("Gnome Hollows").unwrap();
    for sq in [1, 3] {
        state.sites[sq] = Some(Site::played(hollows, 0, sq as u8));
    }
    state.players[0].hand.push(card_by_name("Atlantean Fate").unwrap());
    apply(&mut state, Action::CastAura { hand_idx: 1, anchor_sq: 1 }).unwrap();
    assert!(state.site_is_silenced(1));
    assert!(!state.site_is_silenced(3));
    let swimmer = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 1, Region::Underwater).unwrap();
    let gust = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Direction(CardinalDirection::East)),
    };
    apply(&mut state, gust).unwrap();
    assert!(!state.site_is_silenced(1));
    assert!(state.unit_index(swimmer).is_none());
    assert!(state.site_is_silenced(3));
    assert_ne!(state.terrain_masks().water & 1 << 3, 0);
}

#[test]
fn bury_requires_a_target_and_spends_the_targets_ward_on_resolution() {
    let mut state = realm("Bury");
    let caster_id = state.players[0].avatar_unit_id;
    let enemy = minion(&mut state, "Field Laborers", 1, 3);
    let slot = state.unit_index(enemy).unwrap();
    state.units[slot].ward = true;
    let cast = |target_unit| Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit };
    assert!(apply(&mut state, cast(None)).is_err());
    let action = cast(Some(enemy));
    assert!(expand_actions_without_hooks(&state, 0).contains(&action));
    apply(&mut state, action).unwrap();
    assert!(!state.units[slot].ward);
    assert_eq!(state.units[slot].region, Region::Surface);
}

#[test]
fn drown_can_target_a_carried_artifact_and_move_its_bearer() {
    let [first, replay] = [drown_carried_artifact(), drown_carried_artifact()];
    assert_eq!(first, replay);
}

fn drown_carried_artifact() -> String {
    let mut state = realm_with_driver("Drown");
    for sq in [2, 3] {
        state.sites[sq] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq as u8));
    }
    let bearer = minion(&mut state, "Coral-Reef Kelpie", 1, 3);
    let cargo = loose_artifact(&mut state, "Bull Whip", 3);
    state.artifacts[0].carried_by = Some(bearer);
    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: None, target_unit: Some(cargo),
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    apply(&mut state, cast).unwrap();
    assert_eq!(state.units[state.unit_index(bearer).unwrap()].region, Region::Underwater);
    assert_eq!(state.artifacts[0].carried_by, Some(bearer));
    assert_eq!(state.artifacts[0].region, Region::Underwater);
    access_boundary(&state)
}

#[test]
fn bury_detaches_an_avatars_artifact_and_preserves_other_cargo() {
    let mut state = realm("Bury");
    let avatar = state.players[0].avatar_unit_id;
    let buried = loose_artifact(&mut state, "Bull Whip", 2);
    loose_artifact(&mut state, "Treasure", 2);
    for artifact in &mut state.artifacts {
        artifact.carried_by = Some(avatar);
    }
    apply(&mut state, Action::CastMagic {
        hand_idx: 0, caster_id: avatar, target_sq: None, target_unit: Some(buried),
    }).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().region, Region::Surface);
    assert_eq!(state.artifacts[0].region, Region::Underground);
    assert_eq!(state.artifacts[0].carried_by, None);
    assert_eq!(state.artifacts[1].region, Region::Surface);
    assert_eq!(state.artifacts[1].carried_by, Some(avatar));
}

#[test]
fn drown_rejects_cross_region_targets_but_can_resolve_on_dry_land() {
    let mut state = realm("Drown");
    state.sites[7] = Some(Site::played(card_by_name("Pond").unwrap(), 0, 7));
    let below = summon_token_at(&mut state, "Coral-Reef Kelpie", 1, 7, Region::Underwater).unwrap();
    let dry = minion(&mut state, "Field Laborers", 1, 3);
    let caster_id = state.players[0].avatar_unit_id;
    let cast = |target| Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit: Some(target) };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&cast(below)));
    assert!(apply(&mut state, cast(below)).is_err());
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast(dry)));
    apply(&mut state, cast(dry)).unwrap();
    assert_eq!(state.units[state.unit_index(dry).unwrap()].region, Region::Surface);
}

#[test]
fn cave_in_checks_the_sites_ward_and_buries_only_occupants_of_a_land_site() {
    let mut state = realm("Cave-In");
    state.sites[3] = Some(Site::played(card_by_name("Valley").unwrap(), 1, 3));
    state.sites[3].as_mut().unwrap().ward = true;
    state.sites[4] = Some(Site::played(card_by_name("Pond").unwrap(), 1, 4));
    let troll = minion(&mut state, "Cave Trolls", 1, 3);
    let laborers = minion(&mut state, "Field Laborers", 1, 3);
    loose_artifact(&mut state, "Bull Whip", 3);
    let caster_id = state.players[0].avatar_unit_id;
    let cast = |sq| Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(sq), target_unit: None };
    assert!(apply(&mut state, cast(4)).is_err());

    let mut warded = state.clone();
    apply(&mut warded, cast(3)).unwrap();
    assert!(!warded.sites[3].unwrap().ward);
    assert_eq!(warded.artifacts[0].region, Region::Surface);
    assert!(warded.unit_index(laborers).is_some());

    state.sites[3].as_mut().unwrap().ward = false;
    apply(&mut state, cast(3)).unwrap();
    assert_eq!(state.units[state.unit_index(troll).unwrap()].region, Region::Underground);
    assert!(state.unit_index(laborers).is_none());
    assert_eq!(state.artifacts[0].region, Region::Underground);
}

#[test]
fn call_of_the_sea_grants_surface_steps_before_forcing_submerge() {
    let [first, replay] = [call_of_the_sea_surface_steps(), call_of_the_sea_surface_steps()];
    assert_eq!(first, replay);
}

fn call_of_the_sea_surface_steps() -> String {
    use sorcery_engine::cards::Keywords;
    let mut state = realm_with_driver("Call of the Sea");
    for sq in [0, 2, 4] {
        state.sites[sq] = Some(Site::played(card_by_name("Pond").unwrap(), 0, sq as u8));
    }
    let anchor = minion(&mut state, "Old Salt Anchorman", 1, 3);
    let kelpie = minion(&mut state, "Coral-Reef Kelpie", 0, 7);
    let rooted = minion(&mut state, "Field Laborers", 0, 1);
    let rooted_index = state.unit_index(rooted).unwrap();
    state.units[rooted_index].extra_keywords.0 |= Keywords::IMMOBILE;
    let below = summon_token_at(&mut state, "Cave Trolls", 0, 7, Region::Underground).unwrap();
    loose_artifact(&mut state, "Bull Whip", 2);

    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id, target_sq: Some(2), target_unit: None,
    };
    assert!(expand_actions_without_hooks(&state, 0).contains(&cast));
    apply(&mut state, cast).unwrap();
    for (id, sq, region) in [
        (anchor, 2, Region::Surface),
        (kelpie, 2, Region::Underwater),
        (rooted, 1, Region::Surface),
        (below, 7, Region::Underground),
    ] {
        let unit = state.units[state.unit_index(id).unwrap()];
        assert_eq!((unit.sq, unit.region), (sq, region));
        assert!(!unit.tapped);
    }
    assert_eq!(state.artifacts[0].region, Region::Surface);
    access_boundary(&state)
}

fn depth_cast_realm(card: &str) -> GameState {
    depth_cast_realm_with_driver(card)
}

fn depth_cast_realm_with_driver(card: &str) -> GameState {
    let mut state = realm_with_driver(card);
    for (sq, site) in [(0, "Stream"), (1, "Stream"), (4, "Spire"), (5, "Spire"), (13, "Stream")] {
        state.sites[sq].as_mut().unwrap().card = card_by_name(site).unwrap();
    }
    state
}

#[test]
fn depth_restricted_minions_cast_only_into_their_printed_region() {
    for (name, sq, region) in [
        ("Awakened Mummies", 2, Region::Underground),
        ("Entombed", 2, Region::Underground),
        ("The Hexham Haunts", 2, Region::Underground),
        ("Drowned", 0, Region::Underwater),
        ("Hearkening Kraken", 0, Region::Underwater),
    ] {
        let mut state = depth_cast_realm(name);
        state.sites[1].as_mut().unwrap().controller = 1;
        state.sites[3].as_mut().unwrap().controller = 1;
        let starting_mana = state.available_mana(0);
        let action = Action::CastMinion { hand_idx: 0, sq, region };
        let on_surface = Action::CastMinion { hand_idx: 0, sq, region: Region::Surface };
        let wrong_site = Action::CastMinion {
            hand_idx: 0,
            sq: if region == Region::Underground { 0 } else { 2 },
            region,
        };
        let enemy_site = Action::CastMinion {
            hand_idx: 0,
            sq: if region == Region::Underground { 3 } else { 1 },
            region,
        };
        let actions = expand_actions_without_hooks(&state, 0);
        assert!(actions.contains(&action), "{name} should be offered at depth");
        assert!(actions.iter().all(|action| {
            !matches!(action, Action::CastMinion { region: offered, .. } if *offered != region)
        }), "{name} should only be offered at depth");
        for illegal in [on_surface, wrong_site, enemy_site] {
            assert!(!actions.contains(&illegal), "{name} offered {illegal:?}");
            assert!(apply(&mut state, illegal).is_err(), "{name} accepted {illegal:?}");
        }
        assert_eq!(state.available_mana(0), starting_mana);
        assert_eq!(state.players[0].hand.len(), 1);
        apply(&mut state, action).unwrap();
        let card = card_by_name(name).unwrap();
        let unit = state.realm.units.iter().find(|unit| unit.card == card).expect(name);
        assert_eq!((unit.sq, unit.region), (sq, region));
        if name == "Awakened Mummies" {
            state.turn += 1;
            assert!(!expand_actions_without_hooks(&state, 0).contains(&Action::MoveUnit {
                unit_id: unit.id, dest: sorcery_engine::grid::Loc { sq, region: Region::Surface },
            }));
        }
    }
}

#[test]
fn hearkening_kraken_cast_cost_depends_on_the_connected_water_at_its_destination() {
    let mut state = depth_cast_realm("Hearkening Kraken");
    state.sites[1].as_mut().unwrap().controller = 1;
    let submerged_enemy = minion(&mut state, "Coral-Reef Kelpie", 1, 1);
    let idx = state.unit_index(submerged_enemy).unwrap();
    state.units[idx].region = Region::Underwater;
    minion(&mut state, "Field Laborers", 1, 1);
    minion(&mut state, "Field Laborers", 0, 0);
    minion(&mut state, "Field Laborers", 1, 13);
    assert!(state.pay_mana(0, (state.available_mana(0) - 4) as u8));
    let cast = |sq| Action::CastMinion { hand_idx: 0, sq, region: Region::Underwater };
    let actions = expand_actions_without_hooks(&state, 0);
    assert!(actions.contains(&cast(0)));
    assert!(!actions.contains(&cast(13)));
    assert!(apply(&mut state, cast(13)).is_err());
    assert_eq!(state.available_mana(0), 4);
    apply(&mut state, cast(0)).unwrap();
    assert_eq!(state.available_mana(0), 0);
}

#[test]
fn hexham_haunts_can_be_cast_burrowed_from_the_cemetery() {
    let mut state = depth_cast_realm("The Hexham Haunts");
    let haunts = state.players[0].hand.remove(0);
    state.players[0].cemetery.extend(std::iter::repeat_n(card_by_name("Zap!").unwrap(), 256));
    state.players[0].cemetery.push(haunts);
    state.players[0].cemetery.push(card_by_name("Drowned").unwrap());
    let actions = expand_actions_without_hooks(&state, 0);
    let action = Action::CastCemeteryMinion { cemetery_idx: 256, sq: 2, region: Region::Underground };
    let surface = Action::CastCemeteryMinion { cemetery_idx: 256, sq: 2, region: Region::Surface };
    let drowned = Action::CastCemeteryMinion { cemetery_idx: 257, sq: 0, region: Region::Underwater };
    assert!(actions.contains(&action));
    for illegal in [surface, drowned] {
        assert!(!actions.contains(&illegal));
        assert!(apply(&mut state, illegal).is_err());
    }
    apply(&mut state, action).unwrap();
    assert!(!state.players[0].cemetery.contains(&haunts));
    assert!(state.units.iter().any(|unit| unit.card == haunts && unit.region == Region::Underground));
    assert_eq!(state.available_mana(0), 7);
}

#[test]
fn awakened_mummies_surface_untapped_and_fight_when_an_enemy_steps_above() {
    let mut state = depth_cast_realm("Awakened Mummies");
    let mummies = summon_token_at(&mut state, "Awakened Mummies", 1, 3, Region::Underground).unwrap();
    let friendly = minion(&mut state, "Field Laborers", 1, 8);
    let entrant = minion(&mut state, "Field Laborers", 0, 2);
    state.turn += 1;
    state.active_player = 1;
    let to = sorcery_engine::grid::Loc { sq: 3, region: Region::Surface };
    let own_move = Action::MoveUnit { unit_id: friendly, dest: to };
    let registry = StaticScriptRegistry::build();
    apply_action_with::<false, _>(&mut state, 1, own_move, &registry, &mut Vec::new()).unwrap();
    assert_eq!(state.units[state.unit_index(mummies).unwrap()].region, Region::Underground);
    let decline = Action::ChooseMoveAttack { attacker_id: friendly, target: None };
    assert!(sorcery_engine::actions::expand_actions_with(&state, 1, &registry).contains(&decline));
    apply_action_with::<false, _>(&mut state, 1, decline, &registry, &mut Vec::new()).unwrap();
    state.active_player = 0;
    apply(&mut state, Action::MoveUnit { unit_id: entrant, dest: to }).unwrap();
    let mummy = state.units[state.unit_index(mummies).unwrap()];
    assert_eq!(mummy.region, Region::Surface);
    assert!(!mummy.tapped);
    assert_eq!(mummy.damage, 2);
    assert!(state.unit_index(entrant).is_none());
}

#[test]
fn raise_dead_excludes_a_protected_pile_only_while_the_threshold_holds() {
    for active in [false, true] {
        let mut state = depth_cast_realm("Raise Dead");
        let victim = card_by_name("Drowned").unwrap();
        state.players[1].cemetery.push(victim);
        for (sq, name) in [(17, "Wormelow Tump"), (18, "Valley"), (19, "Valley")] {
            let owner = if sq == 19 && !active { 0 } else { 1 };
            state.sites[sq] = Some(Site::played(card_by_name(name).unwrap(), owner, sq as u8));
        }
        let cast = cast_actions(&state)[0];
        apply(&mut state, cast).unwrap();
        assert_eq!(state.has_pending_response(), !active);
        assert_eq!(state.players[1].cemetery.as_slice(), [victim]);
    }
}

#[test]
fn the_random_chooser_sees_the_casters_eligible_cemetery_indices() {
    use sorcery_engine::ecs::observation::{observe_for_policy, RandomSelection};
    let mut state = depth_cast_realm("Raise Dead");
    let chosen = card_by_name("Bosk Troll").unwrap();
    let protected = card_by_name("Drowned").unwrap();
    state.players[0].cemetery.extend([chosen, card_by_name("Zap!").unwrap(), chosen]);
    state.players[1].cemetery.push(protected);
    for (sq, name) in [(17, "Wormelow Tump"), (18, "Valley"), (19, "Valley")] {
        state.sites[sq] = Some(Site::played(card_by_name(name).unwrap(), 1, sq as u8));
    }
    minion(&mut state, "Black Cat", 1, 12);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    let registry = StaticScriptRegistry::build();
    assert_eq!(state.action_player(), 1);
    let view = observe_for_policy(&state, 1u8.try_into().unwrap(), &registry);
    let options = view.random.unwrap().options;
    assert_eq!(
        options.iter().map(|o| o.selection).collect::<Vec<_>>(),
        [0, 2].map(|index| RandomSelection::Cemetery { owner: 0, index, card: chosen })
    );
    let mut trace = Vec::new();
    apply_action_with::<false, _>(&mut state, 1, options[1].action, &registry, &mut trace).unwrap();
    let place = expand_actions_without_hooks(&state, 0).into_iter().find(|a| matches!(a, Action::RaiseMinion { .. })).unwrap();
    apply(&mut state, place).unwrap();
    assert_eq!(&state.players[0].cemetery[..2], &[chosen, card_by_name("Zap!").unwrap()]);
    assert_eq!(state.players[1].cemetery.as_slice(), [protected]);
}

#[test]
fn raise_dead_draws_from_both_cemeteries_and_summons_without_casting() {
    let mut state = depth_cast_realm("Raise Dead");
    let drowned = card_by_name("Drowned").unwrap();
    state.players[1].cemetery.extend(std::iter::repeat_n(card_by_name("Zap!").unwrap(), 256));
    state.players[1].cemetery.push(drowned);
    state.players[0].cemetery.push(card_by_name("Bone Spear").unwrap());
    state.sites[3].as_mut().unwrap().controller = 1;
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert!(state.has_pending_response(), "Raise Dead should prompt for placement");
    assert!(state.players[1].cemetery.contains(&drowned));
    let action = Action::RaiseMinion { dest: sorcery_engine::grid::Loc { sq: 3, region: Region::Surface } };
    assert!(expand_actions_without_hooks(&state, 0).contains(&action), "can raise Drowned to an opposing surface");
    let mana = state.available_mana(0);
    apply(&mut state, action).unwrap();
    assert_eq!(state.available_mana(0), mana);
    assert!(!state.has_pending_response());
    assert!(!state.players[1].cemetery.contains(&drowned));
    let unit = state.units.iter().find(|unit| unit.card == drowned).unwrap();
    assert_eq!((unit.owner, unit.controller, unit.region, unit.sq), (1, 0, Region::Surface, 3));
}

#[test]
fn boneyard_collects_choices_before_either_minion_enters() {
    let [first, replay] = [trace_boneyard_access(), trace_boneyard_access()];
    assert_eq!(first, replay);
}

fn trace_boneyard_access() -> Vec<String> {
    let mut state = depth_cast_realm_with_driver("Boneyard");
    let mut boundaries = Vec::new();
    let order = card_by_name("Order of the White Wing").unwrap();
    let haunts = card_by_name("The Hexham Haunts").unwrap();
    for seat in &mut state.players {
        seat.cemetery.extend(std::iter::repeat_n(card_by_name("Zap!").unwrap(), 256));
    }
    state.players[1].cemetery.push(order);
    state.players[0].cemetery.push(haunts);
    let sq = 3;
    state.sites[sq as usize] = None;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq }).unwrap();
    boundaries.push(access_boundary(&state));
    assert!(state.has_pending_response(), "Boneyard should prompt for cemetery choices");
    assert_eq!(state.action_player(), 1);
    assert!(expand_actions_without_hooks(&state, 0).is_empty());
    let choice = expand_actions_without_hooks(&state, 1)[0];
    assert_eq!(choice, Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 256, region: Region::Surface }) });
    let before = format!("{state:?}");
    assert!(apply(&mut state, choice).is_err());
    assert_eq!(format!("{state:?}"), before);
    apply_action_with::<false, _>(&mut state, 1, choice, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    boundaries.push(access_boundary(&state));
    assert_eq!(state.action_player(), 0);
    assert!(state.units.iter().all(|unit| unit.card != order));
    assert!(state.players[1].cemetery.contains(&order));
    let choice = expand_actions_without_hooks(&state, 0)[0];
    apply(&mut state, choice).unwrap();
    boundaries.push(access_boundary(&state));
    assert!(!state.has_pending_response());
    for (card, controller) in [(order, 1), (haunts, 0)] {
        let unit = state.units.iter().find(|unit| unit.card == card).unwrap();
        assert_eq!((unit.controller, unit.sq, unit.region), (controller, sq, Region::Surface));
        assert!(!state.players[controller as usize].cemetery.contains(&card));
    }
    boundaries
}

#[test]
fn order_of_the_white_wing_banishes_cemetery_casts_only_in_its_region() {
    let mut state = depth_cast_realm("The Hexham Haunts");
    let haunts = state.players[0].hand.remove(0);
    state.players[0].cemetery.push(haunts);
    state.players[0].cemetery.push(haunts);
    let order = summon_token_at(&mut state, "Order of the White Wing", 1, 3, Region::Underground).unwrap();
    let slot = state.unit_index(order).unwrap();
    state.units[slot].extra_keywords.0 |= sorcery_engine::cards::Keywords::BURROWING;
    let action = |sq| Action::CastCemeteryMinion { cemetery_idx: 0, sq, region: Region::Underground };
    apply(&mut state, action(2)).unwrap();
    assert!(state.players[0].banished.contains(&haunts));
    assert!(state.units.iter().all(|unit| unit.card != haunts));
    let slot = state.unit_index(order).unwrap();
    state.units[slot].region = Region::Surface;
    apply(&mut state, action(2)).unwrap();
    assert!(state.units.iter().any(|unit| unit.card == haunts));
}

#[test]
fn boneyard_resolves_genesis_after_both_arrive_and_in_non_active_first_order() {
    use sorcery_engine::effects::{EffectCtx, HookKind, ScriptRegistry, deal_damage_to_unit_id};

    struct GenesisProbe;
    impl ScriptRegistry for GenesisProbe {
        fn genesis(&self, card: sorcery_engine::cards::CardId) -> Option<sorcery_engine::effects::HookFn> {
            match card.def().name {
                "Field Laborers" => Some(|state: &mut GameState, ctx: &EffectCtx| {
                    let other = state.units.iter().find(|unit| unit.card.def().name == "Apprentice Wizard"
                        && unit.controller != ctx.controller && unit.sq == ctx.sq).expect("both minions entered").id;
                    deal_damage_to_unit_id(state, other, 20);
                }),
                "Apprentice Wizard" => Some(|_, _| panic!("a minion that left the realm cannot resolve genesis")),
                _ => None,
            }
        }
    }

    let mut state = depth_cast_realm("Boneyard");
    for (player, card) in [(0, "Apprentice Wizard"), (1, "Field Laborers")] {
        state.players[player].cemetery.push(card_by_name(card).unwrap());
    }
    state.sites[3] = None;
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }, &GenesisProbe, &mut trace).unwrap();
    for player in [1, 0] {
        let choice = Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) };
        assert!(expand_actions_without_hooks(&state, player).contains(&choice));
        apply_action_with::<true, _>(&mut state, player, choice, &GenesisProbe, &mut trace).unwrap();
    }
    let summons: Vec<_> = trace.iter().filter(|hit| matches!(hit.hook_kind, HookKind::CemeteryPlacement { .. }))
        .map(|hit| hit.card.def().name).collect();
    assert_eq!(summons, ["Field Laborers", "Apprentice Wizard"]);
    assert!(state.players[0].cemetery.contains(&card_by_name("Apprentice Wizard").unwrap()));
}

#[test]
fn boneyard_waits_for_deathrites_before_the_second_genesis() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry, SiteMovementHook, deal_damage_to_unit_id};

    #[derive(PartialEq, Eq)]
    enum DeathriteEffect {
        None,
        KillWizard,
        KillLaborers,
        DeckOut,
    }

    impl ScriptRegistry for DeathriteEffect {
        fn genesis(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Field Laborers").then_some(|state, _| {
                let victims: Vec<_> = state.units.iter()
                    .filter(|unit| unit.card.def().name == "Root Spider")
                    .map(|unit| unit.id)
                    .collect();
                for id in victims {
                    deal_damage_to_unit_id(state, id, 20);
                }
            })
        }

        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            (card.def().name == "Boneyard").then_some(|state, _, id, _, _, _| {
                let unit = state.unit_index(id).unwrap();
                if state.units[unit].card.def().name == "Field Laborers" {
                    state.units[unit].tapped = true;
                }
            })
        }

        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Root Spider").then_some(match self {
                Self::None => |_: &mut GameState, _: &EffectCtx| {},
                Self::KillWizard => |state, _| {
                    if let Some(wizard) = state.units.iter()
                        .find(|unit| unit.card.def().name == "Apprentice Wizard")
                        .map(|unit| unit.id)
                    {
                        deal_damage_to_unit_id(state, wizard, 20);
                    }
                },
                Self::KillLaborers => |state, _| {
                    let id = state.units.iter().find(|unit| unit.card.def().name == "Field Laborers")
                        .map(|unit| unit.id);
                    if let Some(id) = id {
                        deal_damage_to_unit_id(state, id, 20);
                    }
                },
                Self::DeckOut => |state, ctx| {
                    sorcery_engine::engine::draw_spellbook(state, ctx.controller, 1);
                },
            })
        }
    }

    let card = |name| card_by_name(name).unwrap();
    for registry in [DeathriteEffect::None, DeathriteEffect::KillWizard, DeathriteEffect::KillLaborers, DeathriteEffect::DeckOut] {
        let [first, replay] = [(); 2].map(|()| {
            let mut state = depth_cast_realm_with_driver("Boneyard");
            state.sites[3] = None;
            state.players[0].cemetery.push(card("Apprentice Wizard"));
            state.players[1].cemetery.push(card("Field Laborers"));
            state.players[0].spellbook.push(card("Bone Spear"));
            let spiders = [0, 1].map(|_| minion(&mut state, "Root Spider", 1, 4));
            let mut trace = Vec::new();
            let mut respond = |state: &mut GameState, player, action| {
                apply_action_with::<true, _>(state, player, action, &registry, &mut trace)
            };
            respond(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
            for player in [1, 0] {
                let choice = Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) };
                respond(&mut state, player, choice).unwrap();
            }
            let wizard = state.units.iter().find(|unit| unit.card == card("Apprentice Wizard")).unwrap().id;
            let laborers = state.units.iter().find(|unit| unit.card == card("Field Laborers")).unwrap().id;
            for choice in [
                Action::OrderSummonSite { unit_id: laborers, sq: 3, granted: false },
                Action::OrderGenesis { unit_id: wizard },
            ] {
                respond(&mut state, 0, choice).unwrap();
            }
            assert!(!state.units[state.unit_index(laborers).unwrap()].tapped);
            #[cfg(feature = "ecs-replay")]
            {
                let snapshot = sorcery_engine::ecs::snapshot::capture_death_parity(&state);
                let continuation = &snapshot["death_flow"]["continuation"];
                assert_eq!(continuation["variant"], "SummonEntries");
                let queued = &continuation["fields"]["site_order"][0]["declared"];
                assert_eq!(queued[0]["Site"]["unit_id"], laborers);
                assert_eq!(queued[1]["Genesis"]["unit_id"], wizard);
            }
            assert_eq!(state.players[0].spellbook.as_slice(), &[card("Bone Spear")]);
            assert_eq!(state.action_player(), 1);
            assert_eq!(sorcery_engine::actions::expand_actions_with(&state, 1, &registry),
                spiders.map(|unit_id| Action::OrderDeathrite { unit_id }));
            let waiting = access_boundary(&state);
            let order = Action::OrderDeathrite { unit_id: spiders[1] };
            let before = format!("{state:?}");
            assert!(respond(&mut state, 0, order).is_err());
            assert_eq!(format!("{state:?}"), before);
            respond(&mut state, 1, order).unwrap();
            assert!(!state.has_pending_response());
            let draws = matches!(registry, DeathriteEffect::None | DeathriteEffect::KillLaborers);
            assert_eq!(state.players[0].spellbook.contains(&card("Bone Spear")), !draws);
            assert_eq!(state.players[0].hand.contains(&card("Bone Spear")), draws);
            assert_eq!(state.players[0].cemetery.contains(&card("Apprentice Wizard")),
                registry == DeathriteEffect::KillWizard);
            assert_eq!(state.phase == Phase::Over, registry == DeathriteEffect::DeckOut);
            match registry {
                DeathriteEffect::KillLaborers => assert!(state.unit_index(laborers).is_none()),
                DeathriteEffect::DeckOut => assert!(!state.units[state.unit_index(laborers).unwrap()].tapped),
                _ => assert!(state.units[state.unit_index(laborers).unwrap()].tapped),
            }
            (waiting, access_boundary(&state), format!("{trace:?}"))
        });
        assert_eq!(first, replay);
    }
}

#[test]
fn boneyard_waits_for_chains_between_genesis_abilities() {
    let registry = StaticScriptRegistry::build();
    let card = |name| card_by_name(name).unwrap();
    let [first, replay] = [(); 2].map(|()| {
        let mut state = depth_cast_realm_with_driver("Boneyard");
        state.sites[3] = None;
        loose_artifact(&mut state, "Chains of Prometheus", 4);
        for player in &mut state.players {
            player.cemetery.push(card("Apprentice Wizard"));
            player.spellbook.push(card("Bone Spear"));
        }
        let strongest = [1, 0].map(|owner| {
            [5, 6].map(|sq| minion(&mut state, "Hellhounds", owner, sq))
        });
        let respond = |state: &mut GameState, player, action| {
            apply_action_with::<true, _>(state, player, action, &registry, &mut Vec::new()).unwrap();
        };
        respond(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 3 });
        for player in [1, 0] {
            respond(&mut state, player, Action::ChoosePlacement {
                placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
            });
        }
        assert!(state.players[1].spellbook.is_empty());
        assert_eq!(state.players[0].spellbook.as_slice(), &[card("Bone Spear")]);
        let mut waiting = Vec::new();
        for options in strongest.map(|pair| pair.map(|unit_id| Action::ChooseUnit { unit_id })) {
            assert_eq!(expand_actions_without_hooks(&state, 0), options);
            assert!(expand_actions_without_hooks(&state, 1).is_empty());
            waiting.push(access_boundary(&state));
            respond(&mut state, 0, options[0]);
        }
        assert!(state.players.iter().all(|seat| seat.hand.contains(&card("Bone Spear"))));
        assert!(!state.has_pending_response());
        (waiting, access_boundary(&state))
    });
    assert_eq!(first, replay);

}

#[test]
fn boneyard_waits_for_pith_imps_random_choice_and_arrival_deathrites() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{HookFn, ScriptRegistry, SiteMovementHook, deal_damage_to_unit_id};

    struct EntryProbe;

    impl ScriptRegistry for EntryProbe {
        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            (card.def().name == "Boneyard").then_some(|state, _, id, from, _, _| {
                if from.is_none() && state.units[state.unit_index(id).unwrap()].card.def().name == "Pith Imp" {
                    let victims: Vec<_> = state.units.iter()
                        .filter(|unit| unit.card.def().name == "Root Spider")
                        .map(|unit| unit.id)
                        .collect();
                    for victim in victims {
                        deal_damage_to_unit_id(state, victim, 20);
                    }
                }
            })
        }

        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Root Spider").then_some(|_, _| {})
        }
    }

    let card = |name| card_by_name(name).unwrap();
    let [first, replay] = [(); 2].map(|()| {
        let mut state = depth_cast_realm_with_driver("Boneyard");
        state.sites[3] = None;
        state.seed = 1;
        let avatar = state.units[state.unit_index(state.players[1].avatar_unit_id).unwrap()];
        let charm = loose_artifact(&mut state, "Lucky Charm", 7);
        let charm = state.artifacts.iter_mut().find(|artifact| artifact.id == charm).unwrap();
        charm.carried_by = Some(avatar.id);
        (charm.sq, charm.region) = (avatar.sq, avatar.region);
        state.players[1].cemetery.push(card("Pith Imp"));
        state.players[0].cemetery.push(card("Apprentice Wizard"));
        let spells = [card("Lash"), card("Zap!")];
        state.players[0].hand.extend(spells);
        let drawn = card("Bone Spear");
        state.players[0].spellbook.push(drawn);
        let spiders = [0, 1].map(|_| minion(&mut state, "Root Spider", 1, 7));
        let respond = |state: &mut GameState, player, action| {
            apply_action_with::<true, _>(state, player, action, &EntryProbe, &mut Vec::new())
        };
        respond(&mut state, 0, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
        for player in [1, 0] {
            respond(&mut state, player, Action::ChoosePlacement {
                placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }),
            }).unwrap();
        }
        let imp = state.units.iter().find(|unit| unit.card == card("Pith Imp")).unwrap().id;
        let wizard = state.units.iter().find(|unit| unit.card == card("Apprentice Wizard")).unwrap().id;
        for choice in [
            Action::OrderSummonSite { unit_id: imp, sq: 3, granted: false },
            Action::OrderGenesis { unit_id: wizard },
        ] {
            respond(&mut state, 0, choice).unwrap();
        }
        assert_eq!(state.players[0].spellbook.as_slice(), &[drawn]);
        #[cfg(feature = "ecs-replay")]
        {
            let snapshot = sorcery_engine::ecs::snapshot::capture_death_parity(&state);
            let queued = &snapshot["random_prompt"]["entries"]["site_order"][0]["declared"];
            assert_eq!(queued[0]["Site"]["unit_id"], imp);
            assert_eq!(queued[1]["Genesis"]["unit_id"], wizard);
        }
        let waiting = access_boundary(&state);
        let options = [1, 0].map(|outcome| Action::ChooseRandomOutcome { outcome });
        assert_eq!(expand_actions_without_hooks(&state, 1), options);
        assert_eq!(state.seed, 1u32.wrapping_add(0x6d2b_79f5u32.wrapping_mul(2)));
        let branches = [1, 0].into_iter().zip(options).map(|(ordinal, option)| {
            let mut branch = state.clone();
            assert!(respond(&mut branch, 0, option).is_err());
            assert_eq!(access_boundary(&branch), waiting);
            respond(&mut branch, 1, option).unwrap();
            assert_eq!(branch.seed, state.seed);
            assert_eq!(branch.pith_imp_spells(imp, 1).collect::<Vec<_>>(), [spells[ordinal]]);
            assert_eq!(branch.players[0].spellbook.as_slice(), &[drawn]);
            assert_eq!(sorcery_engine::actions::expand_actions_with(&branch, 1, &EntryProbe),
                spiders.map(|unit_id| Action::OrderDeathrite { unit_id }));
            let settling = access_boundary(&branch);
            respond(&mut branch, 1, Action::OrderDeathrite { unit_id: spiders[0] }).unwrap();
            assert_eq!(branch.seed, state.seed);
            assert_eq!(branch.players[0].hand.as_slice(), &[spells[1 - ordinal], drawn]);
            assert!(!branch.has_pending_response());
            (settling, access_boundary(&branch))
        }).collect::<Vec<_>>();
        (waiting, branches)
    });
    assert_eq!(first, replay);

}

#[test]
fn raise_dead_bureau_toll_is_optional_and_precedes_the_random_choice() {
    raise_dead_bureau_toll_is_optional_and_precedes_the_random_choice_with_driver();
}

fn raise_dead_bureau_toll_is_optional_and_precedes_the_random_choice_with_driver() {
    let mut state = depth_cast_realm_with_driver("Raise Dead");
    state.sites[3].as_mut().unwrap().card = card_by_name("Bureau of Occult Control").unwrap();
    state.players[1].cemetery.push(card_by_name("Field Laborers").unwrap());
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    let seed = state.seed;
    let mana = state.available_mana(0);
    let mut declined = state.clone();
    apply(&mut declined, Action::ChoosePayment { pay: false }).unwrap();
    assert!(!declined.has_pending_response());
    assert_eq!(declined.seed, seed);
    assert_eq!(declined.available_mana(0), mana);
    assert_eq!(declined.players[1].cemetery.len(), 1);
    apply(&mut state, Action::ChoosePayment { pay: true }).unwrap();
    assert_ne!(state.seed, seed);
    assert_eq!(state.available_mana(0), mana - 2);
    assert!(matches!(expand_actions_without_hooks(&state, 0)[0], Action::RaiseMinion { .. }));
}

#[test]
fn mock_court_stacks_and_taxes_entry_after_the_spell_has_been_cast() {
    let mut state = depth_cast_realm("Apprentice Wizard");
    let court = card_by_name("Mock Court").unwrap();
    state.sites[4].as_mut().unwrap().card = court;
    state.sites[5].as_mut().unwrap().card = court;
    state.sites[5].as_mut().unwrap().controller = 1;
    let wizard = state.players[0].hand[0];
    let drawn = card_by_name("Bone Spear").unwrap();
    state.players[0].spellbook.push(drawn);
    let action = Action::CastMinion { hand_idx: 0, sq: 3, region: Region::Surface };
    let mut short = state.clone();
    assert!(short.pay_mana(0, (short.available_mana(0) - 4) as u8));
    assert!(expand_actions_without_hooks(&short, 0).contains(&action));
    apply(&mut short, action).unwrap();
    assert_eq!(short.available_mana(0), 1);
    assert!(short.players[0].banished.contains(&wizard));
    assert_eq!(short.players[0].spellbook.last(), Some(&drawn), "banished wizard has no Genesis");
    assert!(short.units.iter().all(|unit| unit.card != wizard));
    let before = state.available_mana(0);
    apply(&mut state, action).unwrap();
    assert_eq!(state.available_mana(0), before - 5);
    assert!(state.units.iter().any(|unit| unit.card == wizard));
    assert!(state.players[0].hand.contains(&drawn));
}

#[test]
fn mock_court_banishes_the_unpaid_boneyard_summon_before_genesis() {
    let mut state = depth_cast_realm("Boneyard");
    state.sites[4].as_mut().unwrap().card = card_by_name("Mock Court").unwrap();
    state.sites[3] = None;
    let wizard = card_by_name("Apprentice Wizard").unwrap();
    state.players[1].cemetery.push(wizard);
    state.players[0].cemetery.push(wizard);
    let drawn = card_by_name("Bone Spear").unwrap();
    state.players[1].spellbook.push(drawn);
    state.players[0].spellbook.push(drawn);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    let before = state.available_mana(0);
    for player in [1, 0] {
        let choice = Action::ChoosePlacement { placement: Some(Placement::Cemetery { index: 0, region: Region::Surface }) };
        assert!(expand_actions_without_hooks(&state, player).contains(&choice));
        apply_action_with::<false, _>(&mut state, player, choice, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    }
    assert!(state.players[1].banished.contains(&wizard));
    assert_eq!(state.players[1].spellbook.last(), Some(&drawn));
    assert_eq!(state.available_mana(0), before - 1);
    assert!(state.players[0].hand.contains(&drawn));
}

#[test]
fn border_militia_allows_the_caster_to_choose_which_summons_mock_court_is_paid_for() {
    let [first, replay] = [(); 2].map(|()| {
        let mut state = depth_cast_realm_with_driver("Border Militia");
        state.sites[4].as_mut().unwrap().card = card_by_name("Mock Court").unwrap();
        state.sites[7].as_mut().unwrap().controller = 1;
        assert!(state.pay_mana(0, (state.available_mana(0) - 4) as u8));
        let cast = cast_actions(&state)[0];
        let militia = card_by_name("Border Militia").unwrap();
        let mut no_borders = state.clone();
        no_borders.sites[7].as_mut().unwrap().controller = 0;
        apply(&mut no_borders, cast).unwrap();
        assert!(!no_borders.has_pending_response());
        assert_eq!(no_borders.players[0].cemetery.as_slice(), &[militia]);

        apply(&mut state, cast).unwrap();
        assert!(state.has_pending_response(), "one mana buys a choice of one Foot Soldier");
        assert!(!state.players[0].cemetery.contains(&militia));
        let site_choice = |sites| Action::ChooseSites { sites: SiteSelection::Subset(sites) };
        let squares = [12, 8, 6, 2];
        assert_eq!(state.pending_choice_source(0, site_choice(1 << 12)), Some(militia));
        assert_eq!(state.pending_choice_source(0, site_choice(0)), None);
        assert_eq!(state.pending_choice_source(1, site_choice(1 << 12)), None);
        assert_eq!(expand_actions_without_hooks(&state, 0), squares.map(|sq| site_choice(1 << sq)));
        assert!(expand_actions_without_hooks(&state, 1).is_empty());
        let token = card_by_name("Foot Soldier").unwrap();
        assert!(state.units.iter().all(|unit| unit.card != token));

        let registry = StaticScriptRegistry::build();
        let original = format!("{state:?}");
        for (player, invalid) in [
            (1, site_choice(1 << 2)),
            (0, site_choice(1 << 31)),
            (0, site_choice(0)),
            (0, site_choice((1 << 2) | (1 << 6))),
        ] {
            assert_eq!(
                apply_action_with::<true, _>(&mut state, player, invalid, &registry, &mut Vec::new()),
                Err("illegal summon site choice"),
            );
            assert_eq!(format!("{state:?}"), original);
        }
        let branches = squares.map(|sq| {
            let mut branch = state.clone();
            let mut trace = Vec::new();
            let choice = site_choice(1 << sq);
            apply_action_with::<true, _>(&mut branch, 0, choice, &registry, &mut trace).unwrap();
            assert_eq!(branch.available_mana(0), 0);
            assert!(!branch.has_pending_response());
            assert_eq!(
                branch.units.iter().filter(|unit| unit.card == token).map(|unit| unit.sq).collect::<Vec<_>>(),
                [sq],
            );
            assert_eq!(branch.players[0].cemetery.as_slice(), &[militia]);
            assert!(apply(&mut branch, choice).is_err());
            (access_boundary(&branch), format!("{trace:?}"))
        });
        assert_eq!(format!("{state:?}"), original);
        (access_boundary(&state), branches)
    });
    assert_eq!(first, replay);

}

#[test]
fn border_militia_waits_for_deathrites_between_site_entries() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{HookFn, HookKind, ScriptRegistry, SiteMovementHook, deal_damage_to_unit_id};

    struct EntryProbe { deck_out: bool }

    impl ScriptRegistry for EntryProbe {
        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            (card.def().name == "Valley").then_some(|state, _, id, from, _, _| {
                assert!(from.is_none());
                let prior = state.units.iter()
                    .filter(|unit| unit.card.def().name == "Foot Soldier" && unit.id < id)
                    .count();
                let sq = match prior {
                    0 => 7,
                    3 => 0,
                    _ => return,
                };
                let victims: Vec<_> = state.units.iter()
                    .filter(|unit| unit.card.def().name == "Root Spider" && unit.sq == sq)
                    .map(|unit| unit.id)
                    .collect();
                for victim in victims {
                    deal_damage_to_unit_id(state, victim, 20);
                }
            })
        }

        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            (card.def().name == "Root Spider").then_some(if self.deck_out {
                |state, ctx| sorcery_engine::engine::draw_spellbook(state, ctx.controller, 1)
            } else {
                |_, _| {}
            })
        }
    }

    let [first, replay] = [(); 2].map(|()| {
        let registry = EntryProbe { deck_out: false };
        let mut state = depth_cast_realm_with_driver("Border Militia");
        state.sites[7].as_mut().unwrap().controller = 1;
        state.sites[17].as_mut().unwrap().controller = 1;
        let valley = card_by_name("Valley").unwrap();
        for site in state.sites.iter_mut().flatten().filter(|site| site.controller == 0) {
            site.card = valley;
        }
        state.sites[4].as_mut().unwrap().card = card_by_name("Mock Court").unwrap();
        assert!(state.pay_mana(0, (state.available_mana(0) - 7) as u8));
        let waves = [7, 0].map(|sq| [0, 1].map(|_| minion(&mut state, "Root Spider", 1, sq)));
        let cast = cast_actions(&state)[0];
        let mut trace = Vec::new();
        apply_action_with::<true, _>(&mut state, 0, cast, &registry, &mut trace).unwrap();
        let choice = Action::ChooseSites { sites: SiteSelection::Subset((1 << 2) | (1 << 6) | (1 << 8) | (1 << 12)) };
        assert!(expand_actions_without_hooks(&state, 0).contains(&choice));
        #[cfg(feature = "ecs-replay")]
        let prompt_frame = {
            let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
            let frame = &snapshot["summon_sites"]["frame"];
            assert!(frame["id"].is_string());
            assert!(frame["decision"].is_string());
            Some((frame["id"].clone(), frame["decision"].clone()))
        };
        let prompt = access_boundary(&state);
        apply_action_with::<true, _>(&mut state, 0, choice, &registry, &mut trace).unwrap();
        let entries = |trace: &[sorcery_engine::effects::TraceHit]| {
            trace.iter().filter(|hit| matches!(hit.hook_kind, HookKind::SiteEntry)).count()
        };
        let summoned = state.units.iter().filter(|unit| unit.card.def().name == "Foot Soldier").count();
        assert_eq!(summoned, 4);
        assert_eq!(entries(&trace), 0);
        for expected_count in (2..=4).rev() {
            let offered = sorcery_engine::actions::expand_actions_with(&state, 0, &registry);
            assert_eq!(offered.len(), expected_count);
            assert!(offered.iter().all(|choice| matches!(choice, Action::OrderSummonSite { .. })));
            apply_action_with::<true, _>(&mut state, 0, offered[0], &registry, &mut trace).unwrap();
        }
        let militia = card_by_name("Border Militia").unwrap();
        #[cfg(feature = "ecs-replay")]
        let mut framed_decisions = Vec::new();
        let mut waiting = Vec::new();
        for (index, spiders) in waves.into_iter().enumerate() {
            assert_eq!(entries(&trace), [1, 4][index]);
            assert!(!state.players[0].cemetery.contains(&militia));
            let offered = spiders.map(|unit_id| Action::OrderDeathrite { unit_id });
            assert_eq!(sorcery_engine::actions::expand_actions_with(&state, 1, &registry), offered);
            #[cfg(feature = "ecs-replay")]
            {
                let snapshot = sorcery_engine::ecs::snapshot::capture(&state);
                let stack = &snapshot["death_flow"]["frames"]["driver"];
                let caller = &stack["stack"][0];
                assert_eq!(caller["payload"]["variant"], "SummonEntries");
                framed_decisions.push((caller["id"].clone(), stack["decision"]["id"].clone()));
            }
            waiting.push(access_boundary(&state));
            if index == 1 {
                let mut terminal = state.clone();
                apply_action_with::<true, _>(
                    &mut terminal, 1, offered[0], &EntryProbe { deck_out: true }, &mut Vec::new(),
                ).unwrap();
                assert_eq!(terminal.phase, Phase::Over);
                assert!(!terminal.has_pending_response());
                assert_eq!(terminal.players[0].cemetery.as_slice(), &[militia]);
                waiting.push(access_boundary(&terminal));
            }
            apply_action_with::<true, _>(&mut state, 1, offered[0], &registry, &mut trace).unwrap();
        }
        #[cfg(feature = "ecs-replay")]
        {
            let (frame, decision) = prompt_frame.expect("framed site selection");
            assert_eq!(framed_decisions[0].0, frame);
            assert_ne!(framed_decisions[0].1, decision);
            assert_eq!(framed_decisions[0].0, framed_decisions[1].0);
            assert_ne!(framed_decisions[0].1, framed_decisions[1].1);
        }
        assert_eq!(entries(&trace), summoned);
        assert!(!state.has_pending_response());
        assert_eq!(state.players[0].cemetery.as_slice(), &[militia]);
        (prompt, waiting, access_boundary(&state), format!("{trace:?}"))
    });
    assert_eq!(first, replay);

}

#[test]
fn overflowing_court_disables_other_courts_until_its_controllers_next_turn() {
    let mut state = depth_cast_realm("Overflowing Court");
    state.sites[3] = None;
    state.sites[4].as_mut().unwrap().card = card_by_name("Mock Court").unwrap();
    state.sites[5].as_mut().unwrap().card = card_by_name("Court of Equity").unwrap();
    let jester = minion(&mut state, "Court Jester", 0, 8);
    let courtesan = minion(&mut state, "Courtesan Thaïs", 0, 8);
    let jester_slot = state.unit_index(jester).unwrap();
    state.units[jester_slot].ward = true;
    state.units[jester_slot].stealth = true;
    let courtesan_slot = state.unit_index(courtesan).unwrap();
    state.units[courtesan_slot].power_mod = 1;
    state.turn += 1;
    let thresholds_before = state.thresholds_of(0);
    let mana_before = state.available_mana(0);
    let source_before = state.source_mana(0);
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    assert_eq!(state.available_mana(0), mana_before - 1);
    let th = state.thresholds_of(0);
    assert_eq!((th.air, th.earth, th.water), (thresholds_before.air - 1, thresholds_before.earth - 1, thresholds_before.water + 1));
    let jester_unit = state.units[state.unit_index(jester).unwrap()];
    assert!(!jester_unit.ward && !jester_unit.stealth);
    let movement = |unit_id| Action::MoveUnit { unit_id, dest: sorcery_engine::grid::Loc { sq: 9, region: Region::Surface } };
    let choices = expand_actions_without_hooks(&state, 0);
    assert!(!choices.contains(&movement(jester)));
    assert!(choices.contains(&movement(courtesan)));
    assert!(apply(&mut state, movement(jester)).is_err());

    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(state.source_mana(0), source_before - 1, "Courts stay disabled on the opponent's turn");
    state.phase = Phase::Main;
    apply_action_with::<false, _>(&mut state, 1, Action::EndTurn, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    state.phase = Phase::Main;
    let th = state.thresholds_of(0);
    assert_eq!((th.air, th.earth), (thresholds_before.air, thresholds_before.earth));
    assert!(expand_actions_without_hooks(&state, 0).contains(&movement(jester)));
    assert!(!state.units[state.unit_index(jester).unwrap()].ward);
}

#[test]
fn overflowing_court_stops_mock_courts_toll_even_if_the_mock_court_arrives_later() {
    let mut state = depth_cast_realm("Overflowing Court");
    state.sites[3] = None;
    state.sites[6] = None;
    state.sites[14].as_mut().unwrap().controller = 1;
    state.sites[15].as_mut().unwrap().controller = 1;
    state.sites[13].as_mut().unwrap().controller = 1;
    apply(&mut state, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    apply(&mut state, Action::EndTurn).unwrap();
    state.phase = Phase::Main;
    let court = card_by_name("Mock Court").unwrap();
    let wizard = card_by_name("Apprentice Wizard").unwrap();
    state.sites[15].as_mut().unwrap().card = card_by_name("Spire").unwrap();
    state.sites[19] = None;
    state.players[1].hand.push(court);
    state.players[1].hand.push(wizard);
    state.players[1].spellbook.push(card_by_name("Bone Spear").unwrap());
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    let mana_before = state.available_mana(1);
    apply_action_with::<false, _>(&mut state, 1, Action::AvatarPlaySite { hand_idx: 0, sq: 19 }, &registry, &mut trace).unwrap();
    assert_eq!(state.available_mana(1), mana_before);
    apply_action_with::<false, _>(&mut state, 1, Action::CastMinion { hand_idx: 0, sq: 15, region: Region::Surface }, &registry, &mut trace).unwrap();
    assert_eq!(state.available_mana(1), mana_before - 3);
    assert!(state.units.iter().any(|unit| unit.card == wizard));
}

#[test]
fn court_of_equity_charges_once_per_copy_for_elite_and_unique_spells() {
    for (name, base, per_court) in [("Panpipes of Pnom", 3, 1), ("Atlantean Fate", 5, 2)] {
        let mut state = depth_cast_realm(name);
        let equity = card_by_name("Court of Equity").unwrap();
        state.sites[4].as_mut().unwrap().card = equity;
        state.sites[5].as_mut().unwrap().card = equity;
        state.sites[5].as_mut().unwrap().controller = 1;
        let card = state.players[0].hand[0];
        let is_cast = |action: &Action| matches!(action, Action::CastArtifact { .. } | Action::CastAura { .. });
        let intended = expand_actions_without_hooks(&state, 0).into_iter().find(is_cast).unwrap();
        let mut short = state.clone();
        assert!(short.pay_mana(0, (short.available_mana(0) - base) as u8));
        assert!(!expand_actions_without_hooks(&short, 0).iter().any(is_cast));
        assert!(apply(&mut short, intended).is_err());
        assert_eq!(short.players[0].hand[0], card);

        let before = state.available_mana(0);
        apply(&mut state, intended).unwrap();
        assert_eq!(state.available_mana(0), before - base - 2 * per_court);
    }
}

#[test]
fn mobbed_court_stacks_life_loss_on_casting_and_ignores_direct_summons() {
    let mut state = depth_cast_realm("Recurring Specter");
    let court = card_by_name("Mobbed Court").unwrap();
    state.sites[4].as_mut().unwrap().card = court;
    state.sites[5].as_mut().unwrap().card = court;
    state.sites[9].as_mut().unwrap().card = card_by_name("Spire").unwrap();
    let specter = state.players[0].hand.remove(0);
    state.players[0].cemetery.push(specter);
    let before = state.avatar_of(0).unwrap().life;
    let mut cast = state.clone();
    apply(&mut cast, Action::CastCemeteryMinion { cemetery_idx: 0, sq: 3, region: Region::Surface }).unwrap();
    assert_eq!(cast.avatar_of(0).unwrap().life, before);
    apply(&mut cast, Action::OrderCastSiteReaction { sq: 4 }).unwrap();
    assert_eq!(cast.avatar_of(0).unwrap().life, before - 2);

    state.players[0].hand.push(card_by_name("Raise Dead").unwrap());
    state.sites[4].as_mut().unwrap().card = card_by_name("Spire").unwrap();
    state.sites[5].as_mut().unwrap().card = card_by_name("Spire").unwrap();
    state.sites[6].as_mut().unwrap().card = court;
    let spell = cast_actions(&state)[0];
    apply(&mut state, spell).unwrap();
    let before_resolve = state.avatar_of(0).unwrap().life;
    let action = Action::RaiseMinion { dest: sorcery_engine::grid::Loc { sq: 3, region: Region::Surface } };
    apply(&mut state, action).unwrap();
    assert_eq!(state.avatar_of(0).unwrap().life, before_resolve);
}

#[test]
fn court_jester_discards_for_both_nearby_avatars_in_its_region() {
    let mut state = realm("Valley");
    let jester = minion(&mut state, "Court Jester", 0, 7);
    state.players[1].hand.push(card_by_name("Stream").unwrap());
    let opponent = state.unit_index(state.avatar_of(1).unwrap().id).unwrap();
    state.units[opponent].sq = 11;
    let mut other_region = state.clone();
    other_region.units[opponent].region = Region::Underground;
    apply(&mut other_region, Action::EndTurn).unwrap();
    assert_eq!(other_region.players[1].hand.len(), 1);
    assert!(other_region.players[0].hand.is_empty());

    assert!(!state.units[state.unit_index(jester).unwrap()].is_disabled());
    apply(&mut state, Action::EndTurn).unwrap();
    for (player, expected) in [(0, "Valley"), (1, "Stream")] {
        assert!(state.players[player].hand.is_empty());
        assert!(state.players[player].cemetery.contains(&card_by_name(expected).unwrap()));
    }
}

#[test]
fn seelie_court_draws_for_both_players_and_rechecks_deck_out_after_each_draw() {
    let mut state = realm("Valley");
    minion(&mut state, "Seelie Court", 1, 17);
    let faerie = minion(&mut state, "Tooth Faeries", 0, 2);
    let slot = state.unit_index(faerie).unwrap();
    state.units[slot].disabled = true;
    for (player, name) in [(0, "Bone Spear"), (1, "Lash")] {
        state.players[player].spellbook.push(card_by_name(name).unwrap());
    }
    let mut enough = state.clone();
    for player in 0..2 {
        enough.players[player].spellbook.push(card_by_name("Zap!").unwrap());
    }
    apply(&mut enough, Action::EndTurn).unwrap();
    assert_eq!(enough.phase, Phase::Start, "drawing the last card does not lose yet");
    assert_eq!(enough.players[0].hand.len(), 3);
    assert_eq!(enough.players[1].hand.len(), 2);

    let mut one_empty = state.clone();
    one_empty.players[1].spellbook.push(card_by_name("Zap!").unwrap());
    apply(&mut one_empty, Action::EndTurn).unwrap();
    assert_eq!((one_empty.phase, one_empty.winner), (Phase::Over, Some(1)));
    assert!(one_empty.decked_out);
    assert_eq!(one_empty.players[1].hand.len(), 2);

    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!((state.phase, state.winner), (Phase::Over, None));
    assert!(state.decked_out);
}

#[test]
fn unseelie_court_takes_spell_choices_from_both_players_before_discarding() {
    unseelie_court_takes_spell_choices_from_both_players_before_discarding_with_driver();
}

fn unseelie_court_takes_spell_choices_from_both_players_before_discarding_with_driver() {
    let mut state = realm_with_driver("Valley");
    minion(&mut state, "Unseelie Court", 1, 17);
    for (player, names) in [(0, ["Bone Spear", "Lash"]), (1, ["Valley", "Zap!"])] {
        for name in names {
            state.players[player].hand.push(card_by_name(name).unwrap());
        }
    }
    apply(&mut state, Action::EndTurn).unwrap();
    assert!(state.has_pending_response(), "Unseelie Court asks for spell discards before the normal draw");
    assert_eq!(state.action_player(), 1);
    assert!(expand_actions_without_hooks(&state, 0).is_empty());
    let choices = expand_actions_without_hooks(&state, 1);
    assert_eq!(choices.len(), 1);
    let before = state.players[1].hand.clone();
    apply_action_with::<false, _>(&mut state, 1, choices[0], &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    assert_eq!(state.action_player(), 0);
    assert_eq!(state.players[1].hand, before, "discards take effect together");
    let choices = expand_actions_without_hooks(&state, 0);
    assert_eq!(choices.len(), 2);
    apply(&mut state, choices[1]).unwrap();
    assert_eq!(state.action_player(), 1);
    assert!(!state.has_pending_response());
    assert_eq!(state.phase, Phase::Start);
    assert_eq!(state.players[1].hand, [card_by_name("Valley").unwrap()]);
    assert_eq!(state.players[0].cemetery.last(), Some(&card_by_name("Lash").unwrap()));
}

#[test]
fn start_trigger_order_is_chosen_before_seelie_or_unseelie_resolves() {
    start_trigger_order_is_chosen_before_seelie_or_unseelie_resolves_with_driver();
}

fn start_trigger_order_is_chosen_before_seelie_or_unseelie_resolves_with_driver() {
    let mut state = realm_with_driver("Valley");
    let seelie = minion(&mut state, "Seelie Court", 1, 17);
    let unseelie = minion(&mut state, "Unseelie Court", 1, 16);
    let spell = card_by_name("Bone Spear").unwrap();
    for p in &mut state.players {
        p.spellbook.push(spell);
        p.spellbook.push(spell);
    }
    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(expand_actions_without_hooks(&state, 1), [
        Action::OrderStartTrigger { unit_id: seelie },
        Action::OrderStartTrigger { unit_id: unseelie },
    ]);
    assert!(state.players.iter().all(|p| p.spellbook.len() == 2));
    let mut draw_first = state.clone();
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    apply_action_with::<false, _>(&mut state, 1, Action::OrderStartTrigger { unit_id: unseelie }, &registry, &mut trace).unwrap();
    assert!(!state.has_pending_response(), "no spells to discard before drawing");
    assert!(state.players.iter().all(|p| p.hand.contains(&spell)));

    apply_action_with::<false, _>(&mut draw_first, 1, Action::OrderStartTrigger { unit_id: seelie }, &registry, &mut trace).unwrap();
    assert_eq!(draw_first.action_player(), 1);
    assert!(apply_action_with::<false, _>(&mut draw_first, 1, Action::DrawChoice { deck: sorcery_engine::engine::DeckChoice::Atlas }, &registry, &mut trace).is_err());
    for player in [1, 0] {
        for _ in 0..2 {
            let action = expand_actions_without_hooks(&draw_first, player)[0];
            assert!(matches!(action, Action::ChooseHandCard { .. }));
            apply_action_with::<false, _>(&mut draw_first, player, action, &registry, &mut trace).unwrap();
        }
    }
    assert!(!draw_first.has_pending_response());
    assert!(draw_first.players.iter().all(|p| !p.hand.contains(&spell) && p.cemetery.len() == 2));
}

#[test]
fn end_turn_locks_in_both_orders_and_resolves_non_active_triggers_first() {
    end_turn_locks_in_both_orders_and_resolves_non_active_triggers_first_with_driver();
}

fn end_turn_locks_in_both_orders_and_resolves_non_active_triggers_first_with_driver() {
    use sorcery_engine::effects::HookKind;
    let mut state = realm_with_driver("Bone Spear");
    let killed = minion(&mut state, "Court Jester", 0, 7);
    let survivor = minion(&mut state, "Court Jester", 0, 8);
    let trap = card_by_name("Sentinel Trap").unwrap();
    for sq in [2, 17] {
        let id = state.alloc_id();
        state.artifacts.push(Artifact {
            facing: 0, id, card: trap, owner: 1, controller: 1, sq,
            region: Region::Surface, carried_by: None, tapped: false,
        });
    }
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    let turn = state.turn;
    apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace).unwrap();
    assert!(state.has_pending_response(), "non-active player declares first");
    assert_eq!(state.action_player(), 1);
    assert!(expand_actions_with(&state, 0, &registry).is_empty());
    assert!(trace.is_empty());
    let non_active = expand_actions_with(&state, 1, &registry);
    assert_eq!(non_active.len(), 2);
    apply_action_with::<true, _>(&mut state, 1, non_active[1], &registry, &mut trace).unwrap();
    assert_eq!(state.action_player(), 0);
    assert_eq!(state.turn, turn);
    assert!(state.unit_index(killed).is_some());
    assert!(trace.is_empty());

    let active_choice = Action::OrderEndTrigger { source_id: survivor };
    assert_eq!(expand_actions_with(&state, 0, &registry), [
        Action::OrderEndTrigger { source_id: killed }, active_choice,
    ]);
    assert!(expand_actions_with(&state, 1, &registry).is_empty());
    assert!(apply_action_with::<true, _>(&mut state, 1, active_choice, &registry, &mut trace).is_err());
    assert!(apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace).is_err());
    apply_action_with::<true, _>(&mut state, 0, active_choice, &registry, &mut trace).unwrap();
    assert!(!state.has_pending_response());
    assert_eq!(state.turn, turn + 1);
    assert!(state.unit_index(killed).is_none());
    assert!(state.unit_index(survivor).is_some());
    let resolved: Vec<_> = trace.iter().filter(|t| t.hook_kind == HookKind::EndOfTurn)
        .map(|t| t.card.def().name).collect();
    assert_eq!(resolved, ["Sentinel Trap", "Sentinel Trap", "Court Jester"]);
}

#[test]
fn torshammar_trinket_returns_to_its_owner_after_damage_is_healed() {
    use sorcery_engine::effects::HookKind;
    let mut state = realm("Valley");
    let bearer = minion(&mut state, "Apprentice Wizard", 0, 7);
    let slot = state.unit_index(bearer).unwrap();
    let card = card_by_name("Torshammar Trinket").unwrap();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        facing: 0, id, card, owner: 1, controller: 1, sq: 7,
        region: Region::Surface, carried_by: Some(bearer), tapped: false,
    });
    let printed = state.units[slot].card.def().defence.unwrap() as i16;
    assert_eq!(state.unit_defence(&state.units[slot]), printed + 1);
    state.units[slot].damage = printed;
    sorcery_engine::engine::check_state_based(&mut state);
    assert!(state.unit_index(bearer).is_some());
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &StaticScriptRegistry::build(), &mut trace).unwrap();
    assert!(state.artifacts.iter().all(|a| a.id != id));
    assert!(state.players[1].hand.contains(&card));
    assert!(!state.players[0].hand.contains(&card));
    assert_eq!(state.units[state.unit_index(bearer).unwrap()].damage, 0);
    assert!(trace.iter().any(|t| t.card == card && t.hook_kind == HookKind::AfterTurn));
    assert!(!trace.iter().any(|t| t.card == card && t.hook_kind == HookKind::EndOfTurn));
}

fn equip_for_randomness(state: &mut GameState, name: &str, bearer: u8) -> u16 {
    let avatar = *state.avatar_of(bearer).unwrap();
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        facing: 0, id, card: card_by_name(name).unwrap(),
        owner: bearer, controller: bearer, sq: avatar.sq, region: avatar.region,
        carried_by: Some(avatar.id), tapped: false,
    });
    id
}

#[test]
fn stacked_lucky_charms_roll_each_time_even_when_outcomes_repeat() {
    let mut state = depth_cast_realm("Raise Dead");
    equip_for_randomness(&mut state, "Lucky Charm", 0);
    equip_for_randomness(&mut state, "Lucky Charm", 0);
    let a = card_by_name("Drowned").unwrap();
    let b = card_by_name("Entombed").unwrap();
    for card in [a, b] {
        state.players[1].cemetery.push(card);
    }
    state.seed = 1;
    let mut expected = state.clone();
    let samples = [(); 3].map(|_| expected.next_rand() >> 31);
    assert_eq!(samples, [1, 0, 1]);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert_eq!(state.seed, expected.seed);
    assert_eq!(state.players[1].cemetery.len(), 2);
    let offered = expand_actions_without_hooks(&state, 0);
    assert_eq!(offered.len(), 2, "repeated outcomes must share a choice");
    apply(&mut state, offered[1]).unwrap();
    let dest = Action::RaiseMinion { dest: sorcery_engine::grid::Loc { sq: 3, region: Region::Surface } };
    apply(&mut state, dest).unwrap();
    assert_eq!(state.players[1].cemetery.len(), 1);
}

#[test]
fn kythera_newest_copy_controls_a_hidden_discard_then_end_turn_resumes() {
    kythera_newest_copy_controls_a_hidden_discard_then_end_turn_resumes_with_driver();
}

fn kythera_newest_copy_controls_a_hidden_discard_then_end_turn_resumes_with_driver() {
    let mut state = realm_with_driver("Lash");
    let jester = minion(&mut state, "Court Jester", 0, 6);
    let slot = state.unit_index(jester).unwrap();
    assert_eq!(state.units[slot].region, Region::Surface);
    let seat1 = state.unit_index(state.avatar_of(1).unwrap().id).unwrap();
    state.units[seat1].sq = 18;
    state.players[0].hand.push(card_by_name("Valley").unwrap());
    state.players[0].hand.push(card_by_name("Bone Spear").unwrap());
    let oldest = equip_for_randomness(&mut state, "Kythera Mechanism", 0);
    equip_for_randomness(&mut state, "Kythera Mechanism", 1);
    let old = state.realm.artifacts.iter_mut().find(|artifact| artifact.id == oldest).unwrap();
    old.carried_by = Some(state.players[0].avatar_unit_id);
    let turn = state.turn;
    apply(&mut state, Action::EndTurn).unwrap();
    assert_eq!(state.turn, turn, "the turn is suspended for the Kythera choice");
    assert_eq!(state.action_player(), 1);
    let offered = expand_actions_without_hooks(&state, 1);
    assert_eq!(offered.len(), 2, "offer one choice per kind, not per hidden card");
    let site = offered[0];
    apply_action_with::<false, _>(&mut state, 1, site, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    assert_eq!(state.players[0].hand.len(), 2);
    assert!(state.players[0].cemetery.contains(&card_by_name("Valley").unwrap()));
    assert_eq!(state.turn, turn + 1);
    assert!(!state.has_pending_response());
}

#[test]
fn black_cat_can_choose_lightning_bolts_random_hit_at_the_declared_location() {
    black_cat_can_choose_lightning_bolts_random_hit_at_the_declared_location_with_driver();
}

fn black_cat_can_choose_lightning_bolts_random_hit_at_the_declared_location_with_driver() {
    let mut state = depth_cast_realm_with_driver("Lightning Bolt");
    minion(&mut state, "Black Cat", 1, 17);
    let warded = minion(&mut state, "Field Laborers", 1, 3);
    let stealthed = minion(&mut state, "Field Laborers", 0, 3);
    let below = summon_token_at(&mut state, "Entombed", 1, 3, Region::Underground).unwrap();
    let wi = state.unit_index(warded).unwrap();
    let si = state.unit_index(stealthed).unwrap();
    state.units[wi].ward = true;
    state.units[si].stealth = true;
    let spell = Action::CastMagic {
        hand_idx: 0,
        caster_id: state.avatar_of(0).unwrap().id,
        target_sq: Some(3),
        target_unit: None,
    };
    assert!(cast_actions(&state).contains(&spell));
    let mut wrong = state.clone();
    let caster_id = wrong.avatar_of(0).unwrap().id;
    assert!(apply(&mut wrong, Action::CastMagic {
        hand_idx: 0, caster_id, target_sq: Some(3), target_unit: Some(warded),
    }).is_err());
    let seed = state.seed;
    apply(&mut state, spell).unwrap();
    assert_eq!(state.action_player(), 1);
    assert_eq!(state.seed, seed, "Black Cat chooses without a roll");
    assert_eq!(expand_actions_without_hooks(&state, 1), [
        Action::ChooseRandomOutcome { outcome: warded },
        Action::ChooseRandomOutcome { outcome: stealthed },
    ]);
    let registry = StaticScriptRegistry::build();
    let mut trace = Vec::new();
    assert!(apply_action_with::<false, _>(&mut state, 1, Action::ChooseRandomOutcome { outcome: below }, &registry, &mut trace).is_err());
    apply_action_with::<false, _>(&mut state, 1, Action::ChooseRandomOutcome { outcome: warded }, &registry, &mut trace).unwrap();
    assert!(!state.has_pending_response());
    let unit = state.units[state.unit_index(warded).unwrap()];
    assert!(!unit.ward);
    assert_eq!(unit.damage, 0);
}

#[test]
fn lightning_bolt_holds_its_card_through_random_redirect_and_prevention() {
    use sorcery_engine::engine::{DamagePrevention, DamageRedirect};
    let registry = StaticScriptRegistry::build();
    let mut state = depth_cast_realm_with_driver("Lightning Bolt");
    minion(&mut state, "Black Cat", 1, 17);
    let avatar = state.players[1].avatar_unit_id;
    let index = state.unit_index(avatar).unwrap();
    state.units[index].sq = 3;
    let bystander = minion(&mut state, "Field Laborers", 0, 3);
    let bruins = [4, 8].map(|sq| minion(&mut state, "Bruin", 1, sq));
    minion(&mut state, "Tragedy Worrywart", 1, 4);
    let guard = state.unit_index(bruins[0]).unwrap();
    state.units[guard].ward = true;
    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(3), target_unit: None,
    };
    let mut trace = Vec::new();
    apply_action_with::<false, _>(&mut state, 0, cast, &registry, &mut trace).unwrap();
    assert_eq!(expand_actions_without_hooks(&state, 1), [avatar, bystander].map(|outcome| Action::ChooseRandomOutcome { outcome }));
    let bolt = card_by_name("Lightning Bolt").unwrap();
    assert!(!state.players[0].cemetery.contains(&bolt));
    let picked = Action::ChooseRandomOutcome { outcome: avatar };
    apply_action_with::<false, _>(&mut state, 1, picked, &registry, &mut trace).unwrap();
    let redirects = bruins.map(|unit_id| Action::ChooseDamageRedirect {
        from: avatar, choice: Some(DamageRedirect::Printed { unit_id }),
    });
    assert_eq!(expand_actions_without_hooks(&state, 1), redirects);
    apply_action_with::<false, _>(&mut state, 1, redirects[0], &registry, &mut trace).unwrap();
    let defenses = [DamagePrevention::Ward, DamagePrevention::Immunity].map(|effect| {
        Action::ChooseDamagePrevention { unit_id: bruins[0], effect }
    });
    assert_eq!(expand_actions_without_hooks(&state, 1), defenses);
    assert!(!state.players[0].cemetery.contains(&bolt));
    apply_action_with::<false, _>(&mut state, 1, defenses[1], &registry, &mut trace).unwrap();
    assert!(state.units[guard].ward);
    assert_eq!(state.units[guard].damage, 0);
    assert_eq!(state.players[0].cemetery.as_slice(), &[bolt]);
    assert!(!state.has_pending_response());
}

#[test]
fn lightning_bolt_can_hit_a_non_anchor_part_of_a_giant() {
    use sorcery_engine::ecs::geometry::locations;
    let mut state = depth_cast_realm_with_driver("Lightning Bolt");
    let giant = minion(&mut state, "Mountain Giant", 1, 6);
    let index = state.unit_index(giant).unwrap();
    let anchor = state.units[index].sq;
    let avatar_squares = [state.avatar_of(0).unwrap().sq, state.avatar_of(1).unwrap().sq];
    let struck = locations(&state, &state.units[index]).map(|loc| loc.sq)
        .find(|sq| *sq != anchor && !avatar_squares.contains(sq))
        .expect("unoccupied non-anchor location");
    let cast = Action::CastMagic {
        hand_idx: 0, caster_id: state.players[0].avatar_unit_id,
        target_sq: Some(struck), target_unit: None,
    };
    apply(&mut state, cast).unwrap();
    assert_eq!(state.units[state.unit_index(giant).unwrap()].damage, 3);
    assert!(!state.has_pending_response());
}

#[test]
fn lightning_bolt_keeps_its_air_source_and_respects_magic_protection() {
    use sorcery_engine::cards::Keywords;

    for protected in [false, true] {
        let mut state = depth_cast_realm("Lightning Bolt");
        let caster = minion(&mut state, "Ignis Rex", 0, 2);
        let phoenix = minion(&mut state, "Askelon Phoenix", 1, 3);
        let caster_index = state.unit_index(caster).unwrap();
        state.units[caster_index].extra_keywords.0 |= Keywords::SPELLCASTER;
        let target_index = state.unit_index(phoenix).unwrap();
        if protected {
            let amulet = loose_artifact(&mut state, "Amulet of Niniane", 3);
            state.artifacts.iter_mut().find(|artifact| artifact.id == amulet).unwrap().carried_by = Some(phoenix);
            state.units[target_index].ward = true;
        }
        let spell = Action::CastMagic {
            hand_idx: 0,
            caster_id: caster,
            target_sq: Some(3),
            target_unit: None,
        };
        assert!(cast_actions(&state).contains(&spell));
        apply(&mut state, spell).unwrap();
        let target = &state.units[state.unit_index(phoenix).unwrap()];
        assert_eq!(target.damage, if protected { 0 } else { 3 });
        assert_eq!(state.unit_attack(target), 4);
        assert_eq!(target.ward, protected);
    }
}

#[test]
fn black_cat_heals_eight_times_and_fires_deathrite_only_on_the_ninth() {
    use sorcery_engine::effects::{EffectCtx, EffectOp, HookFn, HookKind, OpTarget, ScriptRegistry, deal_damage_to_unit_id};
    use sorcery_engine::engine::check_state_based_with;

    struct CatDeathrite;
    impl ScriptRegistry for CatDeathrite {
        fn deathrite(&self, card: sorcery_engine::cards::CardId) -> Option<HookFn> {
            (card.def().name == "Black Cat").then_some(|state: &mut GameState, ctx: &EffectCtx| {
                assert!(state.unit_index(ctx.source_unit.unwrap()).is_some());
                assert!(!state.players[1].cemetery.contains(&ctx.source_card));
            })
        }
    }

    let mut state = realm("Bone Spear");
    let cat = minion(&mut state, "Black Cat", 1, 3);
    let card = card_by_name("Black Cat").unwrap();
    let ctx = EffectCtx { source_card: card_by_name("Bone Spear").unwrap(), source_unit: None,
        controller: 0, sq: 3, region: Region::Surface, target_unit: Some(cat), target_sq: None };
    let mut trace = Vec::new();
    for life in 0..9 {
        if life % 2 == 0 {
            deal_damage_to_unit_id(&mut state, cat, 8);
        } else {
            sorcery_engine::ecs::execute_hook::<false>(&mut state, &ctx, &[EffectOp::KillUnit { target: OpTarget::ChosenUnit }], HookKind::Cast, &mut trace);
        }
        check_state_based_with::<true, _>(&mut state, &CatDeathrite, &mut trace);
        if life < 8 {
            let unit = state.units[state.unit_index(cat).expect("replacement keeps Black Cat in play")];
            assert_eq!(unit.damage, 0);
            assert!(!state.players[1].cemetery.contains(&card));
            assert!(trace.iter().all(|entry| entry.hook_kind != HookKind::Deathrite));
        }
    }
    assert!(state.unit_index(cat).is_none());
    assert!(state.players[1].cemetery.contains(&card));
    assert_eq!(trace.iter().filter(|entry| entry.hook_kind == HookKind::Deathrite).count(), 1);
}

#[test]
fn black_cat_retries_an_inhospitable_region_after_other_deathrites_finish() {
    use sorcery_engine::effects::{EffectCtx, HookFn, ScriptRegistry};
    use sorcery_engine::engine::check_state_based_with;

    struct DeathriteProbe;
    impl ScriptRegistry for DeathriteProbe {
        fn deathrite(&self, card: sorcery_engine::cards::CardId) -> Option<HookFn> {
            match card.def().name {
                "Field Laborers" => Some(|state: &mut GameState, ctx: &EffectCtx| {
                    assert!(state.units.iter().any(|unit| unit.card.def().name == "Black Cat"));
                    assert!(!state.players[ctx.controller as usize].cemetery.contains(&ctx.source_card));
                }),
                "Black Cat" => Some(|state: &mut GameState, _| {
                    assert!(state.players[1].cemetery.contains(&card_by_name("Field Laborers").unwrap()));
                }),
                _ => None,
            }
        }
    }

    let mut state = realm("Bone Spear");
    let cat = summon_token_at(&mut state, "Black Cat", 0, 3, Region::Underground).unwrap();
    let neighbor = summon_token_at(&mut state, "Field Laborers", 1, 3, Region::Underground).unwrap();
    check_state_based_with::<true, _>(&mut state, &DeathriteProbe, &mut Vec::new());
    assert!(state.unit_index(cat).is_none());
    assert!(state.unit_index(neighbor).is_none());
    assert!(state.players[0].cemetery.contains(&card_by_name("Black Cat").unwrap()));
}

#[test]
fn chained_deathrites_resolve_before_any_marked_minion_reaches_the_cemetery() {
    use sorcery_engine::effects::{EffectCtx, HookFn, HookKind, ScriptRegistry, deal_damage_to_unit_id};
    use sorcery_engine::engine::check_state_based_with;

    struct Chain;
    impl ScriptRegistry for Chain {
        fn deathrite(&self, card: sorcery_engine::cards::CardId) -> Option<HookFn> {
            match card.def().name {
                "Field Laborers" => Some(|state: &mut GameState, ctx: &EffectCtx| {
                    assert!(!state.players[1].cemetery.contains(&ctx.source_card));
                    let target = state.units.iter().find(|unit| unit.card.def().name == "Apprentice Wizard").unwrap().id;
                    deal_damage_to_unit_id(state, target, 8);
                }),
                "Apprentice Wizard" | "Bosk Troll" => Some(|state: &mut GameState, _| {
                    assert!(state.players.iter().all(|player| player.cemetery.is_empty()));
                }),
                _ => None,
            }
        }
    }

    let mut state = realm("Bone Spear");
    let active = minion(&mut state, "Bosk Troll", 0, 3);
    let non_active = minion(&mut state, "Field Laborers", 1, 3);
    let chained = minion(&mut state, "Apprentice Wizard", 0, 5);
    for target in [active, non_active] {
        deal_damage_to_unit_id(&mut state, target, 8);
    }
    let mut trace = Vec::new();
    check_state_based_with::<true, _>(&mut state, &Chain, &mut trace);
    let order: Vec<_> = trace.iter().filter(|hit| hit.hook_kind == HookKind::Deathrite)
        .map(|hit| hit.card.def().name).collect();
    assert_eq!(order, ["Field Laborers", "Apprentice Wizard", "Bosk Troll"]);
    assert!(state.unit_index(chained).is_none());
    assert_eq!(state.players[0].cemetery.len(), 2);
    assert_eq!(state.players[1].cemetery.len(), 1);
}

fn place_chains(state: &mut GameState, owner: u8, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        facing: 0, id, card: card_by_name("Chains of Prometheus").unwrap(),
        owner, controller: owner, sq, region: Region::Surface, carried_by: None, tapped: false,
    });
    id
}

#[test]
fn chains_resolves_a_tie_before_research_draws_its_second_spell() {
    let mut state = depth_cast_realm("Research");
    let _chains = place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    let second = minion(&mut state, "Bosk Troll", 0, 4);
    let weak = minion(&mut state, "Field Laborers", 0, 4);
    let spell = card_by_name("Bone Spear").unwrap();
    state.players[0].spellbook.push(spell);
    state.players[0].spellbook.push(spell);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert_eq!(state.players[0].spellbook.len(), 1);
    assert_eq!(state.action_player(), 0);
    let choices = expand_actions_without_hooks(&state, 0);
    assert_eq!(choices.len(), 2);
    assert!(state.units.iter().filter(|u| !u.is_avatar).all(|u| !u.tapped));
    for choice in choices {
        let mut branch = state.clone();
        apply(&mut branch, choice).unwrap();
        assert_eq!(branch.players[0].spellbook.len(), 0);
        assert!(!branch.has_pending_response());
        for id in [first, second] {
            assert!(branch.units[branch.unit_index(id).unwrap()].tapped);
        }
        assert!(!branch.units[branch.unit_index(weak).unwrap()].tapped);
        assert_eq!(branch.phase, Phase::Main);
    }
}

#[test]
fn chains_ties_on_an_opponents_draw_are_chosen_by_the_active_player() {
    let mut state = depth_cast_realm("Valley");
    place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    let second = minion(&mut state, "Bosk Troll", 0, 4);
    minion(&mut state, "Seelie Court", 1, 17);
    let spell = card_by_name("Bone Spear").unwrap();
    for player in 0..2 {
        state.players[player].spellbook.push(spell);
    }
    apply(&mut state, Action::EndTurn).unwrap();
    assert!(state.has_pending_response());
    assert_eq!(state.action_player(), 1, "the active player breaks the tie");
    assert!(expand_actions_without_hooks(&state, 0).is_empty());
    let action = expand_actions_without_hooks(&state, 1)[1];
    apply_action_with::<false, _>(&mut state, 1, action, &StaticScriptRegistry::build(), &mut Vec::new()).unwrap();
    assert!(!state.has_pending_response());
    assert!(!state.units[state.unit_index(first).unwrap()].tapped);
    assert!(state.units[state.unit_index(second).unwrap()].tapped);
    assert_eq!(state.phase, Phase::Start);
}

#[test]
fn chains_resolves_multiple_copies_and_rejects_illegal_choices() {
    let mut state = depth_cast_realm("Research");
    place_chains(&mut state, 1, 3);
    place_chains(&mut state, 0, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    let second = minion(&mut state, "Bosk Troll", 0, 4);
    let weak = minion(&mut state, "Field Laborers", 0, 4);
    let spell = card_by_name("Bone Spear").unwrap();
    state.players[0].spellbook.push(spell);
    state.players[0].spellbook.push(spell);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    let wrong = Action::ChooseUnit { unit_id: weak };
    assert!(apply(&mut state, wrong).is_err());
    assert!(apply_action_with::<false, _>(&mut state, 1, Action::ChooseUnit { unit_id: first }, &StaticScriptRegistry::build(), &mut Vec::new()).is_err());
    assert_eq!(state.players[0].spellbook.len(), 1);
    apply(&mut state, Action::ChooseUnit { unit_id: first }).unwrap();
    assert!(state.units[state.unit_index(first).unwrap()].tapped);
    assert!(state.units[state.unit_index(second).unwrap()].tapped);
    assert!(state.units[state.unit_index(weak).unwrap()].tapped);
    assert!(!state.has_pending_response());
}

#[test]
fn chains_resolves_before_a_second_draw_from_an_empty_deck() {
    let mut state = depth_cast_realm("Research");
    place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    minion(&mut state, "Bosk Troll", 0, 4);
    state.players[0].spellbook.push(card_by_name("Bone Spear").unwrap());
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert_ne!(state.phase, Phase::Over);
    assert!(state.has_pending_response());
    apply(&mut state, Action::ChooseUnit { unit_id: first }).unwrap();
    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.winner, Some(1));
    assert!(state.decked_out);
}

#[test]
fn chains_choice_resumes_the_remaining_effect_operations() {
    use sorcery_engine::effects::{EffectCtx, EffectOp, HookKind, Who};
    let mut state = depth_cast_realm("Research");
    place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    minion(&mut state, "Bosk Troll", 0, 4);
    state.players[0].spellbook.push(card_by_name("Bone Spear").unwrap());
    let before = state.available_mana(0);
    let ctx = EffectCtx { source_card: card_by_name("Research").unwrap(), source_unit: None, controller: 0, sq: 2, region: Region::Surface, target_unit: None, target_sq: None };
    sorcery_engine::ecs::execute_hook::<false>(&mut state, &ctx, &[EffectOp::DrawSpellbook { count: 1, who: Who::Controller }, EffectOp::GainMana { amount: 2, who: Who::Controller }], HookKind::Cast, &mut Vec::new());
    assert_eq!(state.available_mana(0), before);
    apply(&mut state, Action::ChooseUnit { unit_id: first }).unwrap();
    assert_eq!(state.available_mana(0), before + 2);
}

#[test]
fn common_sense_searches_and_reveals_without_triggering_a_draw() {
    common_sense_searches_without_drawing();
}

fn common_sense_searches_without_drawing() {
    let mut state = depth_cast_realm_with_driver("Common Sense");
    place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    minion(&mut state, "Bosk Troll", 0, 4);
    let ordinary = card_by_name("Bone Spear").unwrap();
    let rare = card_by_name("Yog-Sothoth").unwrap();
    state.players[0].spellbook.push(ordinary);
    state.players[0].spellbook.push(rare);
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert!(state.has_pending_response());
    assert!(!state.units[state.unit_index(first).unwrap()].tapped);
    let opponent = |s: &GameState| sorcery_engine::ecs::observation::observe(
        s, 1.try_into().unwrap(), &StaticScriptRegistry::build(),
    );
    let mut reordered = state.clone();
    reordered.players[0].spellbook.reverse();
    assert_eq!(opponent(&state), opponent(&reordered));
    assert!(opponent(&state).visible_choices.is_empty());
    let mana = state.available_mana(0);
    assert!(apply(&mut state, Action::ChooseCard { card: Some(rare) }).is_err());
    assert_eq!(state.available_mana(0), mana);
    assert!(state.has_pending_response());
    let options = expand_actions_without_hooks(&state, 0);
    assert_eq!(options.len(), 2);
    for option in options {
        let mut outcome = state.clone();
        apply(&mut outcome, option).unwrap();
        let settled = opponent(&outcome);
        assert!(apply(&mut outcome, option).is_err());
        assert_eq!(opponent(&outcome), settled);
        assert_eq!(outcome.available_mana(0), mana);
        assert!(!outcome.has_pending_response());
        assert!(!outcome.units[outcome.unit_index(first).unwrap()].tapped);
        let observation = sorcery_engine::ecs::observation::observe(
            &outcome, 1.try_into().unwrap(), &StaticScriptRegistry::build(),
        );
        match option {
            Action::ChooseCard { card: Some(card) } => {
                assert_eq!(card, ordinary);
                assert!(outcome.players[0].hand.contains(&ordinary));
                assert_eq!(outcome.players[0].spellbook.len(), 1);
                assert_eq!(observation.players[0].revealed_hand, [ordinary]);
            }
            Action::ChooseCard { card: None } => {
                assert!(!outcome.players[0].hand.contains(&ordinary));
                assert_eq!(outcome.players[0].spellbook.len(), 2);
                assert!(observation.players[0].revealed_hand.is_empty());
            }
            _ => panic!("unexpected search action"),
        }
    }
}

#[test]
fn common_sense_without_ordinary_cards_shuffles_and_finishes() {
    common_sense_without_ordinary_cards_shuffles_and_finishes_with_driver();
}

fn common_sense_without_ordinary_cards_shuffles_and_finishes_with_driver() {
    let mut state = depth_cast_realm_with_driver("Common Sense");
    place_chains(&mut state, 1, 3);
    let target = minion(&mut state, "Bosk Troll", 0, 2);
    state.players[0].spellbook.push(card_by_name("Yog-Sothoth").unwrap());
    state.players[0].spellbook.push(card_by_name("The Apex of Babel").unwrap());
    let seed = state.seed;
    let cast = cast_actions(&state)[0];
    apply(&mut state, cast).unwrap();
    assert!(!state.has_pending_response());
    assert!(!state.units[state.unit_index(target).unwrap()].tapped);
    assert_eq!(state.players[0].spellbook.len(), 2);
    assert_ne!(state.seed, seed);
}

#[test]
fn common_sense_trace_records_the_revealed_card() {
    use sorcery_engine::effects::HookKind;
    let mut state = depth_cast_realm("Common Sense");
    let ordinary = card_by_name("Bone Spear").unwrap();
    state.players[0].spellbook.push(ordinary);
    let cast = cast_actions(&state)[0];
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &StaticScriptRegistry::build(), &mut trace).unwrap();
    let choice = Action::ChooseCard { card: Some(ordinary) };
    apply_action_with::<true, _>(&mut state, 0, choice, &StaticScriptRegistry::build(), &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card == ordinary && matches!(hit.hook_kind, HookKind::SearchReveal { .. })));
}

#[test]
fn chains_trigger_is_traced_when_apprentice_wizard_draws() {
    use sorcery_engine::effects::HookKind;
    let mut state = depth_cast_realm("Apprentice Wizard");
    place_chains(&mut state, 1, 3);
    minion(&mut state, "Bosk Troll", 0, 2);
    state.players[0].spellbook.push(card_by_name("Bone Spear").unwrap());
    let cast = expand_actions_without_hooks(&state, 0).into_iter().find(|action| matches!(action, Action::CastMinion { .. })).unwrap();
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, cast, &StaticScriptRegistry::build(), &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card.def().name == "Chains of Prometheus" && hit.hook_kind == HookKind::DrawTrigger));
}

#[test]
fn chains_triggers_on_atlas_draw_and_uses_effective_power() {
    use sorcery_engine::engine::DeckChoice;
    let mut state = depth_cast_realm("Valley");
    place_chains(&mut state, 1, 3);
    let first = minion(&mut state, "Bosk Troll", 0, 2);
    let boosted = minion(&mut state, "Field Laborers", 0, 4);
    let boosted_index = state.unit_index(boosted).unwrap();
    state.units[boosted_index].power_mod = 10;
    state.players[0].atlas.push(card_by_name("Valley").unwrap());
    state.phase = Phase::Start;
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, Action::DrawChoice { deck: DeckChoice::Atlas }, &StaticScriptRegistry::build(), &mut trace).unwrap();
    assert!(state.units[state.unit_index(boosted).unwrap()].tapped);
    assert!(!state.units[state.unit_index(first).unwrap()].tapped);
    assert!(trace.iter().any(|hit| hit.card.def().name == "Chains of Prometheus" && hit.hook_kind == sorcery_engine::effects::HookKind::DrawTrigger));
}

#[test]
fn chains_trigger_is_traced_when_sorcerer_draws() {
    use sorcery_engine::effects::HookKind;
    let mut state = depth_cast_realm("Valley");
    place_chains(&mut state, 1, 3);
    minion(&mut state, "Bosk Troll", 0, 2);
    let avatar = state.players[0].avatar_unit_id;
    let avatar_index = state.unit_index(avatar).unwrap();
    state.units[avatar_index].card = card_by_name("Sorcerer").unwrap();
    state.players[0].spellbook.push(card_by_name("Bone Spear").unwrap());
    let action = Action::ActivateAbility {
        source_id: avatar,
        ability: Activation::Printed { slot: 0, target_sq: None, target_unit: None },
    };
    assert!(expand_actions_with(&state, 0, &StaticScriptRegistry::build()).contains(&action));
    let mut trace = Vec::new();
    apply_action_with::<true, _>(&mut state, 0, action, &StaticScriptRegistry::build(), &mut trace).unwrap();
    assert!(trace.iter().any(|hit| hit.card.def().name == "Chains of Prometheus" && hit.hook_kind == HookKind::DrawTrigger));
}

#[test]
fn holy_nova_hits_an_oversized_enemy_at_each_affected_location() {
    let mut state = realm_with_driver("Holy Nova");
    state.sites[5].as_mut().unwrap().ward = true;
    let giant = minion(&mut state, "Mountain Giant", 1, 6);
    let cast = cast_actions(&state)
        .into_iter()
        .find(|action| matches!(action, Action::CastMagic { target_sq: Some(5), .. }))
        .unwrap();
    apply(&mut state, cast).unwrap();
    assert!(!state.sites[5].unwrap().ward);
    // The portion at 6 is adjacent and the portion at 11 is diagonal.
    assert_eq!(state.units[state.unit_index(giant).unwrap()].damage, 3);
}

#[test]
fn windblast_removes_disables_only_when_the_minion_leaves_permafrost() {
    let mut state = wind_realm("Windblast");
    let mut ids = Vec::new();
    for sq in [2, 4] {
        state.sites[sq] = Some(Site::played(card_by_name("Permafrost").unwrap(), 0, sq as u8));
        let id = minion(&mut state, "Field Laborers", 0, sq as u8);
        let index = state.unit_index(id).unwrap();
        state.units[index].disabled = true;
        ids.push(id);
    }
    let cast = Action::CastSpell {
        source: CastSource::Hand(0),
        caster_id: state.players[0].avatar_unit_id,
        target: CastTarget::Movement(MovementTarget::Direction(sorcery_engine::engine::CardinalDirection::East)),
    };
    apply(&mut state, cast).unwrap();
    let moved = &state.units[state.unit_index(ids[0]).unwrap()];
    let stayed = &state.units[state.unit_index(ids[1]).unwrap()];
    assert_eq!((moved.sq, moved.disabled), (3, false));
    assert_eq!((stayed.sq, stayed.disabled), (4, true));
}

#[test]
fn random_control_tracks_suppression_and_the_current_bearer() {
    let mut s = depth_cast_realm_with_driver("Lightning Bolt");
    let cat = minion(&mut s, "Black Cat", 1, 17);
    minion(&mut s, "Field Laborers", 1, 3);
    minion(&mut s, "Field Laborers", 0, 3);
    let check = |s: &GameState, expected| {
        let mut branch = s.clone();
        let caster_id = branch.avatar_of(0).unwrap().id;
        apply(&mut branch, Action::CastMagic {
            hand_idx: 0, caster_id, target_sq: Some(3), target_unit: None,
        }).unwrap();
        assert_eq!(branch.has_pending_response().then(|| branch.action_player()), expected);
        if expected.is_some() { assert_eq!(branch.seed, s.seed); }
    };
    check(&s, Some(1));
    let i = s.unit_index(cat).unwrap();
    s.units[i].silenced = true;
    check(&s, None);
    s.units[i].silenced = false;
    equip_for_randomness(&mut s, "Kythera Mechanism", 0);
    check(&s, Some(0));
    let bearer = *s.avatar_of(1).unwrap();
    let machine = s.artifacts.last_mut().unwrap();
    machine.carried_by = Some(bearer.id);
    machine.sq = bearer.sq;
    check(&s, Some(1));
}

#[test]
fn earlier_prevention_spends_no_life_and_suppression_bypasses_lives() {
    use sorcery_engine::effects::deal_damage_to_unit_id;
    use sorcery_engine::engine::check_state_based;
    let mut s = realm("Bone Spear");
    let cat = minion(&mut s, "Black Cat", 1, 3);
    equip_for_randomness(&mut s, "Gilded Aegis", 1);
    let aegis = s.artifacts.last_mut().unwrap();
    aegis.sq = 3;
    aegis.carried_by = Some(cat);
    for spent in [0, 1] {
        deal_damage_to_unit_id(&mut s, cat, 8);
        check_state_based(&mut s);
        let survivor = s.units[s.unit_index(cat).unwrap()];
        assert_eq!((survivor.lives_spent(), survivor.damage), (spent, 0));
    }
    let index = s.unit_index(cat).unwrap();
    let mut disabled = s.clone();
    disabled.units[index].disabled = true;
    deal_damage_to_unit_id(&mut disabled, cat, 8);
    check_state_based(&mut disabled);
    assert!(disabled.unit_index(cat).is_none());
    s.units[index].silenced = true;
    check_state_based(&mut s);
    s.units[index].silenced = false;
    assert_eq!(s.units[index].lives_spent(), 1);
    s.units[index].silenced = true;
    deal_damage_to_unit_id(&mut s, cat, 8);
    check_state_based(&mut s);
    assert!(s.unit_index(cat).is_none());
    let fresh = minion(&mut s, "Black Cat", 1, 3);
    assert_ne!(fresh, cat);
    assert_eq!(s.units[s.unit_index(fresh).unwrap()].lives_spent(), 0);
}

#[test]
fn collection_site_cast_spends_life_only_on_the_spell_and_mana_on_access() {
    let mut s = collection_site_realm("Molten Maar", "Hellhounds");
    let caster_id = s.players[0].avatar_unit_id;
    for sq in [7, 8] {
        s.sites[sq] = Some(Site::played(card_by_name("Active Volcano").unwrap(), 0, sq as u8));
    }
    s.players[0].hand.push(card_by_name("Blood Mana").unwrap());
    s.sites[12] = Some(Site::played(card_by_name("Bureau of Occult Control").unwrap(), 1, 12));
    s.gain_mana(0, 10);
    apply(&mut s, Action::CastMagic {
        caster_id, hand_idx: 1, target_sq: None, target_unit: None,
    }).unwrap();
    apply(&mut s, Action::AvatarPlaySite { hand_idx: 0, sq: 3 }).unwrap();
    let mana = s.available_mana(0);
    let life = s.avatar_of(0).unwrap().life;
    let hounds = card_by_name("Hellhounds").unwrap();
    let cast = Action::CastSpell {
        source: CastSource::Collection(hounds), caster_id,
        target: CastTarget::minion(Loc { sq: 3, region: Region::Surface }),
    };
    apply(&mut s, cast).unwrap();
    assert_eq!(s.available_mana(0), mana - 2);
    assert_eq!(s.avatar_of(0).unwrap().life, life - 3);
    assert!(s.players[0].collection.is_empty());
}

#[test]
fn edge_of_the_world_protects_its_last_void_from_hand_and_atlas_plays() {
    let mut state = realm("Valley");
    let edge = card_by_name("Edge of the World").unwrap();
    state.sites[8] = Some(Site::played(edge, 1, 8));
    state.sites[3] = None;
    state.sites[4] = None; // diagonal, so it cannot sustain Edge
    let hand = Action::AvatarPlaySite { hand_idx: 0, sq: 3 };
    assert!(!expand_actions_without_hooks(&state, 0).contains(&hand));
    assert!(apply(&mut state, hand).is_err());
    assert!(state.sites[3].is_none());
    assert_eq!(state.players[0].hand, [card_by_name("Valley").unwrap()]);
    assert!(!state.avatar_of(0).unwrap().tapped);

    let mut atlas = state.clone();
    let avatar = atlas.unit_index(atlas.players[0].avatar_unit_id).unwrap();
    atlas.units[avatar].card = card_by_name("Pathfinder").unwrap();
    let top = card_by_name("Pond").unwrap();
    atlas.players[0].atlas.push(top);
    let play = Action::AvatarPlayAtlasSite { sq: 3 };
    assert!(!expand_actions_without_hooks(&atlas, 0).contains(&play));
    assert!(apply(&mut atlas, play).is_err());
    assert_eq!(atlas.players[0].atlas.as_slice(), &[top]);
    atlas.sites[9] = None;
    assert!(expand_actions_without_hooks(&atlas, 0).contains(&play));
    apply(&mut atlas, play).unwrap();
    assert_eq!(atlas.sites[3].unwrap().card, top);
    assert_eq!(atlas.sites[8].unwrap().card, edge);

    state.players[0].hand[0] = card_by_name("The Void").unwrap();
    assert!(expand_actions_without_hooks(&state, 0).contains(&hand));
    apply(&mut state, hand).unwrap();
    assert_ne!(state.terrain_masks().void_overlap & (1 << 3), 0);
    assert_eq!(state.sites[8].unwrap().card, edge);
}

#[test]
fn edge_of_the_world_can_be_surrounded_while_silenced_and_then_destroys_itself() {
    let mut state = wind_realm("Acid Rain");
    let edge = card_by_name("Edge of the World").unwrap();
    state.sites[7] = Some(Site::played(edge, 1, 7));
    state.sites[6] = None;
    let valley = card_by_name("Valley").unwrap();
    state.players[0].hand.extend([valley, card_by_name("Dispel").unwrap()]);
    apply(&mut state, Action::CastAura { hand_idx: 0, anchor_sq: 2 }).unwrap();
    assert!(state.site_is_silenced(7));
    let play = Action::AvatarPlaySite { hand_idx: 0, sq: 6 };
    assert!(expand_actions_without_hooks(&state, 0).contains(&play));
    apply(&mut state, play).unwrap();
    assert_eq!(state.sites[7].unwrap().card, edge);
    let caster_id = state.players[0].avatar_unit_id;
    apply(&mut state, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(2), target_unit: None }).unwrap();
    assert!(!state.site_is_silenced(7));
    assert!(state.sites[7].unwrap().is_rubble);
    assert_eq!(state.sites[6].unwrap().card, valley);
    assert_eq!(state.players[1].cemetery.as_slice(), &[edge]);
}

#[test]
fn dispel_spares_only_the_globe_that_keeps_edge_of_the_world_beside_void() {
    for local_void in [false, true] {
        let mut state = realm("Dispel");
        let edge = card_by_name("Edge of the World").unwrap();
        let globe = card_by_name("Magellan Globe").unwrap();
        state.sites[0] = Some(Site::played(edge, 1, 0));
        state.sites[4] = None;
        if local_void {
            state.sites[1] = None;
        }
        let first = loose_artifact(&mut state, "Magellan Globe", 2);
        let second = loose_artifact(&mut state, "Magellan Globe", 2);
        let whip = loose_artifact(&mut state, "Bull Whip", 2);
        let caster_id = state.players[0].avatar_unit_id;
        assert!(state.edges_connected());
        apply(&mut state, Action::CastMagic { hand_idx: 0, caster_id, target_sq: Some(2), target_unit: None }).unwrap();
        assert_eq!(state.edges_connected(), !local_void);
        assert_eq!(state.artifacts.len(), usize::from(!local_void));
        assert!(state.artifacts.iter().all(|a| [first, second].contains(&a.id) && a.id != whip));
        assert_eq!(state.players[0].cemetery.iter().filter(|&&c| c == globe).count(), if local_void { 2 } else { 1 });
        assert!(state.players[0].cemetery.contains(&card_by_name("Bull Whip").unwrap()));
        assert_eq!(state.sites[0].unwrap().card, edge);
        assert!(state.players[1].cemetery.is_empty());
    }
}
