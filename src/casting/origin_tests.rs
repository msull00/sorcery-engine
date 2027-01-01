use crate::engine::TopCast;
use crate::engine::ResponseTarget;
use crate::actions::expand_actions_with;
use crate::cards::{CardId, Keywords, card_by_name};
use crate::ecs::{geometry::Footprint, observation::observe_for_policy};
use crate::effects::{NoopRegistry, summon_token_at};
use crate::engine::{
    Action, CastSource, CastTarget, DeckSpec, apply_action_with,
    create_game_in_format,
};
use crate::grid::{Loc, Region};
use crate::state::{Artifact, GameFormat, GameState, Phase, Site};

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn surface(sq: u8) -> Loc {
    Loc {
        sq,
        region: Region::Surface,
    }
}

fn realm() -> GameState {
    let decks = std::array::from_fn(|_| DeckSpec {
        avatar: card("Avatar of Earth"),
        atlas: vec![],
        spellbook: vec![],
        collection: vec![],
    });
    let mut state =
        create_game_in_format(decks, 1, 0, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 3;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        let name = match sq {
            0..=2 => "Active Volcano",
            3 | 4 => "Spire",
            _ => "Valley",
        };
        *site = Some(Site::played(card(name), 0, sq as u8));
    }
    state
}

fn act(state: &mut GameState, action: Action) -> Result<(), &'static str> {
    apply_action_with::<false, _>(&mut *state, 0, action, &NoopRegistry, &mut Vec::new())
}

fn hand_minion(state: &mut GameState, name: &str, sq: u8) -> u16 {
    state.players[0].hand.push(card(name));
    let hand_idx = (state.players[0].hand.len() - 1) as u8;
    act(
        state,
        Action::CastMinion {
            hand_idx,
            sq,
            region: Region::Surface,
        },
    )
    .unwrap();
    state
        .units
        .iter()
        .find(|unit| unit.card == card(name))
        .unwrap()
        .id
}

fn enlarge(state: &mut GameState, id: u16, sq: u8) {
    let index = state.unit_index(id).unwrap();
    state.units[index].sq = sq;
    state.units[index].footprint = Some(Footprint::TwoByTwo);
}

fn from(source: CastSource, caster_id: u16, origin: Loc, target: CastTarget) -> Action {
    Action::CastSpellFrom {
        source,
        caster_id,
        origin,
        target,
    }
}

fn spell_target(sq: Option<u8>, unit: Option<u16>) -> CastTarget {
    CastTarget::Magic {
        target_sq: sq,
        target_unit: unit,
    }
}

fn artifact(state: &mut GameState, name: &str, sq: u8) -> u16 {
    let id = state.alloc_id();
    state.artifacts.push(Artifact {
        id,
        card: card(name),
        owner: 1,
        controller: 1,
        sq,
        region: Region::Surface,
        carried_by: None,
        tapped: false,
        facing: 0,
    });
    id
}

#[test]
fn declared_portion_controls_magic_range_and_mana_before_payment() {
    let mut state = realm();
    let caster = state.players[0].avatar_unit_id;
    enlarge(&mut state, caster, 6);
    artifact(&mut state, "Maddening Bells", 0);
    let victim = artifact(&mut state, "Toolbox", 14);
    state.players[0].hand.push(card("Dispel"));
    let cast = |origin, target| {
        from(
            CastSource::Hand(0),
            caster,
            origin,
            spell_target(Some(target), None),
        )
    };
    let declared_away = cast(surface(12), 14);
    let declared_near_bells = cast(surface(6), 6);
    let offers = expand_actions_with(&state, 0, &NoopRegistry);
    assert!(offers.contains(&declared_away));
    assert!(offers.contains(&declared_near_bells));
    assert!(!offers.iter().any(
        |action| matches!(action, Action::CastMagic { caster_id, .. } if *caster_id == caster)
    ));
    let mut taxed = state.clone();
    let starting_mana = state.available_mana(0);
    act(&mut taxed, declared_near_bells).unwrap();
    assert_eq!(taxed.available_mana(0), starting_mana - 4);

    for illegal in [
        cast(surface(6), 14),
        cast(surface(14), 14),
        cast(
            Loc {
                sq: 12,
                region: Region::Void,
            },
            14,
        ),
    ] {
        assert!(!offers.contains(&illegal));
        assert!(act(&mut state, illegal).is_err());
        assert_eq!(state.available_mana(0), starting_mana);
        assert_eq!(state.players[0].hand.as_slice(), &[card("Dispel")]);
    }

    act(&mut state, declared_away).unwrap();
    assert!(!state.artifacts.iter().any(|artifact| artifact.id == victim));
    assert_eq!(state.available_mana(0), starting_mana - 2);
    assert_eq!(state.avatar_of(0).unwrap().sq, 6);
}

#[test]
fn oversized_caster_permanent_offers_use_each_occupied_location_and_quote() {
    let mut state = realm();
    let caster = state.players[0].avatar_unit_id;
    enlarge(&mut state, caster, 6);
    artifact(&mut state, "Maddening Bells", 0);
    state.players[0]
        .hand
        .extend([card("Field Laborers"), card("Toolbox")]);
    let minion = |origin| {
        from(
            CastSource::Hand(0),
            caster,
            origin,
            CastTarget::minion(surface(4)),
        )
    };
    let tool = from(
        CastSource::Hand(1),
        caster,
        surface(11),
        CastTarget::Artifact(surface(8)),
    );
    let offers = expand_actions_with(&state, 0, &NoopRegistry);
    assert!(offers.contains(&minion(surface(6))));
    assert!(offers.contains(&minion(surface(12))));
    assert!(offers.contains(&tool));
    assert!(!offers.contains(&minion(surface(4))));
    let mana = state.available_mana(0);
    assert!(act(&mut state, minion(surface(4))).is_err());
    assert_eq!(state.available_mana(0), mana);
    act(&mut state, minion(surface(12))).unwrap();
    assert_eq!(state.available_mana(0), mana - 3);
    assert!(
        state
            .units
            .iter()
            .any(|unit| unit.card == card("Field Laborers") && unit.sq == 4)
    );
}

#[test]
fn private_and_stolen_casts_share_the_declared_location_and_keep_card_ownership() {
    for private in [true, false] {
        let mut state = realm();
        let zap = card("Zap!");
        let (name, source, owner) = if private {
            state.players[0]
                .spellbook
                .extend([card("Toolbox"), card("Toolbox"), zap]);
            ("Morgana le Fay", CastSource::Private(0), 0)
        } else {
            state.players[1].hand.push(zap);
            ("Pith Imp", CastSource::Stolen(0), 1)
        };
        let caster = hand_minion(&mut state, name, 6);
        if private {
            act(&mut state, Action::OrderGenesis { unit_id: caster }).unwrap();
        }
        enlarge(&mut state, caster, 6);
        let index = state.unit_index(caster).unwrap();
        state.units[index].extra_keywords.0 |= Keywords::SPELLCASTER | Keywords::VOIDWALK;
        state.sites[7] = None;
        state.sites[8] = None;
        let surface_target =
            summon_token_at(&mut state, "Foot Soldier", 1, 13, Region::Surface).unwrap();
        let void_target =
            summon_token_at(&mut state, "Wills-o'-the-Wisp", 1, 8, Region::Void).unwrap();
        let void_origin = Loc {
            sq: 7,
            region: Region::Void,
        };
        let declaration = |origin, unit| {
            from(
                source,
                caster,
                origin,
                spell_target(
                    Some(if unit == surface_target { 13 } else { 8 }),
                    Some(unit),
                ),
            )
        };
        let legal = declaration(void_origin, void_target);
        assert_eq!(crate::engine::offered_spell(&state, 0, legal), Some(zap));
        let registry = NoopRegistry;
        let offers = expand_actions_with(&state, 0, &registry);
        assert!(offers.contains(&legal));
        assert!(!offers.contains(&declaration(surface(6), void_target)));
        assert!(!offers.contains(&declaration(void_origin, surface_target)));
        let view = observe_for_policy(&state, 0u8.try_into().unwrap(), &registry);
        if private {
            assert!(view.visible_choices.contains(&legal));
        } else {
            assert!(view.stolen_choices.iter().any(|choice| matches!(choice.cast,
                crate::ecs::observation::StolenCast::DeclaredFrom { origin, .. } if origin == void_origin)));
        }
        assert!(act(&mut state, declaration(surface(6), void_target)).is_err());
        assert!(act(&mut state, declaration(void_origin, surface_target)).is_err());
        act(&mut state, legal).unwrap();
        assert!(state.unit_index(void_target).is_none());
        assert!(state.unit_index(surface_target).is_some());
        assert!(state.players[owner].cemetery.contains(&zap));
        assert!(!state.players[1 - owner].cemetery.contains(&zap));
    }
}

#[test]
fn private_spellbook_cast_rechecks_top_caster_and_payment() {
    let mut state = realm();
    let caster = summon_token_at(&mut state, "Merlin", 0, 6, Region::Surface).unwrap();
    let zap = card("Zap!");
    state.players[0].spellbook.extend([card("Spire"), zap]);
    state.phase = Phase::Start;
    let visible = |s: &GameState, p: u8| {
        observe_for_policy(s, p.try_into().unwrap(), &NoopRegistry)
            .known_spellbook
            .and_then(|d| d.top)
    };
    assert_eq!(visible(&state, 0), Some(zap));
    assert_eq!(visible(&state, 1), None);
    let from_top = |a: &Action| {
        matches!(
            a,
            Action::CastSpell {
                source: CastSource::SpellbookTop(TopCast::Card(_)),
                ..
            }
        )
    };
    assert!(
        !expand_actions_with(&state, 0, &NoopRegistry)
            .iter()
            .any(from_top)
    );
    state.phase = Phase::Main;
    let action = expand_actions_with(&state, 0, &NoopRegistry)
        .into_iter()
        .find(from_top)
        .unwrap();
    let mana = state.available_mana(0);
    state.players[0].spellbook.push(card("Arc Lightning"));
    assert!(act(&mut state, action).is_err());
    state.players[0].spellbook.pop();
    let index = state.unit_index(caster).unwrap();
    state.units[index].silenced = true;
    assert_eq!(visible(&state, 0), None);
    assert!(act(&mut state, action).is_err());
    assert_eq!(state.available_mana(0), mana);
    state.units[index].silenced = false;
    act(&mut state, action).unwrap();
    assert_eq!(state.available_mana(0), mana - 1);
    assert_eq!(state.players[0].spellbook.len(), 1);
    assert!(state.players[0].cemetery.contains(&zap));
    assert!(
        !expand_actions_with(&state, 0, &NoopRegistry)
            .iter()
            .any(from_top)
    );
}

#[test]
fn end_turn_adjacent_banishment_is_optional_and_excludes_avatars() {
    let mut state = realm();
    summon_token_at(&mut state, "Lord of the Void", 0, 7, Region::Void).unwrap();
    state.sites[7] = None;
    state.sites[6] = Some(Site::played(card("Spire"), 1, 6));
    let choose = |sq| Action::ChooseSquare { sq };
    act(&mut state, Action::EndTurn).unwrap();
    let offered = expand_actions_with(&state, 0, &NoopRegistry);
    assert!(offered.contains(&choose(Some(6))), "{offered:?}");
    assert!(!offered.contains(&choose(Some(2))));
    assert!(act(&mut state, choose(Some(2))).is_err());
    assert!(
        apply_action_with::<false, _>(&mut state, 1, choose(Some(6)), &NoopRegistry, &mut vec![])
            .is_err()
    );
    let mut skip = state.clone();
    act(&mut skip, choose(None)).unwrap();
    assert!(skip.sites[6].is_some());
    act(&mut state, choose(Some(6))).unwrap();
    assert!(state.sites[6].is_none());
    assert_eq!(state.players[1].banished.last(), Some(&card("Spire")));
    assert_eq!(state.active_player, 1);
}

#[test]
fn banishing_a_site_leaves_one_void_location_for_every_occupant() {
    let mut state = realm();
    summon_token_at(&mut state, "Lord of the Void", 0, 7, Region::Surface).unwrap();
    let walker = summon_token_at(&mut state, "Hounds of Ondaros", 0, 6, Region::Surface).unwrap();
    let troll = summon_token_at(&mut state, "Bosk Troll", 1, 6, Region::Surface).unwrap();
    let trolls = summon_token_at(&mut state, "Cave Trolls", 1, 6, Region::Underground).unwrap();
    let core = artifact(&mut state, "Aquamarine Core", 6);
    act(&mut state, Action::EndTurn).unwrap();
    act(&mut state, Action::ChooseSquare { sq: Some(6) }).unwrap();
    assert!(state.sites[6].is_none());
    assert_eq!(state.units[state.unit_index(walker).unwrap()].region, Region::Void);
    assert_eq!(state.artifacts[0].id, core);
    assert_eq!(state.artifacts[0].region, Region::Void);
    for (id, name) in [(troll, "Bosk Troll"), (trolls, "Cave Trolls")] {
        assert!(state.unit_index(id).is_none());
        assert!(state.players[1].banished.contains(&card(name)));
    }
    assert!(state.players[1].cemetery.is_empty());
}

#[test]
fn directional_disable_waits_for_settlement_and_tracks_controller() {
    let mut s = realm();
    let basilisk = summon_token_at(&mut s, "Hillock Basilisk", 0, 6, Region::Surface).unwrap();
    let north = summon_token_at(&mut s, "Foot Soldier", 1, 11, Region::Surface).unwrap();
    let south = summon_token_at(&mut s, "Foot Soldier", 1, 1, Region::Surface).unwrap();
    let disabled = |s: &GameState, id| s.units[s.unit_index(id).unwrap()].is_disabled();
    s.refresh_ongoing_effects();
    assert!(!disabled(&s, north));
    crate::resting::settle(&mut s);
    assert!(disabled(&s, north));
    assert!(!disabled(&s, south));
    assert!(!disabled(&s, basilisk));
    let i = s.unit_index(basilisk).unwrap();
    s.units[i].controller = 1;
    s.refresh_ongoing_effects();
    assert!(!disabled(&s, north));
    assert!(disabled(&s, south));
    s.units[i].silenced = true;
    s.refresh_ongoing_effects();
    assert!(!disabled(&s, south));
}

#[test]
fn mandatory_priority_checks_only_available_targets_of_the_same_spell() {
    let mut s = realm();
    let caster = s.players[0].avatar_unit_id;
    let target = summon_token_at(&mut s, "Foot Soldier", 1, 6, Region::Surface).unwrap();
    s.players[0].hand.push(card("Zap!"));
    let offers = expand_actions_with(&s, 0, &NoopRegistry);
    let alternate=offers.iter().copied().find(|a|matches!(a,Action::CastMagic{caster_id,target_unit:Some(t),..} if *caster_id==caster && *t!=target)).unwrap();
    let local=offers.iter().copied().find(|a|matches!(a,Action::CastMagic{caster_id,target_unit:Some(t),..} if *caster_id==caster && *t==target)).unwrap();
    artifact(&mut s, "Blasted Oak", 6);
    let filtered = expand_actions_with(&s, 0, &NoopRegistry);
    assert!(filtered.contains(&local));
    assert!(!filtered.contains(&alternate));
    let mana = s.available_mana(0);
    assert!(act(&mut s, alternate).is_err());
    assert_eq!(s.available_mana(0), mana);
    act(&mut s, local).unwrap();
}

#[test]
fn shared_reveal_limits_evil_cast_to_the_granting_location() {
    let mut s = realm();
    let cult = summon_token_at(&mut s, "Doomsday Cult", 1, 6, Region::Surface).unwrap();
    let evil = card("Vesper Swarm");
    s.players[0].spellbook.extend([card("Sly Fox"), evil]);
    s.players[1].spellbook.push(card("Zap!"));
    for viewer in [0u8, 1] {
        let view = observe_for_policy(&s, viewer.try_into().unwrap(), &NoopRegistry);
        assert_eq!(view.players[0].revealed_spellbook_top, Some(evil));
        assert_eq!(view.players[1].revealed_spellbook_top, Some(card("Zap!")));
    }
    let cast = |sq| Action::CastSpell {
        source: CastSource::SpellbookTop(TopCast::Card(evil)),
        caster_id: s.players[0].avatar_unit_id,
        target: CastTarget::minion(surface(sq)),
    };
    let legal = cast(6);
    let mut malformed = legal;
    if let Action::CastSpell { source, .. } = &mut malformed {
        *source = CastSource::SpellbookTop(TopCast::Card(CardId(u16::MAX)));
    }
    let wrong = cast(7);
    assert!(act(&mut s, malformed).is_err());
    let offers = expand_actions_with(&s, 0, &NoopRegistry);
    assert!(offers.contains(&legal));
    assert!(!offers.contains(&wrong));
    assert!(act(&mut s, wrong).is_err());
    let mut silenced = s.clone();
    let i = silenced.unit_index(cult).unwrap();
    silenced.units[i].silenced = true;
    assert!(act(&mut silenced, legal).is_err());
    assert_eq!(
        observe_for_policy(&silenced, 0u8.try_into().unwrap(), &NoopRegistry).players[1]
            .revealed_spellbook_top,
        None
    );
    act(&mut s, legal).unwrap();
    assert!(
        s.units
            .iter()
            .any(|u| u.sq == 6 && u.card == evil && u.controller == 0)
    );
    assert_eq!(s.players[0].spellbook.last(), Some(&card("Sly Fox")));
    assert!(
        !expand_actions_with(&s, 0, &NoopRegistry)
            .iter()
            .any(|a| matches!(
                a,
                Action::CastSpell {
                    source: CastSource::SpellbookTop(TopCast::Card(_)),
                    ..
                }
            ))
    );
}

#[test]
fn combat_spellbook_response_requires_the_readers_own_turn() {
    let mut s = realm();
    let caster = summon_token_at(&mut s, "Merlin", 0, 6, Region::Surface).unwrap();
    let dodge = card("Dodge Roll");
    s.players[0].spellbook.push(dodge);
    s.phase = Phase::Start;
    let source = CastSource::SpellbookTop(TopCast::Card(dodge));
    let action = Action::CastResponse { source, caster_id: caster, target: ResponseTarget::AttackedAlly };
    let plan = |s: &GameState| crate::combat::magic::plan_response(
        s, 0, source, caster, crate::combat::magic::Window::AllyAttacked,
    );
    assert!(!crate::combat::magic::attack_responses(&s, 0).any(|a| a == action));
    s.sites[11] = Some(Site::played(card("Autumn River"), 0, 11));
    s.sites[12] = Some(Site::played(card("Autumn River"), 0, 12));
    assert!(crate::combat::magic::attack_responses(&s, 0).any(|a| a == action));
    assert!(act(&mut s, action).is_err());
    s.active_player = 1;
    assert!(plan(&s).is_err());
    s.active_player = 0;
    let plan = plan(&s).unwrap();
    assert_eq!(crate::engine::offered_spell(&s, 0, action), Some(dodge));
    let paid = plan.commit::<false>(&mut s, &mut vec![]);
    assert!(s.players[0].spellbook.is_empty());
    assert_eq!(crate::engine::offered_spell(&s, 0, action), None);
    paid.finish(&mut s);
    assert_eq!(s.players[0].cemetery.last(), Some(&dodge));
}

/// Codex, Cost: a spell's additional costs are part of its cost, whatever zone it is cast from.
#[test]
fn a_spell_is_offered_from_no_source_while_its_additional_cost_cannot_be_paid() {
    for (name, pay) in [
        ("Craterize", (|s| s.players[0].hand.insert(0, card("Valley"))) as fn(&mut GameState)),
        ("Demonic Contract", |s| { summon_token_at(s, "Frog", 0, 7, Region::Surface).unwrap(); }),
    ] {
        let spell = card(name);
        let mut s = realm();
        s.gain_mana(0, 20);
        s.sites[8] = Some(Site::played(card("Standing Stones"), 0, 8));
        let caster = summon_token_at(&mut s, "Merlin", 0, 8, Region::Surface).unwrap();
        let avatar = s.unit_index(s.players[0].avatar_unit_id).unwrap();
        s.units[avatar].life = 3;
        s.players[0].hand.push(spell);
        s.players[0].spellbook.push(spell);
        s.pith_spells.push(crate::catalog::pith_imp::StolenSpell { imp: caster, owner: 1, card: spell });
        s.private_spells.push(super::permanent::PrivateSpell { caster, owner: 0, card: spell, lends_spellcaster: true });
        s.players[1].cemetery.push(spell);
        s.players[1].plundered_cemetery.push(0);
        // Merlin is a Mortal, so the Avatar could offer him up. He can't be the cost of his own spell.
        let offered = |s: &GameState| {
            let mut sources: Vec<_> = expand_actions_with(s, 0, &NoopRegistry).into_iter().filter_map(|a| match a {
                Action::CastSpell { source, caster_id, .. } if caster_id == caster => Some(format!("{source:?}")),
                Action::CastMagic { caster_id, .. } if caster_id == caster => Some("Hand".into()),
                _ => None,
            }).collect();
            sources.sort();
            sources.dedup();
            sources
        };
        assert!(offered(&s).is_empty(), "{name}: {:?}", offered(&s));
        pay(&mut s);
        let sources = offered(&s);
        assert_eq!(sources.len(), 5, "{name}: {sources:?}");
        for action in expand_actions_with(&s, 0, &NoopRegistry) {
            if matches!(action, Action::CastSpell { .. } | Action::CastMagic { .. }) {
                act(&mut s.clone(), action).unwrap_or_else(|e| panic!("{name}: {action:?}: {e}"));
            }
        }
    }
}
