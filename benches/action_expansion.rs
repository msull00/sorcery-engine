//! Legal action expansion and hot board query latency.
//!
//! Run: `cargo bench --locked --bench action_expansion`

mod common;

use common::{advance_to_midgame, median_ns, rich_deck, vanilla_deck};
use sorcery_engine::actions::expand_actions_into_with;
use sorcery_engine::StaticScriptRegistry;
use std::hint::black_box;

fn main() {
    let registry = StaticScriptRegistry::build();
    let vanilla_state = advance_to_midgame([vanilla_deck(), vanilla_deck()], 42, 45, &registry);
    let rich_state = advance_to_midgame([rich_deck(0), rich_deck(1)], 42, 65, &registry);

    let mut buf = Vec::with_capacity(256);
    let v_seat = vanilla_state.pending_decisions().next().map_or(0, |d| d.player());
    let (p50, p95) = median_ns(31, 500, || {
        expand_actions_into_with(black_box(&vanilla_state), v_seat, &registry, &mut buf);
        black_box(buf.len());
    });
    println!("expand_actions (vanilla, {:>2} acts): p50={p50:>8.1} ns  p95={p95:>8.1} ns", buf.len());

    let r_seat = rich_state.pending_decisions().next().map_or(0, |d| d.player());
    let (p50, p95) = median_ns(31, 500, || {
        expand_actions_into_with(black_box(&rich_state), r_seat, &registry, &mut buf);
        black_box(buf.len());
    });
    println!("expand_actions (rich,    {:>2} acts): p50={p50:>8.1} ns  p95={p95:>8.1} ns", buf.len());

    let (p50, p95) = median_ns(31, 4_000, || {
        black_box(black_box(&rich_state).terrain_masks());
    });
    println!("terrain_masks  (rich):              p50={p50:>8.1} ns  p95={p95:>8.1} ns");

    let (p50, p95) = median_ns(31, 4_000, || {
        black_box(black_box(&rich_state).has_pending_response());
    });
    println!("has_pending    (rich, idle):        p50={p50:>8.1} ns  p95={p95:>8.1} ns");
}
