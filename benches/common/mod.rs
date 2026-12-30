#![allow(dead_code)]

use sorcery_engine::actions::expand_actions_into_with;
use sorcery_engine::cards::{CardId, card_by_name};
use sorcery_engine::engine::{Action, DeckSpec, apply_action_with, create_game};
use sorcery_engine::state::GameState;
use sorcery_engine::StaticScriptRegistry;
use std::time::Instant;

pub fn card(name: &str) -> CardId {
    card_by_name(name).unwrap_or_else(|| panic!("unknown card: {name}"))
}

pub fn vanilla_deck() -> DeckSpec {
    DeckSpec {
        avatar: card("Ironclad"),
        atlas: vec![card("Steppe"); 30],
        spellbook: vec![card("Sand Worm"); 60],
        collection: vec![],
    }
}

pub fn rich_deck(seed_variant: usize) -> DeckSpec {
    let sites = [
        "Steppe",
        "Pond",
        "Valley",
        "Spire",
        "Observatory",
        "Active Volcano",
        "Gnome Hollows",
        "Vaults of Zul",
    ];
    let spells = [
        "Sand Worm",
        "Grey Wolves",
        "Brown Bears",
        "Apprentice Wizard",
        "Sturmgeist",
        "Bosk Troll",
        "Ghoul",
        "Zap!",
        "Blink",
        "Bone Spear",
        "Bull Whip",
        "Flood",
    ];
    let mut atlas = Vec::with_capacity(30);
    for i in 0..30 {
        atlas.push(card(sites[(i + seed_variant) % sites.len()]));
    }
    let mut spellbook = Vec::with_capacity(60);
    for i in 0..60 {
        spellbook.push(card(spells[(i + seed_variant) % spells.len()]));
    }
    DeckSpec {
        avatar: card(if seed_variant.is_multiple_of(2) {
            "Elementalist"
        } else {
            "Avatar of Earth"
        }),
        atlas,
        spellbook,
        collection: vec![],
    }
}

pub fn advance_to_midgame(
    decks: [DeckSpec; 2],
    seed: u32,
    steps: usize,
    registry: &StaticScriptRegistry,
) -> GameState {
    let mut state = create_game(decks, seed);
    let mut actions = Vec::with_capacity(128);
    let mut rng = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    for _ in 0..steps {
        if state.winner.is_some() {
            break;
        }
        let Some(pending) = state.pending_decisions().next() else {
            break;
        };
        let seat = pending.player();
        expand_actions_into_with(&state, seat, registry, &mut actions);
        if actions.is_empty() {
            break;
        }
        let pick = actions
            .iter()
            .position(|a| {
                matches!(
                    a,
                    Action::KeepHand
                        | Action::AvatarPlaySite { .. }
                        | Action::DrawChoice { .. }
                        | Action::CastMinion { .. }
                        | Action::CastArtifact { .. }
                        | Action::CastAura { .. }
                        | Action::CastMagic { .. }
                )
            })
            .unwrap_or_else(|| {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                (rng as usize) % actions.len()
            });
        let action = actions[pick];
        if apply_action_with::<false, _>(&mut state, seat, action, registry, &mut Vec::new()).is_err() {
            break;
        }
    }
    state
}

pub fn median_ns<F: FnMut()>(rounds: usize, iters_per_round: usize, mut f: F) -> (f64, f64) {
    for _ in 0..(iters_per_round / 4).max(1) {
        f();
    }
    let mut samples = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t0 = Instant::now();
        for _ in 0..iters_per_round {
            f();
        }
        samples.push(t0.elapsed().as_nanos() as f64 / iters_per_round as f64);
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let p50 = samples[samples.len() / 2];
    let p95 = samples[(samples.len() * 95) / 100];
    (p50, p95)
}
