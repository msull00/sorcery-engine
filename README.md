# Sorcery engine

`sorcery-engine` is an unofficial, deterministic Rust rules engine for
**Sorcery: Contested Realm**. Supply two decks, a format, a seed and a
starting seat. The engine validates each deck, deals the opening hands and
issues the decisions that drive the match. Players or bots submit replies.
The engine resolves each effect and decides who acts next.

[Integrator guide](docs/integration.md) · [Action reference](docs/actions.md) · [WASM & TypeScript](docs/wasm.md) · [Runnable examples](examples/) · [Rules and coverage](spec/README.md) · [Card DSL](codegen/README.md) · [Changelog](CHANGELOG.md)

> **Pre-release:** The API is unstable until 1.0.0. Any release before then can
> contain breaking changes, so pin a tag or commit.

## What you can build

- **Deck builder:** Validate an imported deck in one call. The engine enforces
  Spellbook copy limits, Magician Atlas rules, and Seeker pre-game marks on
  Treasure Map.
- **Game server:** Run a match one decision at a time. The engine resolves
  movement across the Realm, combat, damage prevention, damage redirection,
  triggered abilities and interruptions. A player can commit to a blind Atlas
  draw before the Site placement is visible. The host never sends the
  opponent's hand or either deck order.
- **Bot or analysis tool:** Branch from any state, compare two plays, or run
  both seats under different policies. With the same build, ordered decks,
  seed, starting seat, format and replies, you can reproduce a match and find
  the reply that changed its outcome.

### Non-goals

`sorcery-engine` is only a rules engine, not a playable game. You must supply
your own UI, network transport, authentication, matchmaking, card art and bot
policies.

## Choose an API

| You have | Start with | You get |
| --- | --- | --- |
| Card names and quantities | [`deck::validate_entries`](docs/integration.md#deck-registration) | Structured violations without expanded stacks |
| Two decks and remote players | [`session::Session`](docs/integration.md#hosting-a-match) | Viewer-specific decisions, checked replies and [redacted event logs](docs/integration.md#event-log) |
| A trusted local match | [`GameConfig::deal`](docs/integration.md#trusted-play) | A `GameState` with `pending_decisions`, `actions` and `apply` |
| Two automated policies | [`simulation::Simulation`](docs/integration.md#policy-simulations) | A result, stop reason and optional transition callbacks |
| A card database or rules explorer | `cards::card_by_name` and `reveal` | Typed queries for supported card abilities (see `cargo doc`) |
| A compiler report | [`analysis::Analysis`](codegen/analysis.md) | Rule dependencies and change impact with the `analysis` feature |
| A saved match or disputed play | [`Replay::restore` and telemetry](docs/integration.md#recovery-and-diagnostics) | Private recovery or a full record of resolution |

The crate includes **1,186 catalogue identities** and runs locally with no
external service. Coverage varies by interaction. For hosted play, read the
[projection limits](docs/integration.md#handling-incomplete-choices) and test
your supported card pool before you expose it to players.

## Core match loop

`Session` owns the authoritative `GameState`. It projects each decision for
one viewer, rejects stale or illegal replies and records a viewer-redacted
event log per revision.

```rust
use sorcery_engine::session::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let deck = DeckSpec::new("Magician")?.spellbook(60, "Grey Wolves")?;
    let mut game = Session::new(GameConfig::new([deck.clone(), deck]).seed(17))?;

    // Both players keep their opening hands, then turn one begins.
    game.play(Player::P0, Action::KeepHand)?;
    let events = game.play(Player::P1, Action::KeepHand)?;
    println!("{events:?}");
    // [Event { revision: 2, kind: Phase { turn: 1, active: Player(0), phase: Main } }]
    Ok(())
}
```

`play` suits local games, tests and bots. A server with remote players must
issue a `decision` and `submit` the reply against it, so that a late reply is
refused. See [Hosting a match](docs/integration.md#hosting-a-match).

## Try a match

Use stable Rust that supports edition 2024. Run these commands from the
repository root:

```sh
cargo run --locked --example opening
```

[Opening](examples/opening.rs) prints the number of choices for the first seat
after both seats keep.

The [game example](examples/game/) uses Bun and the WASM bindings to run
matches in the browser, replay decisions and compare deck revisions.

## Use the engine in your Rust project

Run this command to add the crate:

```sh
cargo add --git https://github.com/caspiano/sorcery-engine.git sorcery-engine
```

The [integrator guide](docs/integration.md) covers deck registration, the
request and reply protocol, event logs, replay, simulation and card rules.
Run `cargo doc --locked --all-features --no-deps --open` to read the API
reference.

## Architecture and verification

- **Compiled card DSL:** [codegen/](codegen/README.md) compiles declarative
  card rules into static Rust tables and typed queries (`reveal`, `analysis`).
  The runtime uses no script interpreter.
- **Deterministic state and replay:** Matches are reproducible from ordered
  decks, seed, starting seat, format and replies. Enable `ecs-replay` for
  serialized decisions, event logs and recovery snapshots.
- **Bitboard Realm and ongoing layers:** Terrain masks, multi-region movement
  (Surface, Underground, Underwater, Void) and Codex ongoing-effect layers run
  natively in Rust.
- **Formal Lean 4 checks:** [verification/](verification/README.md) checks
  opening rules, power/control layers and sequential pushes against Lean 4
  models.

## Rule provenance

Rules follow Erik's Curiosa first ([rulebook](https://sorcerytcg.com/get-started/player),
[card FAQs](https://sorcerytcg.com/cards), [Codex](https://sorcerytcg.com/codex)),
then [Kairos Archive](https://kairosarchive.net/), then [Kurio](https://kurio.cards/).
See [spec/authorities.md](spec/authorities.md) for source precedence,
interpretations and how to trace or update a ruling in [spec/rulings.json](spec/rulings.json).
Enable the `catalogue` feature to query `ruling_ids` via `cards::catalogue().rulings()`.

## Project status

`sorcery-engine` is an early public release (`0.1.0`). APIs, replay formats
and generated card IDs can change between versions. Read the
[verification guide](verification/README.md) and [release checks](RELEASE.md)
to see how builds are validated.

Original software is licensed under [MPL-2.0](LICENSE). Read [NOTICE](NOTICE)
for third-party material and licence terms. This is an unofficial fan project
with no affiliation with or endorsement by Erik's Curiosa Limited.
