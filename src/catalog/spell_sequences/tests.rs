use super::*;
use crate::generated_rule_permissions::sequence::Striker;

fn card(name: &str) -> CardId {
    crate::cards::card_by_name(name).unwrap()
}

fn fixture() -> (GameState, Run) {
    use crate::engine::{DeckSpec, create_game_in_format};
    use crate::state::{GameFormat, Site};

    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(), deck()], 7, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    for (sq, site) in state.sites.iter_mut().enumerate().take(3) {
        *site = Some(Site::played(card("Valley"), 0, sq as u8));
    }
    let id = state.players[0].avatar_unit_id;
    let slot = state.unit_index(id).unwrap();
    state.units[slot].sq = 0;
    let ctx = EffectCtx {
        source_unit: Some(id),
        source_card: card("Tactical Move"),
        controller: 0,
        sq: 0,
        region: Region::Surface,
        target_unit: None,
        target_sq: None,
    };
    let kind = ctx.source_card.sequence().unwrap();

    let enemy = state.unit_index(state.players[1].avatar_unit_id).unwrap();
    state.units[enemy].sq = 1;
    (state, new_run(ctx, kind, None, 0, false))
}

fn execute(state: &mut GameState, run: &mut Run, ops: &[Op]) -> Flow {
    step_ops::<false, _>(state, run, &crate::effects::NoopRegistry, &mut vec![], ops)
}

#[test]
fn one_step_without_strikes_finishes_without_a_path_or_another_actor() {
    let (mut state, mut run) = fixture();
    let id = state.players[0].avatar_unit_id;
    let slot = state.unit_index(id).unwrap();
    let next = |s: &mut GameState, r: &mut Run| {
        step_ops::<false, _>(
            s,
            r,
            &crate::effects::NoopRegistry,
            &mut vec![],
            &[
                Op::ChooseWalker(Actors::One),
                Op::StartPath(Strikes::NoStrikes),
                Op::OfferStep(1),
                Op::TakeStep,
                Op::RecordArrival(Strikes::NoStrikes),
                Op::FinishPath(Actors::One, Strikes::NoStrikes),
            ],
        )
    };
    assert!(matches!(next(&mut state, &mut run), Flow::Ask(Ask::Unit)));
    run.answer = Some(Action::ChooseUnit { unit_id: id });
    assert!(matches!(next(&mut state, &mut run), Flow::Again));
    assert!(matches!(next(&mut state, &mut run), Flow::Ask(Ask::Loc)));
    let dest = Loc { sq: 1, region: Region::Surface };
    assert!(run.locs.contains(&dest));
    run.answer = Some(Action::ChooseDestination { dest });
    assert!(matches!(next(&mut state, &mut run), Flow::Step { own: true, .. }));
    state.units[slot].sq = 1;
    run.arrived.push(id);
    assert!(matches!(next(&mut state, &mut run), Flow::Again));
    assert!(matches!(next(&mut state, &mut run), Flow::Again));
    assert!(matches!(next(&mut state, &mut run), Flow::Done));
    assert_eq!(run.taken, 1);
    assert_eq!(run.path.capacity(), 0);
}

#[test]
fn path_strikes_require_a_completed_step_and_follow_the_declared_audience() {
    let (mut state, mut run) = fixture();
    let actor = state.players[0].avatar_unit_id;
    let enemy = state.players[1].avatar_unit_id;
    run.ally = actor;
    run.path.push(Loc { sq: 1, region: Region::Surface });
    let finish = |state: &mut GameState, mut run: Run, who| {
        execute(state, &mut run, &[Op::FinishPath(Actors::One, Strikes::AlongPath(who))])
    };
    assert!(matches!(finish(&mut state, run.clone(), Audience::Enemies), Flow::Done));
    run.taken = 1;
    assert!(matches!(finish(&mut state, run.clone(), Audience::Allies), Flow::Done));
    assert!(matches!(finish(&mut state, run, Audience::Enemies),
        Flow::Strike { striker, target } if (striker, target) == (actor, enemy)));
}

#[test]
fn untargeted_relative_selection_and_strike_guard_are_independent() {
    let (mut state, mut run) = fixture();
    let actor = state.players[0].avatar_unit_id;
    let enemy = state.players[1].avatar_unit_id;
    let index = state.unit_index(enemy).unwrap();
    state.units[index].ward = true;
    let ops = [
        Op::ChooseAlly(Actor::AnyAlly),
        Op::ChooseRelative(Relation::AdjacentEnemy, Ward::Untargeted),
        Op::Strike(StrikeGuard::Together, Striker::AllyActor),
    ];
    // A copy without its original caster keeps the resolving player and bound actor.
    run.copied = true;
    run.ctx.source_unit = None;
    run.owner = 1;
    assert!(matches!(execute(&mut state, &mut run, &ops), Flow::Ask(Ask::Unit)));
    assert_eq!(run.units, [actor]);
    run.answer = Some(Action::ChooseUnit { unit_id: actor });
    assert!(matches!(execute(&mut state, &mut run, &ops), Flow::Ask(Ask::Unit)));
    assert_eq!(run.units, [enemy]);
    run.answer = Some(Action::ChooseUnit { unit_id: enemy });
    let mut other = run.clone();
    assert!(matches!(execute(&mut state, &mut run, &ops), Flow::Done));
    let mut changed = ops;
    changed[2] = Op::Strike(StrikeGuard::Always, Striker::AllyActor);
    assert!(
        matches!(execute(&mut state,&mut other,&changed),Flow::Strike{striker,target} if (striker,target)==(actor,enemy))
    );
    assert!(state.units[index].ward);
}

#[test]
fn group_filters_change_both_cast_locations_and_resolution() {
    let (mut state, mut run) = fixture();
    let actor = state.players[0].avatar_unit_id;
    let caster = state.live_unit(actor).unwrap();
    for (audience, sq, id) in [(Audience::Allies, 0, actor), (Audience::Enemies, 1, state.players[1].avatar_unit_id)] {
        for spec in [TargetSpec::GroupLocation(audience), TargetSpec::PushLocation(audience)] {
            let mut offers = vec![];
            magic_choices(spec, &state, &caster, |sq, _| offers.push(sq));
            assert_eq!(offers, [Some(sq)]);
        }
        run.ctx.target_sq = Some(sq);
        for op in [Op::SelectAtTarget(audience), Op::FreezeObjects(audience)] {
            let mut current = run.clone();
            let _ = execute(&mut state, &mut current, &[op]);
            assert_eq!(current.units, [id]);
        }
    }
}

#[test]
fn held_power_can_be_replaced_by_a_fixed_amount_for_only_one_side() {
    let (mut state, mut run) = fixture();
    run.dealt.push((0, card("Foot Soldier"), 1));
    let actor = state.players[0].avatar_unit_id;
    for (audience, expected) in [(Audience::Enemies, vec![]), (Audience::Allies, vec![(actor, 7)])] {
        let Flow::Damage(hits) = execute(&mut state, &mut run.clone(), &[Op::DamageSites(Damage::Fixed(7), audience)])
        else {
            panic!("damage batch")
        };
        assert_eq!(hits, expected);
    }
    end(&mut state, &run);
    assert_eq!(state.players[1].banished.last(), Some(&card("Foot Soldier")));
}

#[test]
fn leaper_offsets_control_origin_and_destination() {
    let (mut state, run) = fixture();
    state.sites[7] = Some(crate::state::Site::played(card("Valley"), 0, 7));
    for (offset, reachable) in [([8, 9], false), ([1, 2], true), ([0, 1], true)] {
        let ops = [Op::ChooseOrigin(offset), Op::ChooseDestination(offset)];
        let mut current = run.clone();
        assert!(matches!(execute(&mut state, &mut current, &ops), Flow::Ask(Ask::Loc)));
        let src = Loc { sq: 0, region: Region::Surface };
        assert_eq!(current.locs.contains(&src), reachable);
        if reachable {
            current.answer = Some(Action::ChooseDestination { dest: src });
            let _ = execute(&mut state, &mut current, &ops);
            assert_eq!(current.locs.contains(&Loc { sq: 1, region: Region::Surface }), offset == [0, 1]);
            assert_eq!(current.locs.contains(&Loc { sq: 7, region: Region::Surface }), offset == [1, 2]);
            assert!(current.locs.iter().all(|loc| loc.region == Region::Surface));
        }
    }
}

#[test]
fn reversed_order_changes_the_first_site_chooser() {
    let (mut state, mut run) = fixture();
    run.ctx.source_card = card("Valley");
    state.sites[1] = None;
    for seat in &mut state.players {
        seat.hand.push(card("Valley"));
    }
    use Side::*;
    for (order, first) in [([Controller, Opponent], 0), ([Opponent, Controller], 1)] {
        let mut current = run.clone();
        let ops = [Op::OfferAdjacent(order), Op::PlayAdjacent];
        assert!(matches!(execute(&mut state, &mut current, &ops), Flow::Ask(Ask::Pair)));
        assert_eq!(current.asker, first);
        current.answer = Some(Action::ChooseEntity { entity_id: None });
        assert!(matches!(execute(&mut state, &mut current, &ops), Flow::Again));
        assert!(matches!(execute(&mut state, &mut current, &ops), Flow::Ask(Ask::Pair)));
        assert_eq!(current.asker, 1 - first);
    }
}

#[test]
fn water_cost_and_hand_filter_control_the_same_choice() {
    let (mut state, mut run) = fixture();
    run.ctx.source_card = card("Stream");
    state.sites[0] = Some(crate::state::Site::played(run.ctx.source_card, 0, 0));
    state.players[0].hand.push(card("Scarecrow"));
    state.refresh_ongoing_effects();
    assert!(matches!(choose_hand(&state, &mut run, HandFilter::SubmersibleArtifact(3)), Flow::Done));
    assert!(matches!(choose_hand(&state, &mut run, HandFilter::SubmersibleArtifact(0)), Flow::Ask(Ask::Card)));
    assert_eq!(run.cards, [card("Scarecrow")]);
    assert!(matches!(choose_hand(&state, &mut run, HandFilter::TradableArtifact), Flow::Done));
}

#[test]
fn overlapping_flight_lifetimes_release_only_their_own_contribution() {
    let (mut state, mut first) = fixture();
    first.ally = state.players[0].avatar_unit_id;
    let mut second = first.clone();
    let slot = state.unit_index(first.ally).unwrap();
    let flies = |s: &GameState| s.unit_keywords(&s.units[slot]).has(Keywords::AIRBORNE);
    assert!(!flies(&state));
    execute(&mut state, &mut first, &[Op::GrantFlight]);
    execute(&mut state, &mut second, &[Op::GrantFlight]);
    end(&mut state, &first);
    assert!(flies(&state));
    state.units[slot].temp_keywords.0 |= Keywords::AIRBORNE;
    end(&mut state, &second);
    assert!(flies(&state));
    state.units[slot].temp_keywords.0 &= !Keywords::AIRBORNE;
    assert!(!flies(&state));
}
