//! End-to-end deterministic policy rollout throughput on multi-card decks.
//!
//! Run: `cargo bench --locked --bench rollout`

mod common;

use common::rich_deck;
use sorcery_engine::actions::expand_actions_into_with;
use sorcery_engine::engine::{Action, apply_action_with, create_game};
use sorcery_engine::StaticScriptRegistry;
use std::time::Instant;

fn main() {
    let registry = StaticScriptRegistry::build();
    let matches = 60u32;
    let max_steps = 120usize;
    let mut buf = Vec::with_capacity(256);
    let mut trace = Vec::new();
    let mut total_steps = 0usize;
    let mut total_expansions = 0usize;

    let t0 = Instant::now();
    for seed in 0..matches {
        let mut st = create_game([rich_deck(seed as usize), rich_deck(seed as usize + 1)], seed);
        let mut rng = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        for _ in 0..max_steps {
            if st.winner.is_some() {
                break;
            }
            let Some(pending) = st.pending_decisions().next() else {
                break;
            };
            let seat = pending.player();
            expand_actions_into_with(&st, seat, &registry, &mut buf);
            total_expansions += 1;
            if buf.is_empty() {
                break;
            }
            let pick = buf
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
                    )
                })
                .unwrap_or_else(|| {
                    rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                    (rng as usize) % buf.len()
                });
            if apply_action_with::<false, _>(&mut st, seat, buf[pick], &registry, &mut trace).is_err() {
                break;
            }
            total_steps += 1;
        }
    }
    let dt = t0.elapsed();
    println!(
        "rollout: {total_steps} steps ({total_expansions} expansions, {matches} matches) in {dt:.2?} ({:.2} us/step, {:.0} steps/s)",
        (dt.as_secs_f64() * 1e6) / total_steps.max(1) as f64,
        total_steps as f64 / dt.as_secs_f64()
    );
}
