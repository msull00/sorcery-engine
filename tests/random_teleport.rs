use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::card_by_name;
use sorcery_engine::ecs::observation::{RandomSelection, observe_for_policy};
use sorcery_engine::effects::{HookKind, summon_token_at};
use sorcery_engine::engine::{
    Action, DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
};
use sorcery_engine::grid::{Loc, NUM_SQUARES, Region};
use sorcery_engine::state::{GameFormat, GameState, Phase, Site, Unit};
use sorcery_engine::StaticScriptRegistry;

const HAUNTS: [&str; 2] = ["Headless Haunt", "Hauntless Head"];

fn realm(haunt: &str) -> (GameState, u16) {
    let deck = || DeckSpec {
        avatar: card_by_name("Avatar of Air").unwrap(),
        spellbook: vec![],
        atlas: vec![],
        collection: vec![],
    };
    let mut state = create_game_in_format(
        [deck(), deck()],
        17,
        0,
        GameFormat::Constructed,
    );
    state.phase = Phase::Main;
    state.turn = 3;
    for sq in [0, 3, 4, 6, 7, 11, 19] {
        state.sites[sq] = Some(Site::played(card_by_name("Valley").unwrap(), 1, sq as u8));
    }
    let id = summon_token_at(&mut state, haunt, 1, 6, Region::Surface).unwrap();
    (state, id)
}

fn unit(state: &GameState, id: u16) -> &Unit {
    &state.units[state.unit_index(id).unwrap()]
}

#[test]
fn haunt_rolls_once_for_any_square_and_teleports_to_its_top() {
    let registry = StaticScriptRegistry::build();
    for name in HAUNTS {
        let (mut state, haunt) = realm(name);
        let mut reference = state.clone();
        let sq = ((u64::from(reference.next_rand()) * NUM_SQUARES as u64) >> 32) as u8;
        assert_ne!(sq, 6, "fixture exercises an actual teleport");
        let region = if state.sites[usize::from(sq)].is_some() {
            Region::Surface
        } else {
            Region::Void
        };
        let mut trace = vec![];
        apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace)
            .unwrap();
        assert_eq!(state.seed, reference.seed);
        assert_eq!(
            (unit(&state, haunt).sq, unit(&state, haunt).region),
            (sq, region)
        );
        assert_eq!(
            trace
                .iter()
                .filter(|hit| matches!(hit.hook_kind, HookKind::Teleport {
            mover, to
        } if mover == haunt && to == Loc { sq, region }))
                .count(),
            1
        );
        assert!(
            expand_actions_with(&state, 1, &registry).contains(&Action::DrawChoice {
                deck: DeckChoice::Atlas,
            })
        );
    }
}

#[test]
fn haunt_random_override_exposes_all_squares_and_an_illegal_destination_fails() {
    let registry = StaticScriptRegistry::build();
    for name in HAUNTS {
        let (mut state, haunt) = realm(name);
        state.sites[7] = Some(Site::played(card_by_name("Gnome Hollows").unwrap(), 0, 7));
        let index = state.unit_index(haunt).unwrap();
        state.units[index].power_mod = 3;
        summon_token_at(&mut state, "Black Cat", 0, 3, Region::Surface).unwrap();
        let seed = state.seed;
        let mut trace = vec![];
        apply_action_with::<true, _>(&mut state, 0, Action::EndTurn, &registry, &mut trace)
            .unwrap();
        let view = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
        let options = view.random.unwrap().options;
        assert_eq!(options.len(), NUM_SQUARES);
        assert_eq!(options[18].selection, RandomSelection::Square { sq: 18 });
        assert!(expand_actions_with(&state, 1, &registry).is_empty());
        let choose = |outcome| Action::ChooseRandomOutcome { outcome };
        assert!(
            apply_action_with::<true, _>(&mut state, 1, choose(18), &registry, &mut trace)
                .is_err()
        );
        assert!(
            apply_action_with::<true, _>(&mut state, 0, choose(20), &registry, &mut trace)
                .is_err()
        );

        let mut void_branch = state.clone();
        apply_action_with::<true, _>(&mut void_branch, 0, choose(18), &registry, &mut trace)
            .unwrap();
        assert_eq!(
            (
                unit(&void_branch, haunt).sq,
                unit(&void_branch, haunt).region
            ),
            (18, Region::Void)
        );
        assert_eq!(void_branch.seed, seed);

        let mut blocked_trace = vec![];
        apply_action_with::<true, _>(&mut state, 0, choose(7), &registry, &mut blocked_trace)
            .unwrap();
        assert_eq!(
            (unit(&state, haunt).sq, unit(&state, haunt).region),
            (6, Region::Surface)
        );
        assert_eq!(state.seed, seed);
        assert!(
            !blocked_trace
                .iter()
                .any(|hit| matches!(hit.hook_kind, HookKind::Teleport { .. }))
        );
        assert!(
            expand_actions_with(&state, 1, &registry).contains(&Action::DrawChoice {
                deck: DeckChoice::Spellbook,
            })
        );
    }
}

#[test]
fn haunt_arrival_deathrites_finish_before_the_next_start_trigger_and_draw() {
    use sorcery_engine::cards::CardId;
    use sorcery_engine::effects::{
        EffectCtx, HookFn, ScriptRegistry, SiteMovementHook, deal_damage_to_unit_id,
    };

    fn kill_bystanders(
        state: &mut GameState,
        site: Site,
        _: u16,
        from: Option<Loc>,
        to: Loc,
        _: bool,
    ) {
        if from.is_some() && to.sq == site.sq {
            let bystanders: Vec<_> = state
                .units
                .iter()
                .filter(|unit| unit.card.def().name == "Apprentice Wizard")
                .map(|unit| unit.id)
                .collect();
            for id in bystanders {
                deal_damage_to_unit_id(state, id, 4);
            }
        }
    }

    struct Registry;
    impl ScriptRegistry for Registry {
        fn site_movement(&self, card: CardId) -> Option<SiteMovementHook> {
            (card.def().name == "Briar Patch").then_some(kill_bystanders)
        }

        fn deathrite(&self, card: CardId) -> Option<HookFn> {
            fn noop(_: &mut GameState, _: &EffectCtx) {}
            (card.def().name == "Apprentice Wizard").then_some(noop)
        }

        fn start_of_turn(&self, card: CardId) -> Option<HookFn> {
            fn add_spell(state: &mut GameState, ctx: &EffectCtx) {
                state.players[usize::from(ctx.controller)]
                    .hand
                    .push(card_by_name("Lash").unwrap());
            }
            (card.def().name == "Bosk Troll").then_some(add_spell)
        }
    }

    let (mut state, haunt) = realm("Headless Haunt");
    state.sites[7] = Some(Site::played(card_by_name("Briar Patch").unwrap(), 0, 7));
    summon_token_at(&mut state, "Black Cat", 0, 3, Region::Surface).unwrap();
    let later = summon_token_at(&mut state, "Bosk Troll", 1, 19, Region::Surface).unwrap();
    let soldiers = [0, 4].map(|sq| {
        summon_token_at(&mut state, "Apprentice Wizard", 0, sq, Region::Surface).unwrap()
    });
    let act = |state: &mut GameState, player, action| {
        apply_action_with::<false, _>(state, player, action, &Registry, &mut vec![]).unwrap();
    };
    act(&mut state, 0, Action::EndTurn);
    act(&mut state, 1, Action::OrderStartTrigger { unit_id: haunt });
    act(&mut state, 0, Action::ChooseRandomOutcome { outcome: 7 });
    assert_eq!(unit(&state, haunt).sq, 7);
    assert!(state.players[1].hand.is_empty());
    assert_eq!(
        expand_actions_with(&state, 0, &Registry),
        soldiers.map(|unit_id| Action::OrderDeathrite { unit_id })
    );
    assert!(expand_actions_with(&state, 1, &Registry).is_empty());
    act(
        &mut state,
        0,
        Action::OrderDeathrite {
            unit_id: soldiers[1],
        },
    );
    assert_eq!(
        state.players[0].cemetery.as_slice(),
        [card_by_name("Apprentice Wizard").unwrap(); 2]
    );
    assert_eq!(state.players[1].hand, [card_by_name("Lash").unwrap()]);
    assert!(state.unit_index(later).is_some());
    assert_eq!(state.phase, Phase::Start);
    assert!(
        expand_actions_with(&state, 1, &Registry).contains(&Action::DrawChoice {
            deck: DeckChoice::Atlas,
        })
    );
}

#[test]
fn boggart_puts_each_random_mutation_in_play_and_expires_it_at_turn_end() {
    use sorcery_engine::cards::Keywords;
    use sorcery_engine::engine::CardinalDirection;
    use sorcery_engine::state::Mutation;

    let registry = StaticScriptRegistry::build();
    let mutations = [
        Mutation::Airborne,
        Mutation::Ranged,
        Mutation::Lethal,
        Mutation::Power,
    ];
    let (mut state, boggart) = realm("Ribble Boggart");
    // An avatar with no site under it must play one there before anything else.
    let home = state.avatar_of(1).unwrap().sq;
    state.sites[usize::from(home)] = Some(Site::played(card_by_name("Valley").unwrap(), 1, home));
    summon_token_at(&mut state, "Black Cat", 0, 3, Region::Surface).unwrap();
    state.players[1].atlas.push(card_by_name("Valley").unwrap());
    let act = |state: &mut GameState, seat, action| {
        apply_action_with::<false, _>(state, seat, action, &registry, &mut vec![]).unwrap();
    };
    act(&mut state, 0, Action::EndTurn);
    let view = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
    assert_eq!(
        view.random
            .unwrap()
            .options
            .iter()
            .map(|option| option.selection)
            .collect::<Vec<_>>(),
        mutations.map(|mutation| RandomSelection::Mutation { mutation })
    );
    let shoot = Action::ShootRanged {
        unit_id: boggart,
        direction: CardinalDirection::West,
    };
    for (outcome, mutation) in mutations.into_iter().enumerate() {
        let mut branch = state.clone();
        act(
            &mut branch,
            0,
            Action::ChooseRandomOutcome {
                outcome: outcome as u16,
            },
        );
        let source = unit(&branch, boggart);
        let keywords = branch.unit_keywords(source);
        assert_eq!(source.mutation, Some(mutation));
        assert_eq!(
            keywords.has(Keywords::AIRBORNE),
            mutation == Mutation::Airborne
        );
        assert_eq!(keywords.has(Keywords::LETHAL), mutation == Mutation::Lethal);
        assert_eq!(
            branch.unit_attack(source),
            if mutation == Mutation::Power { 6 } else { 3 }
        );
        act(
            &mut branch,
            1,
            Action::DrawChoice {
                deck: DeckChoice::Atlas,
            },
        );
        assert_eq!(
            expand_actions_with(&branch, 1, &registry).contains(&shoot),
            mutation == Mutation::Ranged
        );
        act(&mut branch, 1, Action::EndTurn);
        let source = unit(&branch, boggart);
        assert_eq!(source.mutation, None);
        assert_eq!(branch.unit_attack(source), 3);
    }
}
