//! Struct layout sizes and `GameState::clone_from` / `clone` throughput.
//!
//! Run: `cargo bench --locked --bench state_clone`

mod common;

use common::{advance_to_midgame, median_ns, rich_deck, vanilla_deck};
use sorcery_engine::ecs::world::Realm;
use sorcery_engine::engine::create_game;
use sorcery_engine::state::{Artifact, Aura, GameState, PlayerState, Site, Unit};
use sorcery_engine::StaticScriptRegistry;
use std::hint::black_box;
use std::mem::size_of;

fn main() {
    let registry = StaticScriptRegistry::build();

    println!("=== Struct Sizes (bytes) ===");
    println!("GameState:    {:>6}", size_of::<GameState>());
    println!("Realm:        {:>6}", size_of::<Realm>());
    println!("PlayerState:  {:>6} (x2 = {})", size_of::<PlayerState>(), 2 * size_of::<PlayerState>());
    println!("Unit:         {:>6} (x40 = {})", size_of::<Unit>(), 40 * size_of::<Unit>());
    println!("Site:         {:>6} (Option x20 = {})", size_of::<Site>(), 20 * size_of::<Option<Site>>());
    println!("Artifact:     {:>6} (x16 = {})", size_of::<Artifact>(), 16 * size_of::<Artifact>());
    println!("Aura:         {:>6} (x8  = {})", size_of::<Aura>(), 8 * size_of::<Aura>());
    println!(
        "GameState overhead outside Realm+Players: {:>6}",
        size_of::<GameState>() - size_of::<Realm>() - 2 * size_of::<PlayerState>()
    );

    let vanilla_state = advance_to_midgame([vanilla_deck(), vanilla_deck()], 42, 45, &registry);
    let rich_state = advance_to_midgame([rich_deck(0), rich_deck(1)], 42, 65, &registry);

    println!("\n=== State Cloning (ns/op, median / p95) ===");
    let mut scratch = create_game([vanilla_deck(), vanilla_deck()], 1);

    let (p50, p95) = median_ns(31, 4_000, || {
        scratch.clone_from(black_box(&vanilla_state));
        black_box(&scratch);
    });
    println!("clone_from (vanilla):  p50={p50:>7.1} ns  p95={p95:>7.1} ns");

    let (p50, p95) = median_ns(31, 4_000, || {
        scratch.clone_from(black_box(&rich_state));
        black_box(&scratch);
    });
    println!("clone_from (rich):     p50={p50:>7.1} ns  p95={p95:>7.1} ns");

    let (p50, p95) = median_ns(31, 2_000, || {
        let c = black_box(&vanilla_state).clone();
        black_box(c);
    });
    println!("clone      (vanilla):  p50={p50:>7.1} ns  p95={p95:>7.1} ns");

    let (p50, p95) = median_ns(31, 2_000, || {
        let c = black_box(&rich_state).clone();
        black_box(c);
    });
    println!("clone      (rich):     p50={p50:>7.1} ns  p95={p95:>7.1} ns");
}
