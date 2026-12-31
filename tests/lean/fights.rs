//! Fight real units and compare every reachable result with `FightTrace.lean`.
use sorcery_engine::StaticScriptRegistry;
use sorcery_engine::actions::expand_actions_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::effects::summon_token_at;
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game_in_format};
use sorcery_engine::grid::Region;
use sorcery_engine::state::{Artifact, GameFormat, GameState, Mutation, Phase, Site};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

const HERE: u8 = 7;
const LIFE: i16 = 1;

fn card(name: &str) -> CardId {
    card_by_name(name).unwrap()
}

fn act(state: &mut GameState, registry: &StaticScriptRegistry, player: u8, action: Action) {
    assert!(expand_actions_with(state, player, registry).contains(&action), "missing {action:?}");
    apply_action_with::<false, _>(state, player, action, registry, &mut vec![]).unwrap();
}

/// `power/health` followed by letters: F strikes first, L carries a Lance,
/// X is lethal, W is warded, H heals its controller, G carries a Gift of the Raven.
fn fighter(state: &mut GameState, registry: &StaticScriptRegistry, spec: &str, player: u8) -> u16 {
    let mut fields = spec.split('/');
    let mut number = || fields.next().unwrap().parse::<i16>().unwrap();
    let (power, health) = (number(), number());
    let flags = fields.next().unwrap();
    let name = if flags.contains('F') {
        "Albespine Pikemen"
    } else if flags.contains('H') {
        "Sir Galahad"
    } else {
        "Bosk Troll"
    };
    let id = summon_token_at(state, name, player, HERE, Region::Surface).unwrap();
    let slot = state.unit_index(id).unwrap();
    let unit = &mut state.units[slot];
    unit.entered_turn = 1;
    unit.power_mod = (power - i16::from(card(name).def().attack.unwrap())) as i8;
    unit.ward = flags.contains('W');
    if flags.contains('X') {
        unit.mutation = Some(Mutation::Lethal);
    }
    let unit = state.units[slot];
    assert_eq!(state.unit_attack(&unit), power);
    let damage = state.unit_defence(&unit) - health;
    assert!(damage >= 0, "{spec} is healthier than its card");
    state.units[slot].damage = damage;
    for _ in 0..flags.matches('L').count() {
        let artifact = state.alloc_id();
        state.artifacts.push(Artifact {
            id: artifact,
            card: card("Lance"),
            owner: player,
            controller: player,
            sq: HERE,
            region: Region::Surface,
            carried_by: Some(id),
            tapped: false,
            facing: 0,
        });
    }
    for _ in 0..flags.matches('G').count() {
        cast(state, registry, player, "Gift of the Raven", "Spire", Some(id));
    }
    id
}

fn cast(
    state: &mut GameState,
    registry: &StaticScriptRegistry,
    player: u8,
    spell: &str,
    site: &str,
    target_unit: Option<u16>,
) {
    let sites = state.sites;
    let active = std::mem::replace(&mut state.active_player, player);
    for sq in [0, 1] {
        state.sites[usize::from(sq)] = Some(Site::played(card(site), player, sq));
    }
    state.gain_mana(player, 10);
    state.players[usize::from(player)].hand = vec![card(spell)];
    state.players[usize::from(player)].spellbook = vec![card("Zap!")].into();
    let caster_id = state.players[usize::from(player)].avatar_unit_id;
    let action = Action::CastMagic { hand_idx: 0, caster_id, target_sq: None, target_unit };
    act(state, registry, player, action);
    state.active_player = active;
    state.sites = sites;
}

fn describe(state: &GameState, active: u8, ids: &[u16]) -> String {
    let mut parts: Vec<String> = ids
        .iter()
        .map(|&id| {
            let Some(slot) = state.unit_index(id) else { return "dead".into() };
            let unit = &state.units[slot];
            let lances = state.artifacts.iter().filter(|a| a.carried_by == Some(id)).count();
            let ward = if unit.ward { "W" } else { "" };
            format!("{}{ward}{}", state.unit_defence(unit) - unit.damage, "L".repeat(lances))
        })
        .collect();
    let life = |seat: u8| state.avatar_of(seat ^ active).unwrap().life - LIFE;
    parts.push(format!("{} {}", life(0), life(1)));
    parts.join(",")
}

fn explore(
    registry: &StaticScriptRegistry,
    state: GameState,
    active: u8,
    ids: &[u16],
    joining: u64,
    results: &mut BTreeSet<String>,
) -> usize {
    if !state.has_pending_response() {
        results.insert(describe(&state, active, ids));
        return 1;
    }
    let mut leaves = 0;
    for player in [0, 1] {
        for action in expand_actions_with(&state, player, registry) {
            match action {
                Action::Defend { units } if units == joining => assert_ne!(player, active),
                Action::Defend { .. } | Action::ChooseDefender { .. } => continue,
                Action::StayInFight { .. } => assert_ne!(player, active),
                Action::AllocateDamage { .. } => assert_eq!(player, active),
                Action::ChooseDamageModifier { unit_id, .. } => {
                    // Only Lances and Critical Strike modify these boards. The owner
                    // of the striking side orders both, including a defender's reply.
                    assert!(ids.contains(&unit_id));
                    assert_eq!(player, if unit_id == ids[0] { 1 - active } else { active });
                }
                _ => panic!("unexpected offer {action:?}"),
            }
            let mut next = state.clone();
            apply_action_with::<false, _>(&mut next, player, action, registry, &mut vec![]).unwrap();
            leaves += explore(registry, next, active, ids, joining, results);
        }
    }
    assert!(leaves > 0, "a pending decision offered no usable reply");
    leaves
}

/// Returns the number of reply sequences, and a report if the results differ.
fn check(registry: &StaticScriptRegistry, line: &str, active: u8) -> (usize, Option<String>) {
    let [target, critical, units, expected] = line.split('\t').collect::<Vec<_>>()[..] else {
        panic!("expected four fields: {line}")
    };
    let expected: BTreeSet<_> = expected.split("; ").map(str::to_owned).collect();
    let deck = || DeckSpec { avatar: card("Sorcerer"), atlas: vec![], spellbook: vec![], collection: vec![] };
    let mut state = create_game_in_format([deck(), deck()], 1, active, GameFormat::Constructed);
    state.phase = Phase::Main;
    state.turn = 5;
    for (sq, site) in state.sites.iter_mut().enumerate() {
        *site = Some(Site::played(card("Valley"), 1 - active, sq as u8));
    }
    for (player, sq) in [(active, 0), (1 - active, 19)] {
        let slot = state.unit_index(state.players[usize::from(player)].avatar_unit_id).unwrap();
        state.units[slot].sq = sq;
        state.units[slot].life = LIFE;
    }
    for (seat, count) in critical.split('/').enumerate() {
        for _ in 0..count.parse::<usize>().unwrap() {
            cast(&mut state, registry, seat as u8 ^ active, "Critical Strike", "Active Volcano", None);
        }
    }
    let ids: Vec<_> = units
        .split(' ')
        .enumerate()
        .map(|(i, spec)| fighter(&mut state, registry, spec, if i == 0 { active } else { 1 - active }))
        .collect();
    let site = target == "site";
    let joining = ids[if site { 1 } else { 2 }..]
        .iter()
        .fold(0, |mask, &id| mask | 1 << state.unit_index(id).unwrap());
    let attack = if site {
        Action::AttackSite { attacker_id: ids[0], sq: HERE }
    } else {
        Action::AttackUnit { attacker_id: ids[0], target_id: ids[1] }
    };
    act(&mut state, registry, active, attack);
    let mut results = BTreeSet::new();
    let replies = explore(registry, state, active, &ids, joining, &mut results);
    let report = (results != expected).then(|| {
        format!("seat {active}: {target} critical {critical} [{units}]\n  rules  {expected:?}\n  engine {results:?}")
    });
    (replies, report)
}

pub fn run(input: &str) {
    let registry = StaticScriptRegistry::build();
    let lines: Vec<_> = input.lines().collect();
    assert!(!lines.is_empty(), "no fights");
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    // Fights differ widely in length, so each thread takes the next one when it is free.
    let next = AtomicUsize::new(0);
    let checked: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let (lines, registry, next) = (&lines, &registry, &next);
                scope.spawn(move || {
                    std::iter::from_fn(|| {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        lines.get(i).map(|line| check(registry, line, (i / 2 % 2) as u8))
                    })
                    .collect::<Vec<_>>()
                })
            })
            .collect();
        workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect()
    });
    let wrong: Vec<_> = checked.iter().filter_map(|(_, report)| report.as_ref()).collect();
    for report in wrong.iter().take(12) {
        eprintln!("{report}");
    }
    assert_eq!(wrong.len(), 0, "fights with different results");
    let replies: usize = checked.iter().map(|(replies, _)| replies).sum();
    println!("Matched every result of {} fights ({replies} reply sequences).", checked.len());
}
